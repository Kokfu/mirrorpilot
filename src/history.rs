//! Automation run history: one JSON line per finished run in `run-history.jsonl`.
//!
//! Every run is recorded, whoever started it: the app (by hand or on its schedule), the
//! command line, or an AI agent through the MCP server. Those can be different processes
//! writing at the same time, so:
//!
//! * a run is added with one append of one whole line, under a short-lived lock file;
//! * the file is trimmed (oldest runs dropped) only past [`MAX_BYTES`], under the same lock,
//!   by writing the kept lines to a new file and renaming it over the old one;
//! * a line that doesn't parse is skipped when reading, never a reason to drop the file.
//!
//! Nothing here runs unless a run finishes or someone opens the history.

use crate::automation::{Automation, AutomationStep, RunReport, SKIPPED_NO_PHONE};
use crate::{app_data_dir, atomic_write};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const HISTORY_FILE: &str = "run-history.jsonl";
const LOCK_FILE: &str = "run-history.lock";
/// Past this size the oldest runs are dropped...
pub const MAX_BYTES: u64 = 1024 * 1024;
/// ...down to about this much.
const KEEP_BYTES: usize = 768 * 1024;
/// At most this many runs are kept, whatever their size.
pub const MAX_RUNS: usize = 2000;
/// Failed steps kept per run (a long repeat can fail the same step many times).
const MAX_FAILED_STEPS: usize = 20;
/// Longest step message kept.
const MAX_MESSAGE_CHARS: usize = 300;
/// Screenshots kept per phone per run.
const MAX_SHOTS_PER_PHONE: usize = 50;

/// Who started a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StartedBy {
    /// Run or Run again pressed in the app.
    #[default]
    You,
    /// The app's interval scheduler.
    Schedule,
    /// `mirrorpilot run`.
    Cli,
    /// An AI agent through `run_automation`; [`RunRecord::agent`] names the AI app.
    Agent,
}

impl StartedBy {
    pub fn label(self) -> &'static str {
        match self {
            StartedBy::You => "You",
            StartedBy::Schedule => "Schedule",
            StartedBy::Cli => "Command line",
            StartedBy::Agent => "AI agent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    #[default]
    Passed,
    Failed,
    Stopped,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Passed => "Passed",
            Outcome::Failed => "Failed",
            Outcome::Stopped => "Stopped",
        }
    }
}

/// A step that failed during a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FailedStep {
    /// Round of the repeat, from 1.
    #[serde(default)]
    pub round: u32,
    /// Step number, from 1.
    #[serde(default)]
    pub step: usize,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub message: String,
}

/// How one phone did in a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PhoneResult {
    pub serial: String,
    #[serde(default)]
    pub outcome: Outcome,
    /// The first step that failed on this phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<FailedStep>,
    /// From the start of the run until this phone's first failure, or the end of the run.
    #[serde(default)]
    pub duration_ms: u64,
    /// Screenshots the run saved for this phone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<String>,
}

/// One finished run, as one line of `run-history.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RunRecord {
    /// Unique per run: start time in ms and the process id.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub automation_id: String,
    #[serde(default)]
    pub automation_name: String,
    #[serde(default)]
    pub started_by: StartedBy,
    /// The AI app's name when an agent started the run.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// Unix time in ms.
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub ended_ms: u64,
    #[serde(default)]
    pub outcome: Outcome,
    /// Why the run ended early, when it was stopped.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stopped_reason: String,
    #[serde(default)]
    pub rounds: u32,
    #[serde(default)]
    pub steps_run: usize,
    /// How many step runs failed (the list below keeps the first few).
    #[serde(default)]
    pub failed_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_steps: Vec<FailedStep>,
    #[serde(default)]
    pub phones: Vec<PhoneResult>,
}

impl RunRecord {
    pub fn duration_ms(&self) -> u64 {
        self.ended_ms.saturating_sub(self.started_ms)
    }

    /// "You", "Schedule", "Command line" or the AI app's name.
    pub fn started_by_label(&self) -> String {
        if self.started_by == StartedBy::Agent && !self.agent.trim().is_empty() {
            crate::agents::client_display_name(&self.agent)
        } else {
            self.started_by.label().to_string()
        }
    }

    pub fn screenshots(&self) -> impl Iterator<Item = &str> {
        self.phones
            .iter()
            .flat_map(|p| p.screenshots.iter().map(String::as_str))
    }
}

/// Watches one run so it can be recorded when it ends. Make one just before the run,
/// call [`Recorder::step_done`] from the progress callback, then [`Recorder::finish`].
pub struct Recorder {
    automation_id: String,
    automation_name: String,
    takes_screenshots: bool,
    started_by: StartedBy,
    agent: String,
    serials: Vec<String>,
    rounds: u32,
    started_ms: u64,
    clock: Instant,
    /// When each step finished, in ms from the start, in the order of the report's logs.
    step_ends: Vec<u64>,
}

impl Recorder {
    pub fn start(
        automation: &Automation,
        serials: &[String],
        repeat_override: Option<u32>,
        started_by: StartedBy,
        agent: &str,
    ) -> Self {
        Self {
            automation_id: automation.id.clone(),
            automation_name: automation.name.clone(),
            takes_screenshots: automation
                .steps
                .iter()
                .any(|s| s.enabled && matches!(s.action, AutomationStep::Screenshot)),
            started_by,
            agent: cap(agent.trim(), 64),
            serials: serials.to_vec(),
            rounds: repeat_override.unwrap_or(automation.repeat).max(1),
            started_ms: now_ms(),
            clock: Instant::now(),
            step_ends: Vec::new(),
        }
    }

    /// Notes that a step finished (the progress callback's `done` is `Some`).
    pub fn step_done(&mut self) {
        self.step_ends.push(self.clock.elapsed().as_millis() as u64);
    }

    /// Builds the run's record and adds it to the history. `stopped_reason` says why a
    /// stopped run ended, when it wasn't the person pressing Stop. Errors writing the
    /// file are logged, never passed on: a run must not fail because of its history.
    pub fn finish(self, report: &RunReport, stopped_reason: Option<&str>) -> RunRecord {
        let ended_ms = self.started_ms + self.clock.elapsed().as_millis() as u64;
        let shots = if self.takes_screenshots {
            find_screenshots(
                &crate::screenshots_dir(),
                &self.serials,
                self.started_ms,
                ended_ms,
            )
        } else {
            Vec::new()
        };
        let record = build_record(self, report, stopped_reason, ended_ms, shots);
        if let Err(e) = append(&record) {
            crate::applog::warn(&format!("Couldn't add the run to the run history: {e}"));
        }
        record
    }
}

fn build_record(
    rec: Recorder,
    report: &RunReport,
    stopped_reason: Option<&str>,
    ended_ms: u64,
    mut shots: Vec<Vec<String>>,
) -> RunRecord {
    let total_ms = ended_ms.saturating_sub(rec.started_ms);
    let mut failed_steps = Vec::new();
    let mut failed_count = 0;
    let mut phones: Vec<PhoneResult> = rec
        .serials
        .iter()
        .enumerate()
        .map(|(i, s)| PhoneResult {
            serial: s.clone(),
            outcome: if report.cancelled {
                Outcome::Stopped
            } else {
                Outcome::Passed
            },
            failed: None,
            duration_ms: total_ms,
            screenshots: shots.get_mut(i).map(std::mem::take).unwrap_or_default(),
        })
        .collect();

    for (i, log) in report.logs.iter().enumerate() {
        let failure = FailedStep {
            round: log.loop_index,
            step: log.step_index + 1,
            summary: log.step_summary.clone(),
            message: cap(&log.detail, MAX_MESSAGE_CHARS),
        };
        if !log.ok {
            failed_count += 1;
            if failed_steps.len() < MAX_FAILED_STEPS {
                failed_steps.push(failure.clone());
            }
        }
        let hit = failed_phones(log.ok, &log.detail, &rec.serials);
        if hit.is_empty() {
            continue;
        }
        let at = rec
            .step_ends
            .get(i)
            .copied()
            .unwrap_or(total_ms)
            .min(total_ms);
        for phone in phones
            .iter_mut()
            .filter(|p| p.failed.is_none() && hit.contains(&p.serial))
        {
            phone.outcome = Outcome::Failed;
            phone.duration_ms = at;
            phone.failed = Some(failure.clone());
        }
    }

    let outcome = if report.cancelled {
        Outcome::Stopped
    } else if failed_count > 0 || phones.iter().any(|p| p.outcome == Outcome::Failed) {
        Outcome::Failed
    } else {
        Outcome::Passed
    };
    let stopped_reason = match (report.cancelled, stopped_reason) {
        (true, Some(r)) => cap(r, MAX_MESSAGE_CHARS),
        _ => String::new(),
    };
    RunRecord {
        id: format!("{}-{}", rec.started_ms, std::process::id()),
        automation_id: rec.automation_id,
        automation_name: rec.automation_name,
        started_by: rec.started_by,
        agent: if rec.started_by == StartedBy::Agent {
            rec.agent
        } else {
            String::new()
        },
        started_ms: rec.started_ms,
        ended_ms,
        outcome,
        stopped_reason,
        rounds: rec.rounds,
        steps_run: report.steps_executed,
        failed_count,
        failed_steps,
        phones,
    }
}

/// The phones a step's result counts as failed. Steps report on all their phones in one
/// message; a phone that went wrong is named there as `serial: why`. A failed step that
/// names no phone failed on all of them. A step that worked can still name a phone that
/// didn't ("OK 2/3 (serial: why)"): that phone failed it.
fn failed_phones(ok: bool, detail: &str, serials: &[String]) -> Vec<String> {
    if detail.starts_with(SKIPPED_NO_PHONE) {
        return Vec::new();
    }
    let named: Vec<String> = serials
        .iter()
        .filter(|s| names_phone(detail, s))
        .cloned()
        .collect();
    if !named.is_empty() || ok {
        named
    } else {
        serials.to_vec()
    }
}

/// Whether `detail` has `serial: ` as a whole word (so `emulator-5554` doesn't match
/// inside `emulator-55541`).
fn names_phone(detail: &str, serial: &str) -> bool {
    if serial.is_empty() {
        return false;
    }
    let needle = format!("{serial}: ");
    let mut from = 0;
    while let Some(pos) = detail[from..].find(&needle) {
        let at = from + pos;
        let before = detail[..at].chars().next_back();
        if before.is_none_or(|c| matches!(c, ' ' | '(' | ';' | ',')) {
            return true;
        }
        from = at + needle.len();
    }
    false
}

/// Screenshots saved during the run, per phone in the order of `serials`. A "Screenshot"
/// step saves `<serial>_<unix seconds>.png` in the screenshots folder.
fn find_screenshots(
    dir: &Path,
    serials: &[String],
    started_ms: u64,
    ended_ms: u64,
) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new(); serials.len()];
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    let (from, to) = (started_ms / 1000, ended_ms.div_ceil(1000));
    let prefixes: Vec<String> = serials
        .iter()
        .map(|s| format!("{}_", crate::sanitize_filename(s)))
        .collect();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".png") else {
            continue;
        };
        for (i, prefix) in prefixes.iter().enumerate() {
            let Some(secs) = stem
                .strip_prefix(prefix.as_str())
                .and_then(|t| t.parse::<u64>().ok())
            else {
                continue;
            };
            if (from..=to).contains(&secs) && out[i].len() < MAX_SHOTS_PER_PHONE {
                out[i].push(entry.path().display().to_string());
            }
        }
    }
    for list in &mut out {
        list.sort();
    }
    out
}

// ---- The file ------------------------------------------------------------------------

pub fn history_file() -> PathBuf {
    app_data_dir().join(HISTORY_FILE)
}

/// Adds a run to the history, dropping the oldest runs once the file passes [`MAX_BYTES`].
pub fn append(record: &RunRecord) -> Result<(), String> {
    append_in(&app_data_dir(), record)
}

fn append_in(dir: &Path, record: &RunRecord) -> Result<(), String> {
    let line = serde_json::to_string(record).map_err(|e| e.to_string())? + "\n";
    let path = dir.join(HISTORY_FILE);
    let _lock = Lock::take(dir);
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    // One write of the whole line, so another process's line never lands inside it.
    f.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    drop(f);
    if fs::metadata(&path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        trim(&path)?;
    }
    Ok(())
}

/// Keeps the newest whole runs that fit in [`KEEP_BYTES`] and [`MAX_RUNS`]. Lines that
/// don't parse are dropped here, since they can't be shown anyway.
fn trim(path: &Path) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let mut kept: Vec<&str> = Vec::new();
    let mut size = 0;
    for line in text.lines().rev() {
        if serde_json::from_str::<RunRecord>(line).is_err() {
            continue;
        }
        if size + line.len() + 1 > KEEP_BYTES || kept.len() >= MAX_RUNS {
            break;
        }
        size += line.len() + 1;
        kept.push(line);
    }
    kept.reverse();
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    atomic_write(path, out.as_bytes())
}

/// All recorded runs, newest first, and how many lines were skipped as damaged.
pub fn load() -> (Vec<RunRecord>, usize) {
    load_in(&app_data_dir())
}

fn load_in(dir: &Path) -> (Vec<RunRecord>, usize) {
    let Ok(bytes) = fs::read(dir.join(HISTORY_FILE)) else {
        return (Vec::new(), 0);
    };
    parse(&String::from_utf8_lossy(&bytes))
}

fn parse(text: &str) -> (Vec<RunRecord>, usize) {
    let mut runs = Vec::new();
    let mut skipped = 0;
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<RunRecord>(line) {
            Ok(r) => runs.push(r),
            Err(_) => skipped += 1,
        }
    }
    (runs, skipped)
}

/// Forgets every recorded run. Screenshots stay where they are.
pub fn clear() -> Result<(), String> {
    let dir = app_data_dir();
    let _lock = Lock::take(&dir);
    match fs::remove_file(dir.join(HISTORY_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// A lock file held while the history is written. Another process waits for it up to
/// two seconds; a lock older than ten seconds was left by a process that died and is
/// taken over. Writing goes ahead without the lock rather than losing the run.
struct Lock(Option<PathBuf>);

impl Lock {
    fn take(dir: &Path) -> Lock {
        let path = dir.join(LOCK_FILE);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Lock(Some(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(10));
                    if stale {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                }
                Err(_) => return Lock(None),
            }
            if Instant::now() >= deadline {
                return Lock(None);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

// ---- Choosing and showing runs -------------------------------------------------------

/// Which runs to show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    /// Automation id, or a name or part of one (any case).
    pub automation: Option<String>,
    /// Phone serial.
    pub phone: Option<String>,
    pub failed_only: bool,
}

impl Filter {
    pub fn matches(&self, r: &RunRecord) -> bool {
        if self.failed_only && r.outcome == Outcome::Passed {
            return false;
        }
        if let Some(a) = self
            .automation
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            let a_low = a.to_lowercase();
            if r.automation_id != a && !r.automation_name.to_lowercase().contains(&a_low) {
                return false;
            }
        }
        if let Some(p) = self.phone.as_deref().filter(|p| !p.is_empty()) {
            if !r.phones.iter().any(|x| x.serial == p) {
                return false;
            }
        }
        true
    }
}

/// A run as an AI agent that may only use the `allowed` phones sees it: other phones are
/// left out, failed steps that only went wrong on them are dropped, and their serials are
/// replaced in the messages that are kept (steps report on every phone as `serial: why`).
/// `None` when the run used none of the allowed phones.
pub fn scoped_for(mut r: RunRecord, allowed: impl Fn(&str) -> bool) -> Option<RunRecord> {
    let hidden: Vec<String> = r
        .phones
        .iter()
        .filter(|p| !allowed(&p.serial))
        .map(|p| p.serial.clone())
        .collect();
    if hidden.is_empty() {
        return Some(r);
    }
    r.phones.retain(|p| allowed(&p.serial));
    if r.phones.is_empty() {
        return None;
    }
    let visible: Vec<String> = r.phones.iter().map(|p| p.serial.clone()).collect();
    let redact = |text: &str| {
        hidden
            .iter()
            .filter(|s| !s.is_empty())
            .fold(text.to_string(), |t, s| t.replace(s.as_str(), "another phone"))
    };
    r.failed_steps.retain(|f| {
        visible.iter().any(|s| names_phone(&f.message, s))
            || !hidden.iter().any(|s| names_phone(&f.message, s))
    });
    for f in &mut r.failed_steps {
        f.message = redact(&f.message);
    }
    for p in &mut r.phones {
        if let Some(f) = &mut p.failed {
            f.message = redact(&f.message);
        }
    }
    r.stopped_reason = redact(&r.stopped_reason);
    let phones_failed = r.phones.iter().filter(|p| p.outcome == Outcome::Failed).count();
    r.failed_count = r.failed_steps.len().max(phones_failed);
    if r.outcome == Outcome::Failed && r.failed_count == 0 {
        r.outcome = Outcome::Passed;
    }
    Some(r)
}

/// "1.2 s", "3 min 4 s", "1 h 5 min".
pub fn duration_label(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=9 => format!("{:.1} s", ms as f64 / 1000.0),
        10..=59 => format!("{s} s"),
        60..=3599 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s / 60) % 60),
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Local (year, month, day, hour, minute, second) of a Unix time in ms.
fn local_parts(unix_ms: u64) -> (i64, u32, u32, u64, u64, u64) {
    let secs = (unix_ms / 1000) as i64 + local_offset_secs(unix_ms / 1000);
    crate::applog::utc_parts(secs.max(0) as u64)
}

/// Local date and time, like `12 Dec 2026 14:03:09`.
pub fn time_label(unix_ms: u64) -> String {
    let (y, m, d, h, mi, s) = local_parts(unix_ms);
    format!(
        "{d} {} {y} {h:02}:{mi:02}:{s:02}",
        MONTHS[(m as usize).clamp(1, 12) - 1]
    )
}

/// Short local time for lists: `12 Dec 14:03` this year, `12 Dec 2025` before.
pub fn short_time_label(unix_ms: u64) -> String {
    let (y, m, d, h, mi, _) = local_parts(unix_ms);
    let month = MONTHS[(m as usize).clamp(1, 12) - 1];
    if y == local_parts(now_ms()).0 {
        format!("{d} {month} {h:02}:{mi:02}")
    } else {
        format!("{d} {month} {y}")
    }
}

/// Seconds to add to UTC for local time at `unix` (summer time included).
#[cfg(windows)]
fn local_offset_secs(unix: u64) -> i64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    // FILETIME counts 100 ns steps from 1601.
    let ticks = (unix + 11_644_473_600) * 10_000_000;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: both pointers are to valid FILETIMEs on the stack.
    if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } == 0 {
        return 0;
    }
    let local_ticks = ((local.dwHighDateTime as u64) << 32) | local.dwLowDateTime as u64;
    (local_ticks as i64 - ticks as i64) / 10_000_000
}

#[cfg(not(windows))]
fn local_offset_secs(_unix: u64) -> i64 {
    0
}

/// A short report of one run in Markdown, for sharing or keeping.
pub fn markdown_report(r: &RunRecord, phone_name: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# {} — {}\n\n",
        md(&r.automation_name),
        r.outcome.label()
    ));
    out.push_str(&format!(
        "- Started: {} by {}\n",
        time_label(r.started_ms),
        md(&r.started_by_label())
    ));
    out.push_str(&format!("- Took: {}\n", duration_label(r.duration_ms())));
    out.push_str(&format!(
        "- Steps run: {} in {} round(s), {} failed\n",
        r.steps_run, r.rounds, r.failed_count
    ));
    if !r.stopped_reason.is_empty() {
        out.push_str(&format!("- Stopped because: {}\n", md(&r.stopped_reason)));
    }
    out.push_str(
        "\n## Phones\n\n| Phone | Result | Took | Failed step |\n| :--- | :--- | --: | :--- |\n",
    );
    for p in &r.phones {
        let failed = p
            .failed
            .as_ref()
            .map(|f| format!("Step {} ({}): {}", f.step, md(&f.summary), md(&f.message)))
            .unwrap_or_default();
        out.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            md(&phone_name(&p.serial)),
            p.outcome.label(),
            duration_label(p.duration_ms),
            failed
        ));
    }
    if !r.failed_steps.is_empty() {
        out.push_str("\n## Failed steps\n\n");
        for f in &r.failed_steps {
            out.push_str(&format!(
                "- Round {}, step {} ({}): {}\n",
                f.round,
                f.step,
                md(&f.summary),
                md(&f.message)
            ));
        }
        if r.failed_count > r.failed_steps.len() {
            out.push_str(&format!(
                "- …and {} more\n",
                r.failed_count - r.failed_steps.len()
            ));
        }
    }
    let shots: Vec<&str> = r.screenshots().collect();
    if !shots.is_empty() {
        out.push_str("\n## Screenshots\n\n");
        for s in shots {
            let url = s.replace('\\', "/").replace(' ', "%20");
            out.push_str(&format!("- [{}](file:///{url})\n", md(s)));
        }
    }
    out
}

/// Text safe inside a Markdown table cell or list item.
fn md(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ")
}

fn cap(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max - 1).collect::<String>() + "…"
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::StepExecutionReport;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mp-history-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn agents_only_see_their_phones_in_a_run() {
        let fail = |step: usize, message: &str| FailedStep {
            round: 1,
            step,
            summary: "Tap text".into(),
            message: message.into(),
        };
        let phone = |serial: &str, failed: Option<FailedStep>| PhoneResult {
            serial: serial.into(),
            outcome: if failed.is_some() { Outcome::Failed } else { Outcome::Passed },
            failed,
            ..PhoneResult::default()
        };
        let both = "FAILED 0/2 (AAA111: not found; SECRET9: not found)";
        let run = RunRecord {
            outcome: Outcome::Failed,
            failed_count: 2,
            failed_steps: vec![fail(1, both), fail(2, "FAILED 1/2 (SECRET9: screen locked)")],
            phones: vec![phone("AAA111", Some(fail(1, both))), phone("SECRET9", Some(fail(1, both)))],
            ..RunRecord::default()
        };
        let allowed = |s: &str| s == "AAA111";

        let seen = scoped_for(run.clone(), allowed).unwrap();
        assert_eq!(seen.phones.len(), 1);
        assert_eq!(seen.failed_steps.len(), 1, "step 2 only failed on the hidden phone");
        assert_eq!(seen.failed_count, 1);
        let text = serde_json::to_string(&seen).unwrap();
        assert!(!text.contains("SECRET9"), "{text}");
        assert!(seen.failed_steps[0].message.contains("another phone: not found"));

        // Only the hidden phone failed: the agent's view of the run passed.
        let mut only_hidden = run.clone();
        only_hidden.failed_steps = vec![fail(2, "FAILED 1/2 (SECRET9: screen locked)")];
        only_hidden.phones = vec![phone("AAA111", None), phone("SECRET9", Some(fail(2, "x")))];
        let seen = scoped_for(only_hidden, allowed).unwrap();
        assert_eq!((seen.outcome, seen.failed_count), (Outcome::Passed, 0));

        // A run on hidden phones only is left out; with every phone allowed nothing changes.
        let mut elsewhere = run.clone();
        elsewhere.phones.retain(|p| p.serial == "SECRET9");
        assert!(scoped_for(elsewhere, allowed).is_none());
        assert_eq!(scoped_for(run.clone(), |_| true).unwrap(), run);
    }

    fn auto(steps: Vec<AutomationStep>) -> Automation {
        Automation {
            id: "auto-1".into(),
            name: "Daily check".into(),
            description: String::new(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            display: Default::default(),
            steps: crate::automation::Step::list(steps),
        }
    }

    fn log(step: usize, ok: bool, detail: &str) -> StepExecutionReport {
        StepExecutionReport {
            loop_index: 1,
            step_index: step,
            step_summary: format!("Step {}", step + 1),
            ok,
            detail: detail.into(),
        }
    }

    fn report(logs: Vec<StepExecutionReport>, cancelled: bool) -> RunReport {
        RunReport {
            automation_name: "Daily check".into(),
            completed: !cancelled,
            cancelled,
            steps_executed: logs.len(),
            logs,
        }
    }

    fn record_for(logs: Vec<StepExecutionReport>, cancelled: bool, serials: &[&str]) -> RunRecord {
        let serials: Vec<String> = serials.iter().map(|s| s.to_string()).collect();
        let mut rec = Recorder::start(&auto(vec![]), &serials, None, StartedBy::Cli, "");
        for (i, _) in logs.iter().enumerate() {
            rec.step_ends.push((i as u64 + 1) * 100);
        }
        let started = rec.started_ms;
        build_record(
            rec,
            &report(logs, cancelled),
            None,
            started + 1000,
            Vec::new(),
        )
    }

    #[test]
    fn phones_named_in_a_message_fail_there_and_others_pass() {
        let r = record_for(
            vec![
                log(0, true, "OK on 2/2 device(s)"),
                log(1, true, "OK 1/2 (emulator-5556: 'Sign in' not found)"),
                log(2, false, "OK 0/2 (emulator-5554: no; emulator-5556: no)"),
            ],
            false,
            &["emulator-5554", "emulator-5556"],
        );
        assert_eq!(r.outcome, Outcome::Failed);
        assert_eq!(r.failed_count, 1);
        let a = &r.phones[0];
        assert_eq!(a.outcome, Outcome::Failed);
        assert_eq!(a.failed.as_ref().unwrap().step, 3);
        assert_eq!(a.duration_ms, 300);
        let b = &r.phones[1];
        assert_eq!(b.failed.as_ref().unwrap().step, 2, "first failure is kept");
        assert_eq!(b.duration_ms, 200);
    }

    #[test]
    fn a_failed_step_naming_no_phone_fails_them_all() {
        let r = record_for(
            vec![log(0, false, "Tapped 'x' on 0/2 device(s); not seen on 2")],
            false,
            &["a1", "b2"],
        );
        assert!(r.phones.iter().all(|p| p.outcome == Outcome::Failed));
        let skipped = record_for(vec![log(0, true, SKIPPED_NO_PHONE)], false, &["a1"]);
        assert_eq!(skipped.outcome, Outcome::Passed);
    }

    #[test]
    fn serials_match_as_whole_words() {
        assert!(names_phone(
            "OK 0/1 (emulator-5554: offline)",
            "emulator-5554"
        ));
        assert!(!names_phone(
            "OK 0/1 (emulator-55541: offline)",
            "emulator-5554"
        ));
        assert!(!names_phone(
            "OK 0/1 (xemulator-5554: offline)",
            "emulator-5554"
        ));
        assert!(names_phone(
            "couldn't check a; emulator-5554: no answer",
            "emulator-5554"
        ));
    }

    #[test]
    fn stopped_runs_keep_the_reason() {
        let serials = vec!["a".to_string()];
        let rec = Recorder::start(
            &auto(vec![]),
            &serials,
            Some(3),
            StartedBy::Agent,
            "claude-code",
        );
        let started = rec.started_ms;
        let r = build_record(
            rec,
            &report(vec![], true),
            Some("PAUSED_BY_HUMAN"),
            started + 5,
            Vec::new(),
        );
        assert_eq!(r.outcome, Outcome::Stopped);
        assert_eq!(r.phones[0].outcome, Outcome::Stopped);
        assert_eq!(r.stopped_reason, "PAUSED_BY_HUMAN");
        assert_eq!(r.rounds, 3);
        assert_eq!(r.started_by_label(), "Claude Code");
    }

    #[test]
    fn damaged_lines_are_skipped_not_fatal() {
        let dir = temp_dir("damaged");
        let good = record_for(vec![log(0, true, "fine")], false, &["a"]);
        append_in(&dir, &good).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(dir.join(HISTORY_FILE))
            .unwrap()
            .write_all(b"{\"id\": \"half a li\n\xff\xfe garbage\n")
            .unwrap();
        let mut second = good.clone();
        second.id = "second".into();
        append_in(&dir, &second).unwrap();
        let (runs, skipped) = load_in(&dir);
        assert_eq!(skipped, 2);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id, "second", "newest first");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn old_files_and_missing_fields_still_read() {
        let (runs, skipped) = parse("{\"automation_name\":\"Old\",\"some_future_field\":1}\n");
        assert_eq!(skipped, 0);
        assert_eq!(runs[0].automation_name, "Old");
        assert_eq!(runs[0].outcome, Outcome::Passed);
    }

    #[test]
    fn the_file_is_capped_and_keeps_the_newest_runs() {
        let dir = temp_dir("cap");
        let mut r = record_for(
            vec![log(0, false, &"x".repeat(MAX_MESSAGE_CHARS))],
            false,
            &["a", "b", "c"],
        );
        let line_len = serde_json::to_string(&r).unwrap().len() as u64 + 1;
        let n = MAX_BYTES / line_len + 5;
        for i in 0..n {
            r.id = format!("run-{i}");
            append_in(&dir, &r).unwrap();
        }
        let size = fs::metadata(dir.join(HISTORY_FILE)).unwrap().len();
        assert!(size <= MAX_BYTES, "{size}");
        let (runs, skipped) = load_in(&dir);
        assert_eq!(skipped, 0);
        assert_eq!(runs[0].id, format!("run-{}", n - 1));
        assert!(runs.len() < n as usize);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn appends_from_many_threads_all_land_whole() {
        let dir = temp_dir("threads");
        let r = record_for(vec![log(0, true, "fine")], false, &["a"]);
        std::thread::scope(|s| {
            for t in 0..8 {
                let (dir, r) = (&dir, &r);
                s.spawn(move || {
                    for i in 0..25 {
                        let mut r = r.clone();
                        r.id = format!("{t}-{i}");
                        append_in(dir, &r).unwrap();
                    }
                });
            }
        });
        let (runs, skipped) = load_in(&dir);
        assert_eq!((runs.len(), skipped), (200, 0));
        assert!(!dir.join(LOCK_FILE).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn screenshots_saved_during_the_run_are_found_per_phone() {
        let dir = temp_dir("shots");
        for name in [
            "emulator-5554_100.png",
            "emulator-5554_105.png",
            "emulator-5554_99.png",
            "emulator-5556_102.png",
            "other_101.png",
            "emulator-5554_101.txt",
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let serials = vec!["emulator-5554".to_string(), "emulator-5556".to_string()];
        let found = find_screenshots(&dir, &serials, 100_000, 104_500);
        assert_eq!(found[0].len(), 2, "{:?}", found[0]);
        assert!(found[0][0].ends_with("emulator-5554_100.png"));
        assert_eq!(found[1].len(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn filters_pick_runs() {
        let r = record_for(vec![log(0, false, "a1: offline")], false, &["a1"]);
        assert!(Filter {
            automation: Some("daily".into()),
            ..Default::default()
        }
        .matches(&r));
        assert!(Filter {
            automation: Some("auto-1".into()),
            ..Default::default()
        }
        .matches(&r));
        assert!(!Filter {
            automation: Some("weekly".into()),
            ..Default::default()
        }
        .matches(&r));
        assert!(Filter {
            phone: Some("a1".into()),
            failed_only: true,
            ..Default::default()
        }
        .matches(&r));
        assert!(!Filter {
            phone: Some("b2".into()),
            ..Default::default()
        }
        .matches(&r));
        let ok = record_for(vec![log(0, true, "fine")], false, &["a1"]);
        assert!(!Filter {
            failed_only: true,
            ..Default::default()
        }
        .matches(&ok));
    }

    #[test]
    fn reports_and_labels_read_well() {
        assert_eq!(duration_label(1234), "1.2 s");
        assert_eq!(duration_label(65_000), "1 min 5 s");
        let mut r = record_for(vec![log(0, false, "a1: off | line")], false, &["a1"]);
        r.phones[0].screenshots.push("C:\\Pics\\a 1.png".into());
        let md = markdown_report(&r, |s| format!("Phone {s}"));
        assert!(md.starts_with("# Daily check — Failed"));
        assert!(md.contains("| Phone a1 | Failed |"));
        assert!(md.contains("off \\| line"));
        assert!(md.contains("file:///C:/Pics/a%201.png"));
    }
}

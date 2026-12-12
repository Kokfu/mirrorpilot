//! The app log (`logs\app.log`) and crash reports (`logs\crash-<UTC time>.txt`).
//!
//! The app log is a small text file for troubleshooting: one line per event,
//! `UTC time  LEVEL  message`, rotated at 1 MB to `app.log.1` (one old file is kept). It
//! records errors the user was shown, mirror start failures, finished automation runs,
//! caught panics and set-aside data files. It never records typed text, PINs, notes or
//! settings contents; quoted text in error messages is replaced with `…` (see
//! [`redact_quoted`]).
//!
//! A panic hook ([`install_panic_hook`]) writes a crash report for every panic: program,
//! version, Windows version, thread, message, location and a backtrace, with addresses,
//! mDNS names and profile folders replaced (see [`crate::diagnostics::scrub`]). The GUI shows a
//! notice on the next start for a report newer than the last one acknowledged (a marker
//! file in `logs`, so the settings file format stays unchanged).

use std::cell::{Cell, RefCell};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The app log rotates once it would grow past this many bytes.
pub const APP_LOG_MAX_BYTES: u64 = 1_000_000;
/// File name of the app log in the logs folder.
pub const APP_LOG_NAME: &str = "app.log";
/// File name the previous app log is kept under.
pub const APP_LOG_OLD_NAME: &str = "app.log.1";
/// Crash reports are `crash-<yyyyMMdd-HHmmss>[-n].txt`.
pub const CRASH_PREFIX: &str = "crash-";
/// Holds the file name of the newest crash report the user has seen.
pub const CRASH_ACK_NAME: &str = "crash-acknowledged.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// UTC (year, month, day, hour, minute, second) for a Unix time.
pub(crate) fn utc_parts(unix: u64) -> (i64, u32, u32, u64, u64, u64) {
    let days = (unix / 86_400) as i64;
    let secs = unix % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs / 3600, (secs / 60) % 60, secs % 60)
}

/// `2026-12-12T09:05:03Z`.
pub fn utc_timestamp(unix: u64) -> String {
    let (y, m, d, h, mi, s) = utc_parts(unix);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `20261212-090503`, for file names.
pub fn file_stamp(unix: u64) -> String {
    let (y, m, d, h, mi, s) = utc_parts(unix);
    format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// One app-log line (without the line break): `UTC time  LEVEL  message`. Line breaks in
/// the message become ` / ` so every event stays on one line.
pub fn format_line(unix: u64, level: Level, message: &str) -> String {
    let flat: String = message
        .trim()
        .replace("\r\n", " / ")
        .replace(['\n', '\r'], " / ");
    format!("{}  {:<5}  {}", utc_timestamp(unix), level.as_str(), flat)
}

/// Replaces text in quotes ('…', "…", `…`, ‘…’, “…”) with `…`, so error messages that
/// echo what the user typed (a search text, a tap text) are logged without it. An
/// apostrophe inside a word ("couldn't") is left alone, and so is a quote escaped with a
/// backslash inside a `{:?}` string (`"say \"hi\" now"` is one quote).
pub fn redact_quoted(message: &str) -> String {
    let chars: Vec<char> = message.chars().collect();
    let mut out = String::with_capacity(message.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let close = match c {
            '\'' => Some('\''),
            '"' => Some('"'),
            '`' => Some('`'),
            '\u{2018}' => Some('\u{2019}'),
            '\u{201C}' => Some('\u{201D}'),
            _ => None,
        };
        let opens = close.is_some() && (i == 0 || !chars[i - 1].is_alphanumeric());
        if let (true, Some(close)) = (opens, close) {
            // The closing quote must not be followed by a letter or digit (an apostrophe),
            // nor be escaped (an odd number of backslashes before it, as `{:?}` writes).
            let escaped = |j: usize| {
                matches!(close, '"' | '\'')
                    && chars[i + 1..j]
                        .iter()
                        .rev()
                        .take_while(|&&b| b == '\\')
                        .count()
                        % 2
                        == 1
            };
            let end = (i + 1..chars.len()).find(|&j| {
                chars[j] == close
                    && chars.get(j + 1).is_none_or(|n| !n.is_alphanumeric())
                    && !escaped(j)
            });
            if let Some(end) = end {
                out.push(c);
                out.push('…');
                out.push(close);
                i = end + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

static LOG_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    /// This thread is inside [`append_line_in`] (a panic there must not log again).
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

/// Appends `line` to `dir\app.log`, first moving a log that would grow past `max_bytes`
/// to `app.log.1` (replacing the older one).
pub(crate) fn append_line_in(dir: &Path, line: &str, max_bytes: u64) -> std::io::Result<()> {
    if WRITING.with(|w| w.get()) {
        return Ok(());
    }
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    WRITING.with(|w| w.set(true));
    let result = append_locked(dir, line, max_bytes);
    WRITING.with(|w| w.set(false));
    result
}

fn append_locked(dir: &Path, line: &str, max_bytes: u64) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(APP_LOG_NAME);
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size > 0 && size + line.len() as u64 + 2 > max_bytes {
        let old = dir.join(APP_LOG_OLD_NAME);
        let _ = fs::remove_file(&old);
        fs::rename(&path, &old)?;
    }
    let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(format!("{line}\r\n").as_bytes())
}

/// Writes an event to the app log. Never fails loudly: a log that can't be written is
/// skipped. Tests don't write to the real log.
pub fn log(level: Level, message: &str) {
    if cfg!(test) {
        return;
    }
    let line = format_line(now_unix(), level, message);
    let _ = append_line_in(&crate::logs_dir(), &line, APP_LOG_MAX_BYTES);
}

pub fn info(message: &str) {
    log(Level::Info, message);
}

pub fn warn(message: &str) {
    log(Level::Warn, message);
}

pub fn error(message: &str) {
    log(Level::Error, message);
}

/// Logs an error the user was shown, with quoted text left out (see [`redact_quoted`]).
pub fn shown_error(message: &str) {
    error(&format!("Shown: {}", redact_quoted(message)));
}

/// Path of the current app log.
pub fn app_log_path() -> PathBuf {
    crate::logs_dir().join(APP_LOG_NAME)
}

/// The last `n` lines of the app log in `dir` (reading the rotated file too when the
/// current one is short), oldest first.
pub(crate) fn tail_lines_in(dir: &Path, n: usize) -> Vec<String> {
    let read = |name: &str| -> Vec<String> {
        fs::read(dir.join(name))
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut lines = read(APP_LOG_NAME);
    if lines.len() < n {
        let mut old = read(APP_LOG_OLD_NAME);
        old.append(&mut lines);
        lines = old;
    }
    let skip = lines.len().saturating_sub(n);
    lines.split_off(skip)
}

/// The last `n` app-log lines, oldest first.
pub fn tail_lines(n: usize) -> Vec<String> {
    tail_lines_in(&crate::logs_dir(), n)
}

/// Opens the logs folder (app log, crash reports, per-phone scrcpy logs) in Explorer.
pub fn open_logs_folder() -> Result<PathBuf, String> {
    let dir = crate::logs_dir();
    #[cfg(windows)]
    let spawned = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    #[cfg(not(windows))]
    let spawned = std::process::Command::new("xdg-open").arg(&dir).spawn();
    spawned.map_err(|e| format!("Couldn't open the logs folder: {e}"))?;
    Ok(dir)
}

// ── Windows version ────────────────────────────────────────────────────────────────────

/// `10.0.<build>.<revision> (<release>)` from the registry, read once per process.
pub fn windows_version() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE.get_or_init(read_windows_version).clone()
}

#[cfg(windows)]
fn read_windows_version() -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let get_sz = |name: &str| -> Option<String> {
        let name = wide(name);
        let mut buf = [0u16; 64];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: the buffer and its byte length are passed together; strings are terminated.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if rc != 0 {
            return None;
        }
        let chars = (len as usize / 2).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..chars]);
        let s = s.trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    };
    let get_dword = |name: &str| -> Option<u32> {
        let name = wide(name);
        let mut val: u32 = 0;
        let mut len = 4u32;
        // SAFETY: a 4-byte value with its size.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut val as *mut u32).cast(),
                &mut len,
            )
        };
        (rc == 0).then_some(val)
    };
    let build = get_sz("CurrentBuild")?;
    let major = get_dword("CurrentMajorVersionNumber").unwrap_or(10);
    let minor = get_dword("CurrentMinorVersionNumber").unwrap_or(0);
    let mut v = format!("{major}.{minor}.{build}");
    if let Some(ubr) = get_dword("UBR") {
        v.push_str(&format!(".{ubr}"));
    }
    if let Some(release) = get_sz("DisplayVersion") {
        v.push_str(&format!(" ({release})"));
    }
    Some(v)
}

#[cfg(not(windows))]
fn read_windows_version() -> Option<String> {
    None
}

// ── Crash reports ──────────────────────────────────────────────────────────────────────

thread_local! {
    /// Set while this thread's panic hook runs, so a panic inside it can't recurse.
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
    /// This thread's latest panic: its crash report's file name (when saved) and message.
    static LAST_PANIC: RefCell<Option<(Option<String>, String)>> = const { RefCell::new(None) };
}

/// Installs the panic hook that writes crash reports. Call it first thing in `main`;
/// `program` is the program's name ("mirrorpilot-gui"). The previous hook still runs, so
/// a command-line panic is printed as before.
pub fn install_panic_hook(program: &'static str) {
    // Read now, not while panicking.
    let _ = windows_version();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let reentered = IN_HOOK.with(|f| f.replace(true));
        if !reentered {
            let thread = std::thread::current();
            let thread_name = thread.name().unwrap_or("unnamed").to_string();
            let message = panic_payload_text(info.payload());
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown".to_string());
            let backtrace = std::backtrace::Backtrace::force_capture().to_string();
            let unix = now_unix();
            let text = scrubbed_crash_report_text(&CrashInfo {
                unix,
                program,
                version: env!("CARGO_PKG_VERSION"),
                windows: windows_version().as_deref(),
                thread: &thread_name,
                message: &message,
                location: &location,
                backtrace: &backtrace,
            });
            let saved = write_crash_report_in(&crate::logs_dir(), unix, &text);
            let saved_name = saved
                .as_ref()
                .ok()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            LAST_PANIC.with(|r| *r.borrow_mut() = Some((saved_name, message.clone())));
            let report = match &saved {
                Ok(p) => p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                Err(e) => format!("not saved ({e})"),
            };
            error(&format!(
                "Panic in thread {thread_name}: {} at {location}. Crash report: {report}",
                redact_quoted(&message)
            ));
            IN_HOOK.with(|f| f.set(false));
        }
        previous(info);
    }));
}

/// Text of a panic payload (`panic!("...")` message), or a placeholder.
pub fn panic_payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "(no message)".to_string()
    }
}

/// What goes into a crash report.
pub struct CrashInfo<'a> {
    pub unix: u64,
    pub program: &'a str,
    pub version: &'a str,
    pub windows: Option<&'a str>,
    pub thread: &'a str,
    pub message: &'a str,
    pub location: &'a str,
    pub backtrace: &'a str,
}

/// The crash report text. Holds only what the panic itself says, never settings, notes,
/// PINs or typed text.
pub fn crash_report_text(c: &CrashInfo) -> String {
    format!(
        "MirrorPilot crash report\r\n\
         Time (UTC): {}\r\n\
         Program: {} {}\r\n\
         Windows: {}\r\n\
         Thread: {}\r\n\
         Message: {}\r\n\
         Location: {}\r\n\
         \r\n\
         Backtrace:\r\n{}\r\n",
        utc_timestamp(c.unix),
        c.program,
        c.version,
        c.windows.unwrap_or("unknown"),
        c.thread,
        c.message,
        c.location,
        c.backtrace.replace("\r\n", "\n").replace('\n', "\r\n"),
    )
}

/// [`crash_report_text`] as it is saved: addresses, mDNS names and profile folders in the
/// message (or in the backtrace's paths) are replaced. Known serials are taken out when
/// the report is copied ([`crate::diagnostics::scrub_private`]): that needs the settings,
/// which aren't read while panicking.
pub fn scrubbed_crash_report_text(c: &CrashInfo) -> String {
    crate::diagnostics::scrub(
        &crash_report_text(c),
        &crate::diagnostics::profile_replacements(),
    )
}

/// Writes a crash report to `dir\crash-<stamp>.txt` (`-2`, `-3`... when taken).
pub(crate) fn write_crash_report_in(dir: &Path, unix: u64, text: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let base = format!("{CRASH_PREFIX}{}", file_stamp(unix));
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{base}.txt")
        } else {
            format!("{base}-{n}.txt")
        };
        let path = dir.join(&name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Sort key of a crash report name: (stamp, sequence). `None` for other files.
fn crash_key(name: &str) -> Option<(String, u32)> {
    let rest = name.strip_prefix(CRASH_PREFIX)?.strip_suffix(".txt")?;
    let (stamp, seq) = match rest.get(15..) {
        Some("") => (rest, 1),
        Some(tail) => (&rest[..15], tail.strip_prefix('-')?.parse().ok()?),
        None => return None,
    };
    let valid = stamp.len() == 15
        && stamp
            .char_indices()
            .all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() });
    valid.then(|| (stamp.to_string(), seq))
}

/// Crash report file names in `dir`, oldest first.
pub(crate) fn crash_reports_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| crash_key(n).is_some())
                .collect()
        })
        .unwrap_or_default();
    names.sort_by_key(|n| crash_key(n));
    names
}

/// Crash report file names in the logs folder, oldest first.
pub fn crash_reports() -> Vec<String> {
    crash_reports_in(&crate::logs_dir())
}

/// The newest crash report in `dir` that is newer than the acknowledged one, if any.
pub(crate) fn unacknowledged_crash_in(dir: &Path) -> Option<PathBuf> {
    let newest = crash_reports_in(dir).pop()?;
    let acked = fs::read_to_string(dir.join(CRASH_ACK_NAME))
        .ok()
        .and_then(|s| crash_key(s.trim()));
    match acked {
        Some(a) if crash_key(&newest).is_some_and(|k| k <= a) => None,
        _ => Some(dir.join(newest)),
    }
}

/// The newest crash report the user hasn't been told about.
pub fn unacknowledged_crash() -> Option<PathBuf> {
    unacknowledged_crash_in(&crate::logs_dir())
}

/// Records `report` (a crash report path or name) as seen, unless a newer one already is.
pub(crate) fn acknowledge_crash_in(dir: &Path, report: &str) -> Result<(), String> {
    let name = Path::new(report)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(key) = crash_key(&name) else {
        return Err(format!("{name} isn't a crash report"));
    };
    let current = fs::read_to_string(dir.join(CRASH_ACK_NAME))
        .ok()
        .and_then(|s| crash_key(s.trim()));
    if current.is_some_and(|c| c >= key) {
        return Ok(());
    }
    crate::atomic_write(&dir.join(CRASH_ACK_NAME), name.as_bytes())
}

/// Records a crash report as seen, so the "closed unexpectedly" notice doesn't show it.
pub fn acknowledge_crash(report: &str) -> Result<(), String> {
    acknowledge_crash_in(&crate::logs_dir(), report)
}

/// For a panic that was caught (the app carried on): logs it, marks its crash report as
/// seen (the user is told now, not on the next start) and returns the panic message,
/// shortened for a toast.
pub fn caught_panic(context: &str, payload: &(dyn std::any::Any + Send)) -> String {
    recover(context, Some(panic_payload_text(payload)))
}

/// Like [`caught_panic`], from a drop guard while the thread unwinds (the payload isn't
/// at hand there, so the message comes from the panic hook).
pub fn recovered_panic(context: &str) -> String {
    recover(context, None)
}

fn recover(context: &str, message: Option<String>) -> String {
    let (report, hook_message) = LAST_PANIC
        .with(|r| r.borrow_mut().take())
        .unwrap_or((None, "(no message)".to_string()));
    let message = message.unwrap_or(hook_message);
    error(&format!(
        "Caught a panic in {context}; the app carried on: {}",
        redact_quoted(&message)
    ));
    if let Some(name) = &report {
        let _ = acknowledge_crash(name);
    }
    let mut short: String = message.chars().take(160).collect();
    if short.len() < message.len() {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mirrorpilot-applog-{tag}-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn timestamps_are_utc() {
        assert_eq!(utc_timestamp(0), "1970-01-01T00:00:00Z");
        // 2026-12-12 09:05:03 UTC
        assert_eq!(utc_timestamp(1_797_066_303), "2026-12-12T09:05:03Z");
        assert_eq!(file_stamp(1_797_066_303), "20261212-090503");
        // Leap day.
        assert_eq!(utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn lines_have_time_level_and_one_line_message() {
        assert_eq!(
            format_line(1_797_066_303, Level::Error, "Mirror failed\nscrcpy exited"),
            "2026-12-12T09:05:03Z  ERROR  Mirror failed / scrcpy exited"
        );
        assert_eq!(
            format_line(0, Level::Info, "  started  "),
            "1970-01-01T00:00:00Z  INFO   started"
        );
        assert_eq!(
            format_line(0, Level::Warn, "x"),
            "1970-01-01T00:00:00Z  WARN   x"
        );
    }

    #[test]
    fn quoted_text_is_left_out() {
        assert_eq!(
            redact_quoted("Tapped 'my secret' on 0/2 (abc: not found)"),
            "Tapped '…' on 0/2 (abc: not found)"
        );
        assert_eq!(
            redact_quoted("Couldn't save settings: disk full"),
            "Couldn't save settings: disk full"
        );
        assert_eq!(
            redact_quoted("Can't run \"Login\" yet. It's empty"),
            "Can't run \"…\" yet. It's empty"
        );
        assert_eq!(redact_quoted("Search “hello” failed"), "Search “…” failed");
        assert_eq!(redact_quoted("an 'unclosed quote"), "an 'unclosed quote");
        assert_eq!(redact_quoted("'don't' stop"), "'…' stop");
    }

    #[test]
    fn backticks_count_as_quotes() {
        assert_eq!(
            redact_quoted("No app named `My Bank` on this phone"),
            "No app named `…` on this phone"
        );
        assert_eq!(redact_quoted("an `unclosed tick"), "an `unclosed tick");
    }

    #[test]
    fn an_escaped_quote_inside_a_debug_string_doesnt_end_it() {
        // `{:?}` of `say "hi" now` is `"say \"hi\" now"`.
        let debug = format!("Typed {:?} into the box", "say \"hi\" now");
        assert_eq!(debug, "Typed \"say \\\"hi\\\" now\" into the box");
        assert_eq!(redact_quoted(&debug), "Typed \"…\" into the box");
        // An escaped backslash before the closing quote doesn't escape it.
        assert_eq!(
            redact_quoted("path \"C:\\\\dir\\\\\" gone"),
            "path \"…\" gone"
        );
        assert_eq!(redact_quoted("char '\\'' bad"), "char '…' bad");
    }

    #[test]
    fn saved_crash_reports_leave_out_addresses_but_keep_versions() {
        let text = scrubbed_crash_report_text(&CrashInfo {
            unix: 1_797_066_303,
            program: "mirrorpilot-gui",
            version: "0.8.0",
            windows: Some("10.0.26300.1 (25H2)"),
            thread: "worker",
            message: "connect 192.168.1.23:41235 failed for \
                      adb-R58M12345-AbCdEf._adb-tls-connect._tcp via [fe80::1%wlan0]:5555",
            location: "src/lib.rs:10:5",
            backtrace: "0: mirrorpilot::adb::connect\n1: std::rt::lang_start",
        });
        for gone in ["192.168", "R58M12345", "fe80"] {
            assert!(!text.contains(gone), "{gone:?} left in {text}");
        }
        for want in [
            "Message: connect address 1 failed for phone 1 via address 2",
            "Program: mirrorpilot-gui 0.8.0",
            "Windows: 10.0.26300.1 (25H2)",
            "Location: src/lib.rs:10:5",
            "0: mirrorpilot::adb::connect",
        ] {
            assert!(text.contains(want), "missing {want:?} in {text}");
        }
    }

    #[test]
    fn log_rotates_past_the_limit_and_keeps_one_old_file() {
        let dir = temp_dir("rotate");
        let line = "x".repeat(40);
        for _ in 0..5 {
            append_line_in(&dir, &line, 100).unwrap();
        }
        // 42 bytes a line: two fit under 100, the third starts a new file.
        let current = fs::read_to_string(dir.join(APP_LOG_NAME)).unwrap();
        let old = fs::read_to_string(dir.join(APP_LOG_OLD_NAME)).unwrap();
        assert_eq!(current.lines().count(), 1);
        assert_eq!(old.lines().count(), 2);
        assert!(fs::metadata(dir.join(APP_LOG_NAME)).unwrap().len() <= 100);
        let names: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(names.len(), 2, "only app.log and app.log.1");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_reads_across_the_rotated_file() {
        let dir = temp_dir("tail");
        fs::write(dir.join(APP_LOG_OLD_NAME), "a\r\nb\r\nc\r\n").unwrap();
        fs::write(dir.join(APP_LOG_NAME), "d\r\ne\r\n").unwrap();
        assert_eq!(tail_lines_in(&dir, 3), vec!["c", "d", "e"]);
        assert_eq!(tail_lines_in(&dir, 2), vec!["d", "e"]);
        assert_eq!(tail_lines_in(&dir, 50).len(), 5);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_report_holds_the_basics() {
        let text = crash_report_text(&CrashInfo {
            unix: 1_797_066_303,
            program: "mirrorpilot-gui",
            version: "0.8.0",
            windows: Some("10.0.26300.1 (25H2)"),
            thread: "worker",
            message: "index out of bounds",
            location: "src/lib.rs:10:5",
            backtrace: "0: main\n1: start",
        });
        for want in [
            "Time (UTC): 2026-12-12T09:05:03Z",
            "Program: mirrorpilot-gui 0.8.0",
            "Windows: 10.0.26300.1 (25H2)",
            "Thread: worker",
            "Message: index out of bounds",
            "Location: src/lib.rs:10:5",
            "0: main\r\n1: start",
        ] {
            assert!(text.contains(want), "missing {want:?} in {text}");
        }
    }

    #[test]
    fn crash_files_are_named_by_time_and_acknowledged_once() {
        let dir = temp_dir("crash");
        assert_eq!(unacknowledged_crash_in(&dir), None);
        let a = write_crash_report_in(&dir, 1_797_066_303, "a").unwrap();
        let b = write_crash_report_in(&dir, 1_797_066_303, "b").unwrap();
        assert_eq!(a.file_name().unwrap(), "crash-20261212-090503.txt");
        assert_eq!(b.file_name().unwrap(), "crash-20261212-090503-2.txt");
        fs::write(dir.join("app.log"), "x").unwrap();
        assert_eq!(
            crash_reports_in(&dir),
            vec!["crash-20261212-090503.txt", "crash-20261212-090503-2.txt"]
        );
        // The newest one is shown until acknowledged.
        assert_eq!(unacknowledged_crash_in(&dir), Some(b.clone()));
        acknowledge_crash_in(&dir, &a.display().to_string()).unwrap();
        assert_eq!(unacknowledged_crash_in(&dir), Some(b.clone()));
        acknowledge_crash_in(&dir, "crash-20261212-090503-2.txt").unwrap();
        assert_eq!(unacknowledged_crash_in(&dir), None);
        // Acknowledging an older one doesn't bring the newer one back.
        acknowledge_crash_in(&dir, "crash-20261212-090503.txt").unwrap();
        assert_eq!(unacknowledged_crash_in(&dir), None);
        // A later crash shows again.
        let c = write_crash_report_in(&dir, 1_797_066_304, "c").unwrap();
        assert_eq!(unacknowledged_crash_in(&dir), Some(c));
        assert!(acknowledge_crash_in(&dir, "app.log").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_names_parse_strictly() {
        assert!(crash_key("crash-20261212-090503.txt").is_some());
        assert_eq!(crash_key("crash-20261212-090503-12.txt").unwrap().1, 12);
        assert!(crash_key("crash-acknowledged.txt").is_none());
        assert!(crash_key("crash-2026121x-090503.txt").is_none());
        assert!(crash_key("crash-20261212-090503-x.txt").is_none());
        assert!(crash_key("crash-20261212-090503.log").is_none());
    }

    #[test]
    fn caught_panics_give_a_short_message() {
        let payload = std::panic::catch_unwind(|| panic!("worker broke")).unwrap_err();
        assert_eq!(caught_panic("test", payload.as_ref()), "worker broke");
        let long: Box<dyn std::any::Any + Send> = Box::new("x".repeat(500));
        let short = caught_panic("test", long.as_ref());
        assert_eq!(short.chars().count(), 161);
        assert!(short.ends_with('…'));
    }

    #[test]
    fn payload_text_reads_str_and_string() {
        let a: Box<dyn std::any::Any + Send> = Box::new("boom");
        let b: Box<dyn std::any::Any + Send> = Box::new(String::from("bang"));
        let c: Box<dyn std::any::Any + Send> = Box::new(5u8);
        assert_eq!(panic_payload_text(a.as_ref()), "boom");
        assert_eq!(panic_payload_text(b.as_ref()), "bang");
        assert_eq!(panic_payload_text(c.as_ref()), "(no message)");
    }
}

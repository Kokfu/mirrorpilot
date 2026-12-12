//! "Ask me before acting": the MCP server asks, the person answers in the GUI.
//!
//! The two are separate processes, so they talk through small files in
//! `agent_approvals/` in the data folder. Every file is written whole with
//! `atomic_write`, so a reader never sees half a file.
//!
//! * `gui.json` — written by the GUI while it is ready to answer (the setting is on),
//!   removed when it stops. A file whose process is gone counts as "not open".
//! * `req-<id>.json` — one per waiting tool call, written and removed by the MCP server.
//!   `<id>` is 128 random bits, so a request can't be guessed or answered in advance.
//! * `ans-<id>.json` — the person's answer, written only by the GUI.
//! * `grants.json` — "Allow for 5 minutes" answers, written only by the GUI.
//!
//! No MCP tool can write files here (the only tool that writes saves `.png` files inside
//! the screenshots folder), so an agent can't approve its own requests.
//!
//! Nothing here polls while idle: the MCP server waits on a folder-change notification
//! only during a request, and the GUI's watcher thread sleeps on the same kind of
//! notification and runs only while the setting is on.

use super::AskGroup;
use crate::{app_data_dir, atomic_write};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DIR: &str = "agent_approvals";
const GUI_FILE: &str = "gui.json";
const GRANTS_FILE: &str = "grants.json";

/// How long "Allow for 5 minutes" lasts.
pub const GRANT_MINUTES: u64 = 5;
const GRANT_MS: u64 = GRANT_MINUTES * 60 * 1000;

/// Most phones listed in a request; more are counted, not named.
const MAX_PHONES: usize = 20;
/// Longest detail shown in a request.
const MAX_DETAIL: usize = 200;

/// What one tool call asks the person to allow. Holds no typed text, only its length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    /// The MCP server process that is waiting.
    pub pid: u32,
    /// AI app name from the MCP handshake.
    pub client: String,
    pub tool: String,
    pub group: AskGroup,
    /// Short, safe description: what to tap, how many characters, which link or app.
    #[serde(default)]
    pub detail: String,
    /// Phones named by the agent. Empty with `all_phones` means "every phone it may use".
    #[serde(default)]
    pub phones: Vec<String>,
    #[serde(default)]
    pub more_phones: usize,
    #[serde(default)]
    pub all_phones: bool,
    pub created_ms: u64,
    /// The request answers itself "no" (APPROVAL_TIMEOUT) at this time.
    pub expires_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny,
    /// Allow this call, and calls of the same kind from the same AI app for 5 minutes.
    AllowFor5Minutes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Answer {
    id: String,
    decision: Decision,
}

/// "Allow for 5 minutes": one AI app (MCP server process) and one kind of action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub pid: u32,
    pub client: String,
    pub group: AskGroup,
    pub until_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Presence {
    pid: u32,
    started_ms: u64,
}

/// How a request ended, as the MCP server sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The person clicked Allow.
    Allowed,
    /// The person clicked "Allow for 5 minutes" now or within the last 5 minutes.
    AllowedForAWhile,
    Denied,
    TimedOut,
    /// The GUI isn't open (or isn't ready to answer).
    Unavailable,
}

/// The details of a call, before it becomes a [`Request`].
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub client: String,
    pub tool: String,
    pub detail: String,
    pub phones: Vec<String>,
    pub all_phones: bool,
}

pub fn approvals_dir() -> PathBuf {
    app_data_dir().join(DIR)
}

fn now_ms() -> u64 {
    super::now_ms()
}

/// Letters, digits and spaces only from text an agent chose: no line breaks, no
/// right-to-left marks or other invisible characters that could make a prompt read
/// differently from what will happen.
fn clean(text: &str, max: usize) -> String {
    let mut out: String = text
        .chars()
        .map(|c| {
            if c.is_control() || is_invisible(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.chars().count() > max {
        out = out.chars().take(max - 1).collect::<String>() + "\u{2026}";
    }
    out
}

fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}'
        | '\u{feff}' | '\u{00ad}' | '\u{061c}' | '\u{180e}')
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn request_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("req-{id}.json"))
}

fn answer_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("ans-{id}.json"))
}

/// 128 random bits as 32 hex digits.
fn new_id() -> String {
    let mut bytes = [0u8; 16];
    fill_random(&mut bytes);
    crate::hex_encode(&bytes)
}

#[cfg(windows)]
fn fill_random(buf: &mut [u8]) {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };
    // SAFETY: the buffer pointer and length describe `buf`; no algorithm handle is
    // needed with BCRYPT_USE_SYSTEM_PREFERRED_RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        fill_random_fallback(buf);
    }
}

#[cfg(not(windows))]
fn fill_random(buf: &mut [u8]) {
    fill_random_fallback(buf);
}

/// std's hasher keys come from the operating system's random source.
fn fill_random_fallback(buf: &mut [u8]) {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    for (i, chunk) in buf.chunks_mut(8).enumerate() {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(now_ms());
        h.write_u32(std::process::id());
        h.write_usize(i);
        let v = h.finish().to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

// ── MCP server side ─────────────────────────────────────────────────────────────────

/// True when a live GUI said it is ready to answer.
fn gui_ready(dir: &Path, alive: &dyn Fn(u32) -> bool) -> bool {
    read_json::<Presence>(&dir.join(GUI_FILE)).is_some_and(|p| alive(p.pid))
}

fn load_grants(dir: &Path) -> Vec<Grant> {
    read_json(&dir.join(GRANTS_FILE)).unwrap_or_default()
}

fn has_grant(dir: &Path, pid: u32, group: AskGroup, now: u64) -> bool {
    load_grants(dir)
        .iter()
        .any(|g| g.pid == pid && g.group == group && g.until_ms > now)
}

/// Asks the person to allow one call and waits up to `timeout` for the answer.
pub fn ask(group: AskGroup, ask: Ask, timeout: Duration) -> Outcome {
    let dir = approvals_dir();
    let _ = fs::create_dir_all(&dir);
    ask_in(
        &dir,
        std::process::id(),
        group,
        ask,
        timeout,
        &crate::is_mirror_gui_pid_alive,
    )
}

fn ask_in(
    dir: &Path,
    pid: u32,
    group: AskGroup,
    ask: Ask,
    timeout: Duration,
    gui_alive: &dyn Fn(u32) -> bool,
) -> Outcome {
    if has_grant(dir, pid, group, now_ms()) {
        return Outcome::AllowedForAWhile;
    }
    if !gui_ready(dir, gui_alive) {
        return Outcome::Unavailable;
    }
    let created_ms = now_ms();
    let mut phones: Vec<String> = ask.phones.iter().map(|p| clean(p, 64)).collect();
    let more_phones = phones.len().saturating_sub(MAX_PHONES);
    phones.truncate(MAX_PHONES);
    let req = Request {
        id: new_id(),
        pid,
        client: clean(&ask.client, 64),
        tool: clean(&ask.tool, 64),
        group,
        detail: clean(&ask.detail, MAX_DETAIL),
        phones,
        more_phones,
        all_phones: ask.all_phones,
        created_ms,
        expires_ms: created_ms + timeout.as_millis() as u64,
    };
    let req_path = request_path(dir, &req.id);
    let ans_path = answer_path(dir, &req.id);
    // Watch before writing, so an answer that comes at once isn't missed.
    let watch = DirWatch::new(dir);
    let Ok(json) = serde_json::to_string(&req) else {
        return Outcome::Unavailable;
    };
    if atomic_write(&req_path, json.as_bytes()).is_err() {
        return Outcome::Unavailable;
    }
    let deadline = Instant::now() + timeout;
    let finish = |outcome: Outcome| {
        let _ = fs::remove_file(&req_path);
        let _ = fs::remove_file(&ans_path);
        outcome
    };
    loop {
        if let Some(answer) = read_json::<Answer>(&ans_path) {
            if answer.id == req.id {
                return finish(match answer.decision {
                    Decision::Allow => Outcome::Allowed,
                    Decision::AllowFor5Minutes => Outcome::AllowedForAWhile,
                    Decision::Deny => Outcome::Denied,
                });
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return finish(Outcome::TimedOut);
        }
        if !gui_ready(dir, gui_alive) {
            // MirrorPilot was closed (or the setting turned off) while we waited.
            return finish(Outcome::Unavailable);
        }
        // Wake on any change in the folder; at least once a second to notice a closed GUI.
        let wait = (deadline - now).min(Duration::from_secs(1));
        match &watch {
            Some(w) => w.wait(wait),
            None => std::thread::sleep(wait.min(Duration::from_millis(200))),
        }
    }
}

// ── GUI side ────────────────────────────────────────────────────────────────────────

/// Requests waiting for an answer, oldest first. Requests whose MCP server is gone or
/// that ran out of time are removed, and so are answers nobody is waiting for.
pub fn pending() -> Vec<Request> {
    pending_in(&approvals_dir(), &crate::is_mirror_cli_pid_alive, now_ms())
}

fn pending_in(dir: &Path, mcp_alive: &dyn Fn(u32) -> bool, now: u64) -> Vec<Request> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut answers = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name
            .strip_prefix("req-")
            .and_then(|n| n.strip_suffix(".json"))
        {
            if !valid_id(id) {
                continue;
            }
            match read_json::<Request>(&entry.path()) {
                Some(r) if r.id == id && now <= r.expires_ms + 5_000 && mcp_alive(r.pid) => {
                    if now < r.expires_ms {
                        out.push(r);
                    }
                }
                Some(_) => {
                    let _ = fs::remove_file(entry.path());
                }
                // Half-written files never appear (atomic writes); skip anything else.
                None => {}
            }
        } else if let Some(id) = name
            .strip_prefix("ans-")
            .and_then(|n| n.strip_suffix(".json"))
        {
            answers.push(id.to_string());
        }
    }
    for id in answers {
        if !request_path(dir, &id).exists() {
            let _ = fs::remove_file(answer_path(dir, &id));
        }
    }
    out.sort_by_key(|r| r.created_ms);
    out
}

/// The person's answer to `req`. "Allow for 5 minutes" is saved as a grant first, so
/// the agent's next call of the same kind doesn't ask again.
pub fn answer(req: &Request, decision: Decision) -> Result<(), String> {
    answer_in(&approvals_dir(), req, decision, now_ms())
}

fn answer_in(dir: &Path, req: &Request, decision: Decision, now: u64) -> Result<(), String> {
    if !valid_id(&req.id) {
        return Err("not a request MirrorPilot made".into());
    }
    if decision == Decision::AllowFor5Minutes {
        let mut grants: Vec<Grant> = load_grants(dir)
            .into_iter()
            .filter(|g| g.until_ms > now && !(g.pid == req.pid && g.group == req.group))
            .collect();
        grants.push(Grant {
            pid: req.pid,
            client: req.client.clone(),
            group: req.group,
            until_ms: now + GRANT_MS,
        });
        save_grants(dir, &grants)?;
    }
    let json = serde_json::to_string(&Answer {
        id: req.id.clone(),
        decision,
    })
    .map_err(|e| e.to_string())?;
    atomic_write(&answer_path(dir, &req.id), json.as_bytes())
}

fn save_grants(dir: &Path, grants: &[Grant]) -> Result<(), String> {
    if grants.is_empty() {
        return match fs::remove_file(dir.join(GRANTS_FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let json = serde_json::to_string_pretty(grants).map_err(|e| e.to_string())?;
    atomic_write(&dir.join(GRANTS_FILE), json.as_bytes())
}

/// "Allow for 5 minutes" answers that still apply: not over, and their AI app (MCP
/// server process) still running.
pub fn active_grants() -> Vec<Grant> {
    let now = now_ms();
    load_grants(&approvals_dir())
        .into_iter()
        .filter(|g| g.until_ms > now && crate::is_mirror_cli_pid_alive(g.pid))
        .collect()
}

/// Ends every "Allow for 5 minutes" at once.
pub fn end_grants() -> Result<(), String> {
    save_grants(&approvals_dir(), &[])
}

/// While this lives, the GUI is ready to answer: `gui.json` names it and a thread
/// calls `on_change` whenever something in the folder changes. The thread sleeps on a
/// folder-change notification; it never polls. Dropping it stops both.
pub struct Watcher {
    dir: PathBuf,
    stop: StopSignal,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watcher {
    pub fn start(on_change: impl Fn() + Send + 'static) -> Result<Self, String> {
        Self::start_in(approvals_dir(), on_change)
    }

    fn start_in(dir: PathBuf, on_change: impl Fn() + Send + 'static) -> Result<Self, String> {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let watch = DirWatch::new(&dir).ok_or("couldn't watch the approvals folder")?;
        let stop = StopSignal::new()?;
        let stop_for_thread = stop.clone_for_thread();
        let thread = std::thread::Builder::new()
            .name("agent-approvals".into())
            .spawn(move || {
                while watch.wait_or_stop(&stop_for_thread) {
                    on_change();
                }
            })
            .map_err(|e| e.to_string())?;
        let presence = Presence {
            pid: std::process::id(),
            started_ms: now_ms(),
        };
        let json = serde_json::to_string(&presence).map_err(|e| e.to_string())?;
        let me = Self {
            dir,
            stop,
            thread: Some(thread),
        };
        atomic_write(&me.dir.join(GUI_FILE), json.as_bytes())?;
        Ok(me)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let path = self.dir.join(GUI_FILE);
        if read_json::<Presence>(&path).is_some_and(|p| p.pid == std::process::id()) {
            let _ = fs::remove_file(&path);
        }
        self.stop.signal();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ── Waiting for folder changes ──────────────────────────────────────────────────────

#[cfg(windows)]
mod watch {
    use std::path::Path;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
    };

    /// A folder-change notification handle (no subfolders).
    pub struct DirWatch(usize);

    impl DirWatch {
        pub fn new(dir: &Path) -> Option<Self> {
            let wide: Vec<u16> = dir
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives the call.
            let h = unsafe {
                FindFirstChangeNotificationW(
                    wide.as_ptr(),
                    0,
                    FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                )
            };
            (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(Self(h as usize))
        }

        fn handle(&self) -> HANDLE {
            self.0 as HANDLE
        }

        /// Returns after a change in the folder or after `timeout`, whichever is first.
        pub fn wait(&self, timeout: Duration) {
            let ms = timeout.as_millis().min(u32::MAX as u128 - 1) as u32;
            // SAFETY: the handle is a live change notification owned by `self`.
            unsafe {
                if WaitForSingleObject(self.handle(), ms) == WAIT_OBJECT_0 {
                    FindNextChangeNotification(self.handle());
                }
            }
        }

        /// Sleeps until the folder changes (true) or `stop` is signalled (false).
        pub fn wait_or_stop(&self, stop: &StopSignal) -> bool {
            let handles = [self.handle(), stop.0 as HANDLE];
            // SAFETY: both handles are live: `self` owns the first and the second is
            // closed only after this thread has been joined.
            unsafe {
                let r = WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE);
                if r == WAIT_OBJECT_0 {
                    FindNextChangeNotification(self.handle());
                    true
                } else {
                    false
                }
            }
        }
    }

    impl Drop for DirWatch {
        fn drop(&mut self) {
            // SAFETY: closes the handle this value owns, once.
            unsafe {
                FindCloseChangeNotification(self.handle());
            }
        }
    }

    /// A manual-reset event used to wake the watcher thread for good.
    pub struct StopSignal(usize, bool);

    impl StopSignal {
        pub fn new() -> Result<Self, String> {
            // SAFETY: plain unnamed event; no pointers are kept.
            let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if h.is_null() {
                Err("couldn't create an event".into())
            } else {
                Ok(Self(h as usize, true))
            }
        }

        /// A copy of the handle that doesn't close it (the owner closes it after join).
        pub fn clone_for_thread(&self) -> Self {
            Self(self.0, false)
        }

        pub fn signal(&self) {
            // SAFETY: the event handle is live while its owner lives.
            unsafe {
                SetEvent(self.0 as HANDLE);
            }
        }
    }

    impl Drop for StopSignal {
        fn drop(&mut self) {
            if self.1 {
                // SAFETY: only the owning copy closes the handle, once.
                unsafe {
                    CloseHandle(self.0 as HANDLE);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod watch {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Other systems: a gentle 250 ms check (MirrorPilot's GUI is Windows-only).
    pub struct DirWatch;

    impl DirWatch {
        pub fn new(_dir: &Path) -> Option<Self> {
            Some(Self)
        }

        pub fn wait(&self, timeout: Duration) {
            std::thread::sleep(timeout.min(Duration::from_millis(250)));
        }

        pub fn wait_or_stop(&self, stop: &StopSignal) -> bool {
            std::thread::sleep(Duration::from_millis(250));
            !stop.0.load(Ordering::Relaxed)
        }
    }

    pub struct StopSignal(Arc<AtomicBool>);

    impl StopSignal {
        pub fn new() -> Result<Self, String> {
            Ok(Self(Arc::new(AtomicBool::new(false))))
        }

        pub fn clone_for_thread(&self) -> Self {
            Self(self.0.clone())
        }

        pub fn signal(&self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

use watch::{DirWatch, StopSignal};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "mirrorpilot-approvals-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn gui_here(d: &Path) {
        let p = Presence {
            pid: 4242,
            started_ms: 0,
        };
        fs::write(d.join(GUI_FILE), serde_json::to_string(&p).unwrap()).unwrap();
    }

    fn sample() -> Ask {
        Ask {
            client: "claude-code".into(),
            tool: "type_text".into(),
            detail: "12 characters".into(),
            phones: vec!["emulator-5554".into()],
            all_phones: false,
        }
    }

    /// Plays the GUI: answers the first request it sees with `decision`.
    fn answer_soon(d: PathBuf, decision: Decision) -> std::thread::JoinHandle<Option<Request>> {
        std::thread::spawn(move || {
            for _ in 0..200 {
                let reqs = pending_in(&d, &|_| true, now_ms());
                if let Some(r) = reqs.first() {
                    answer_in(&d, r, decision, now_ms()).unwrap();
                    return Some(r.clone());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        })
    }

    #[test]
    fn no_gui_means_unavailable_at_once() {
        let d = dir("nogui");
        let t = Instant::now();
        let out = ask_in(
            &d,
            1,
            AskGroup::Control,
            sample(),
            Duration::from_secs(30),
            &|_| true,
        );
        assert_eq!(out, Outcome::Unavailable);
        // A gui.json whose process is gone is the same as no GUI.
        gui_here(&d);
        let out = ask_in(
            &d,
            1,
            AskGroup::Control,
            sample(),
            Duration::from_secs(30),
            &|_| false,
        );
        assert_eq!(out, Outcome::Unavailable);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert!(pending_in(&d, &|_| true, now_ms()).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn allow_and_deny_reach_the_waiting_call_and_clean_up() {
        let d = dir("answer");
        gui_here(&d);
        for (decision, want) in [
            (Decision::Allow, Outcome::Allowed),
            (Decision::Deny, Outcome::Denied),
        ] {
            let gui = answer_soon(d.clone(), decision);
            let out = ask_in(
                &d,
                7,
                AskGroup::Control,
                sample(),
                Duration::from_secs(10),
                &|_| true,
            );
            assert_eq!(out, want);
            let req = gui.join().unwrap().expect("the GUI saw the request");
            assert_eq!(req.tool, "type_text");
            assert_eq!(req.detail, "12 characters");
            assert_eq!(req.phones, vec!["emulator-5554".to_string()]);
            assert!(valid_id(&req.id));
            assert!(!request_path(&d, &req.id).exists());
            assert!(!answer_path(&d, &req.id).exists());
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn allow_for_5_minutes_covers_the_same_app_and_kind_only() {
        let d = dir("grant");
        gui_here(&d);
        let gui = answer_soon(d.clone(), Decision::AllowFor5Minutes);
        let out = ask_in(
            &d,
            7,
            AskGroup::Control,
            sample(),
            Duration::from_secs(10),
            &|_| true,
        );
        assert_eq!(out, Outcome::AllowedForAWhile);
        gui.join().unwrap();
        // Same app, same kind: no question.
        let out = ask_in(
            &d,
            7,
            AskGroup::Control,
            sample(),
            Duration::from_millis(50),
            &|_| true,
        );
        assert_eq!(out, Outcome::AllowedForAWhile);
        // Another kind, or another app: asks again (and times out here).
        let out = ask_in(
            &d,
            7,
            AskGroup::OpenOrLaunch,
            sample(),
            Duration::from_millis(50),
            &|_| true,
        );
        assert_eq!(out, Outcome::TimedOut);
        let out = ask_in(
            &d,
            8,
            AskGroup::Control,
            sample(),
            Duration::from_millis(50),
            &|_| true,
        );
        assert_eq!(out, Outcome::TimedOut);
        // Expired grants don't count.
        assert!(!has_grant(
            &d,
            7,
            AskGroup::Control,
            now_ms() + GRANT_MS + 1
        ));
        save_grants(&d, &[]).unwrap();
        assert!(!has_grant(&d, 7, AskGroup::Control, now_ms()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unanswered_requests_time_out_and_disappear() {
        let d = dir("timeout");
        gui_here(&d);
        let t = Instant::now();
        let out = ask_in(
            &d,
            7,
            AskGroup::Control,
            sample(),
            Duration::from_millis(300),
            &|_| true,
        );
        assert_eq!(out, Outcome::TimedOut);
        assert!(t.elapsed() >= Duration::from_millis(300));
        assert!(t.elapsed() < Duration::from_secs(3));
        assert_eq!(
            fs::read_dir(&d).unwrap().count(),
            1,
            "only gui.json is left"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_answer_for_another_request_is_ignored() {
        let d = dir("wrongid");
        gui_here(&d);
        let dd = d.clone();
        let gui = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some(r) = pending_in(&dd, &|_| true, now_ms()).first() {
                    // Right file name, wrong id inside: not an answer to this request.
                    let fake = Answer {
                        id: "0".repeat(32),
                        decision: Decision::Allow,
                    };
                    fs::write(
                        answer_path(&dd, &r.id),
                        serde_json::to_string(&fake).unwrap(),
                    )
                    .unwrap();
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let out = ask_in(
            &d,
            7,
            AskGroup::Control,
            sample(),
            Duration::from_millis(600),
            &|_| true,
        );
        gui.join().unwrap();
        assert_eq!(out, Outcome::TimedOut);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn stale_requests_and_orphan_answers_are_cleaned_up() {
        let d = dir("stale");
        let now = now_ms();
        let mk = |id: &str, pid: u32, expires_ms: u64| Request {
            id: id.into(),
            pid,
            client: "x".into(),
            tool: "tap_text".into(),
            group: AskGroup::Control,
            detail: String::new(),
            phones: vec![],
            more_phones: 0,
            all_phones: true,
            created_ms: now,
            expires_ms,
        };
        let live = mk(&"a".repeat(32), 1, now + 60_000);
        let dead = mk(&"b".repeat(32), 2, now + 60_000);
        let old = mk(&"c".repeat(32), 1, now - 10_000);
        for r in [&live, &dead, &old] {
            fs::write(request_path(&d, &r.id), serde_json::to_string(r).unwrap()).unwrap();
        }
        fs::write(answer_path(&d, &"d".repeat(32)), "{}").unwrap();
        // A file whose name and content disagree is not shown.
        fs::write(
            request_path(&d, &"e".repeat(32)),
            serde_json::to_string(&live).unwrap(),
        )
        .unwrap();
        let got = pending_in(&d, &|pid| pid == 1, now);
        assert_eq!(got, vec![live.clone()]);
        assert!(!request_path(&d, &dead.id).exists());
        assert!(!request_path(&d, &old.id).exists());
        assert!(!answer_path(&d, &"d".repeat(32)).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn agent_text_is_cleaned_before_it_is_shown() {
        assert_eq!(clean("Tap\n\u{202e}Allow\u{200b} me", 50), "Tap Allow me");
        let long = "x".repeat(500);
        assert_eq!(clean(&long, MAX_DETAIL).chars().count(), MAX_DETAIL);
        assert!(valid_id(&new_id()));
        assert_ne!(new_id(), new_id());
        assert!(!valid_id("../../etc"));
        assert!(!valid_id(&"A".repeat(32)));
    }

    #[test]
    fn watcher_announces_the_gui_and_wakes_on_changes() {
        let d = dir("watcher");
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let w = Watcher::start_in(d.clone(), move || {
            h.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
        assert!(gui_ready(&d, &|pid| pid == std::process::id()));
        fs::write(d.join("req-x.json"), "{}").unwrap();
        for _ in 0..100 {
            if hits.load(Ordering::Relaxed) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(hits.load(Ordering::Relaxed) > 0);
        drop(w);
        assert!(!d.join(GUI_FILE).exists());
        let _ = fs::remove_dir_all(&d);
    }
}

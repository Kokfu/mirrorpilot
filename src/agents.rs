//! What AI agents may do, which AI apps are connected, and what they did recently.
//!
//! Shared by the MCP server (`adb-mirror mcp`, which enforces and records) and the GUI
//! (which shows and edits). Everything lives in small files in the data folder so the two
//! processes never need to talk to each other directly:
//!
//! * `agent_permissions.json` — switches on the AI Agents page. Missing means "everything
//!   allowed" (the behaviour before the switches existed); unreadable or malformed means
//!   "read-only" (fail closed).
//! * `mcp_clients/<pid>.json` — one file per running MCP server, naming the AI app.
//! * `agent_activity.jsonl` — the last ~100 tool calls, newest last.
//! * `agent_approvals/` — "Ask me before acting" requests and answers (see [`approvals`]).

pub mod approvals;

use crate::{app_data_dir, atomic_write};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Client name used by the GUI's "Test connection"; never shown as a connected app.
/// Its tool calls are still logged like any other client's, since any client can claim it.
pub const TEST_CLIENT_NAME: &str = "mirrorpilot-connection-test";

const PERMISSIONS_FILE: &str = "agent_permissions.json";
const ACTIVITY_FILE: &str = "agent_activity.jsonl";
const CLIENTS_DIR: &str = "mcp_clients";
const ACTIVITY_MAX_BYTES: u64 = 64 * 1024;
const ACTIVITY_KEEP: usize = 100;

/// What kind of access a tool needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolClass {
    /// Looks only: lists, status, screenshots, UI tree, logs. Always allowed.
    Read,
    /// Taps, types, swipes, keys, links, apps, unlock, mirror windows.
    Control,
    /// Installs apps or runs saved automations.
    InstallOrAutomation,
}

pub fn tool_class(name: &str) -> ToolClass {
    match name {
        "list_devices" | "get_status" | "doctor" | "get_ui_tree" | "capture_screenshot"
        | "current_app" | "read_logcat" | "list_automations" | "list_pictures"
        | "list_runs" => ToolClass::Read,
        "install_apk" | "run_automation" => ToolClass::InstallOrAutomation,
        _ => ToolClass::Control,
    }
}

/// Which "Ask me first" choice covers a tool. Read-only tools have none: they never ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskGroup {
    /// Tap, type, swipe, keys, unlock.
    Control,
    /// Install APKs, run saved automations.
    InstallOrAutomation,
    /// Open a link, open an app.
    OpenOrLaunch,
    /// Everything else that changes something (mirror windows, tools added later):
    /// asked only with "Before every action".
    Other,
}

impl AskGroup {
    /// Plain words for the AI Agents page and the prompt.
    pub fn label(self) -> &'static str {
        match self {
            AskGroup::Control => "Control phones",
            AskGroup::InstallOrAutomation => "Install apps & run automations",
            AskGroup::OpenOrLaunch => "Open links & apps",
            AskGroup::Other => "Other actions",
        }
    }
}

/// The one place that says which tools ask first. A new tool is read-only only when
/// [`tool_class`] lists it as such; any other new tool asks with "Before every action".
pub fn ask_group(tool: &str) -> Option<AskGroup> {
    if tool_class(tool) == ToolClass::Read {
        return None;
    }
    Some(match tool {
        "tap_text" | "tap_position" | "scroll" | "type_text" | "press_key" | "unlock_devices" => {
            AskGroup::Control
        }
        "install_apk" | "run_automation" => AskGroup::InstallOrAutomation,
        "open_url" | "launch_app" => AskGroup::OpenOrLaunch,
        _ => AskGroup::Other,
    })
}

/// Shortest and longest wait for an answer, and the default.
pub const ASK_TIMEOUT_MIN_SECS: u32 = 10;
pub const ASK_TIMEOUT_MAX_SECS: u32 = 600;
/// Under 60 s on purpose: many AI apps give up on a tool call after 60 s.
pub const ASK_TIMEOUT_DEFAULT_SECS: u32 = 45;

fn default_ask_timeout() -> u32 {
    ASK_TIMEOUT_DEFAULT_SECS
}

/// "Ask me before acting". All off by default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskFirst {
    /// Ask before every tool that changes something.
    #[serde(default)]
    pub every: bool,
    #[serde(default)]
    pub control: bool,
    #[serde(default)]
    pub install_and_automations: bool,
    #[serde(default)]
    pub open_and_launch: bool,
    /// How long to wait for an answer before refusing with APPROVAL_TIMEOUT.
    #[serde(default = "default_ask_timeout")]
    pub timeout_secs: u32,
}

impl Default for AskFirst {
    fn default() -> Self {
        Self {
            every: false,
            control: false,
            install_and_automations: false,
            open_and_launch: false,
            timeout_secs: ASK_TIMEOUT_DEFAULT_SECS,
        }
    }
}

impl AskFirst {
    /// True when any tool asks first (the GUI then gets ready to answer).
    pub fn enabled(&self) -> bool {
        self.every || self.control || self.install_and_automations || self.open_and_launch
    }

    pub fn asks(&self, group: AskGroup) -> bool {
        self.every
            || match group {
                AskGroup::Control => self.control,
                AskGroup::InstallOrAutomation => self.install_and_automations,
                AskGroup::OpenOrLaunch => self.open_and_launch,
                AskGroup::Other => false,
            }
    }

    /// Whether `tool` asks first with these settings.
    pub fn asks_for_tool(&self, tool: &str) -> Option<AskGroup> {
        let group = ask_group(tool)?;
        // An automation's steps unlock, tap, type and open links and apps, so running one
        // asks whenever any of those asks (as the "Control phones" switch also covers it).
        if tool == "run_automation" && (self.control || self.open_and_launch) {
            return Some(group);
        }
        self.asks(group).then_some(group)
    }

    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            self.timeout_secs
                .clamp(ASK_TIMEOUT_MIN_SECS, ASK_TIMEOUT_MAX_SECS) as u64,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPermissions {
    /// Tap, type, swipe, press keys, open apps and links, unlock, start/stop mirrors.
    pub control: bool,
    /// Install APKs and run saved automations.
    pub install_and_automations: bool,
    /// When not empty, agents may only see and act on these phones (by serial).
    #[serde(default)]
    pub only_serials: Vec<String>,
    /// "Ask me before acting" (added in 0.9; older versions ignore it).
    #[serde(default)]
    pub ask: AskFirst,
}

impl Default for AgentPermissions {
    fn default() -> Self {
        Self {
            control: true,
            install_and_automations: true,
            only_serials: Vec::new(),
            ask: AskFirst::default(),
        }
    }
}

impl AgentPermissions {
    /// Used when the permissions file can't be read: agents may only look.
    pub fn read_only() -> Self {
        Self {
            control: false,
            install_and_automations: false,
            only_serials: Vec::new(),
            ask: AskFirst::default(),
        }
    }

    pub fn allows(&self, class: ToolClass) -> bool {
        match class {
            ToolClass::Read => true,
            ToolClass::Control => self.control,
            ToolClass::InstallOrAutomation => self.install_and_automations,
        }
    }

    pub fn allows_serial(&self, serial: &str) -> bool {
        self.only_serials.is_empty() || self.only_serials.iter().any(|s| s == serial)
    }

    /// The refusal an agent gets for `tool`, or `None` when these switches allow it.
    /// `run_automation` also needs "Control phones": its steps unlock, tap, type and
    /// open links.
    pub fn refusal_for_tool(&self, tool: &str) -> Option<&'static str> {
        if tool == "run_automation" && !self.control {
            return refusal_for(ToolClass::Control);
        }
        let class = tool_class(tool);
        if self.allows(class) {
            None
        } else {
            Some(refusal_for(class).unwrap_or("NOT_PERMITTED"))
        }
    }
}

/// Current permissions, and whether the file was unreadable (then read-only applies).
pub fn load_permissions() -> (AgentPermissions, bool) {
    load_permissions_in(&app_data_dir())
}

fn load_permissions_in(dir: &Path) -> (AgentPermissions, bool) {
    match fs::read_to_string(dir.join(PERMISSIONS_FILE)) {
        Ok(text) => match serde_json::from_str::<AgentPermissions>(&text) {
            Ok(p) => (p, false),
            Err(_) => (AgentPermissions::read_only(), true),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (AgentPermissions::default(), false),
        Err(_) => (AgentPermissions::read_only(), true),
    }
}

pub fn save_permissions(perms: &AgentPermissions) -> Result<(), String> {
    save_permissions_in(&app_data_dir(), perms)
}

fn save_permissions_in(dir: &Path, perms: &AgentPermissions) -> Result<(), String> {
    let json = serde_json::to_string_pretty(perms).map_err(|e| e.to_string())?;
    atomic_write(&dir.join(PERMISSIONS_FILE), json.as_bytes())
}

/// The refusal an agent gets for a tool its permissions don't cover.
pub fn refusal_for(class: ToolClass) -> Option<&'static str> {
    match class {
        ToolClass::Read => None,
        ToolClass::Control => Some(
            "NOT_PERMITTED: The user has turned off \"Control phones\" for AI agents in MirrorPilot (AI Agents page). You can still look at phones.",
        ),
        ToolClass::InstallOrAutomation => Some(
            "NOT_PERMITTED: The user has turned off \"Install apps & run automations\" for AI agents in MirrorPilot (AI Agents page).",
        ),
    }
}

// ── Recent activity ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    /// Unix time in milliseconds.
    pub t_ms: u64,
    /// AI app name from the MCP handshake (e.g. "claude-ai").
    pub client: String,
    pub tool: String,
    /// Short, non-sensitive description of what was targeted.
    pub target: String,
    pub ok: bool,
    /// Refusal code or short error when `ok` is false.
    #[serde(default)]
    pub note: String,
    /// How the person answered "Ask me first": `allowed` or `allowed_for_a_while`.
    /// Empty when nobody was asked. Refusals are in `note` (DENIED_BY_HUMAN, …).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub approval: String,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn record_activity(entry: &ActivityEntry) {
    record_activity_in(&app_data_dir(), entry);
}

fn record_activity_in(dir: &Path, entry: &ActivityEntry) {
    let path = dir.join(ACTIVITY_FILE);
    let Ok(line) = serde_json::to_string(entry) else {
        return;
    };
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
    if fs::metadata(&path).map(|m| m.len() > ACTIVITY_MAX_BYTES).unwrap_or(false) {
        if let Ok(text) = fs::read_to_string(&path) {
            let lines: Vec<&str> = text.lines().collect();
            let keep = &lines[lines.len().saturating_sub(ACTIVITY_KEEP)..];
            let _ = atomic_write(&path, (keep.join("\n") + "\n").as_bytes());
        }
    }
}

/// The activity log file (for callers that only re-read it when it changed).
pub fn activity_file() -> PathBuf {
    app_data_dir().join(ACTIVITY_FILE)
}

/// Newest first. Lines that don't parse are skipped.
pub fn recent_activity(limit: usize) -> Vec<ActivityEntry> {
    recent_activity_in(&app_data_dir(), limit)
}

fn recent_activity_in(dir: &Path, limit: usize) -> Vec<ActivityEntry> {
    let Ok(text) = fs::read_to_string(dir.join(ACTIVITY_FILE)) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str(l).ok())
        .take(limit)
        .collect()
}

pub fn clear_activity() -> Result<(), String> {
    match fs::remove_file(app_data_dir().join(ACTIVITY_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

// ── Connected AI apps ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSession {
    pub pid: u32,
    pub client: String,
    pub started_ms: u64,
}

fn clients_dir() -> PathBuf {
    app_data_dir().join(CLIENTS_DIR)
}

/// Called by the MCP server after the handshake.
pub fn register_client(client: &str) {
    if client.trim().is_empty() || client == TEST_CLIENT_NAME {
        return;
    }
    let dir = clients_dir();
    let _ = fs::create_dir_all(&dir);
    let s = ClientSession {
        pid: std::process::id(),
        client: client.to_string(),
        started_ms: now_ms(),
    };
    if let Ok(json) = serde_json::to_string(&s) {
        let _ = atomic_write(&dir.join(format!("{}.json", s.pid)), json.as_bytes());
    }
}

/// Called by the MCP server when its client disconnects.
pub fn unregister_client() {
    let _ = fs::remove_file(clients_dir().join(format!("{}.json", std::process::id())));
}

/// Running MCP servers and the AI app each one serves. Entries whose process is gone
/// (killed without a clean exit) are removed.
pub fn connected_clients() -> Vec<ClientSession> {
    let Ok(rd) = fs::read_dir(clients_dir()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let session = fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<ClientSession>(&t).ok());
        match session {
            Some(s) if crate::is_mirror_cli_pid_alive(s.pid) => out.push(s),
            _ => {
                let _ = fs::remove_file(&path);
            }
        }
    }
    out.sort_by_key(|s| s.started_ms);
    out
}

/// Friendly name for an MCP `clientInfo.name`.
pub fn client_display_name(raw: &str) -> String {
    let l = raw.to_ascii_lowercase();
    let known = [
        ("claude-code", "Claude Code"),
        ("claude", "Claude Desktop"),
        ("cursor", "Cursor"),
        ("codex", "Codex"),
        ("chatgpt", "ChatGPT"),
        ("openai", "ChatGPT"),
        ("antigravity", "Antigravity"),
        ("windsurf", "Windsurf"),
        ("vscode", "VS Code"),
        ("visual studio code", "VS Code"),
        ("gemini", "Gemini"),
    ];
    for (k, v) in known {
        if l.contains(k) {
            return v.to_string();
        }
    }
    if raw.trim().is_empty() {
        "An AI app".to_string()
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "mirrorpilot-agents-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn tool_classes_cover_every_mcp_tool() {
        assert_eq!(tool_class("capture_screenshot"), ToolClass::Read);
        assert_eq!(tool_class("list_automations"), ToolClass::Read);
        assert_eq!(tool_class("list_pictures"), ToolClass::Read);
        assert_eq!(tool_class("list_runs"), ToolClass::Read);
        assert_eq!(tool_class("tap_text"), ToolClass::Control);
        assert_eq!(tool_class("start_mirror"), ToolClass::Control);
        assert_eq!(tool_class("install_apk"), ToolClass::InstallOrAutomation);
        assert_eq!(tool_class("run_automation"), ToolClass::InstallOrAutomation);
        // Unknown tools are never treated as read-only.
        assert_eq!(tool_class("something_new"), ToolClass::Control);
    }

    #[test]
    fn run_automation_needs_control_and_automations() {
        let control = refusal_for(ToolClass::Control);
        let automations = refusal_for(ToolClass::InstallOrAutomation);
        let mut p = AgentPermissions::default();
        assert_eq!(p.refusal_for_tool("run_automation"), None);
        p.control = false;
        assert_eq!(p.refusal_for_tool("run_automation"), control);
        assert_eq!(p.refusal_for_tool("install_apk"), None);
        assert_eq!(p.refusal_for_tool("tap_text"), control);
        assert_eq!(p.refusal_for_tool("get_ui_tree"), None);
        p.install_and_automations = false;
        assert_eq!(p.refusal_for_tool("run_automation"), control);
        p.control = true;
        assert_eq!(p.refusal_for_tool("run_automation"), automations);
        assert_eq!(p.refusal_for_tool("install_apk"), automations);
        assert_eq!(p.refusal_for_tool("tap_text"), None);
    }

    #[test]
    fn permissions_default_allow_and_fail_closed() {
        let d = dir("perms");
        assert_eq!(load_permissions_in(&d), (AgentPermissions::default(), false));
        fs::write(d.join(PERMISSIONS_FILE), "{ not json").unwrap();
        let (p, bad) = load_permissions_in(&d);
        assert!(bad);
        assert!(p.allows(ToolClass::Read));
        assert!(!p.allows(ToolClass::Control));
        assert!(!p.allows(ToolClass::InstallOrAutomation));
        let saved = AgentPermissions {
            control: true,
            install_and_automations: false,
            only_serials: vec!["A".into()],
            ask: AskFirst {
                control: true,
                ..AskFirst::default()
            },
        };
        save_permissions_in(&d, &saved).unwrap();
        assert_eq!(load_permissions_in(&d), (saved.clone(), false));
        assert!(saved.allows_serial("A"));
        assert!(!saved.allows_serial("B"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ask_first_is_off_by_default_and_never_for_read_only_tools() {
        let old = r#"{"control":true,"install_and_automations":true,"only_serials":[]}"#;
        let p: AgentPermissions = serde_json::from_str(old).unwrap();
        assert_eq!(p.ask, AskFirst::default());
        assert!(!p.ask.enabled());
        assert_eq!(p.ask.timeout().as_secs(), ASK_TIMEOUT_DEFAULT_SECS as u64);

        let every = AskFirst {
            every: true,
            ..AskFirst::default()
        };
        for read in [
            "list_devices",
            "get_ui_tree",
            "capture_screenshot",
            "list_automations",
        ] {
            assert_eq!(every.asks_for_tool(read), None, "{read}");
        }
        assert_eq!(every.asks_for_tool("start_mirror"), Some(AskGroup::Other));
        assert_eq!(every.asks_for_tool("something_new"), Some(AskGroup::Other));

        let some = AskFirst {
            open_and_launch: true,
            ..AskFirst::default()
        };
        assert!(some.enabled());
        assert_eq!(some.asks_for_tool("open_url"), Some(AskGroup::OpenOrLaunch));
        assert_eq!(
            some.asks_for_tool("launch_app"),
            Some(AskGroup::OpenOrLaunch)
        );
        assert_eq!(some.asks_for_tool("tap_text"), None);
        assert_eq!(some.asks_for_tool("start_mirror"), None);
        let some = AskFirst {
            control: true,
            install_and_automations: true,
            ..AskFirst::default()
        };
        for t in [
            "tap_text",
            "tap_position",
            "scroll",
            "type_text",
            "press_key",
            "unlock_devices",
        ] {
            assert_eq!(some.asks_for_tool(t), Some(AskGroup::Control), "{t}");
        }
        assert_eq!(
            some.asks_for_tool("install_apk"),
            Some(AskGroup::InstallOrAutomation)
        );
        assert_eq!(
            some.asks_for_tool("run_automation"),
            Some(AskGroup::InstallOrAutomation)
        );
        // An automation taps, types, unlocks and opens links, so it asks with Control or
        // Open links & apps alone too, but not with neither.
        for ask in [
            AskFirst { control: true, ..AskFirst::default() },
            AskFirst { open_and_launch: true, ..AskFirst::default() },
        ] {
            assert_eq!(ask.asks_for_tool("run_automation"), Some(AskGroup::InstallOrAutomation), "{ask:?}");
            assert_eq!(ask.asks_for_tool("install_apk"), None, "{ask:?}");
        }
        assert_eq!(AskFirst::default().asks_for_tool("run_automation"), None);

        let odd = AskFirst {
            timeout_secs: 1,
            ..AskFirst::default()
        };
        assert_eq!(odd.timeout().as_secs(), ASK_TIMEOUT_MIN_SECS as u64);
    }

    #[test]
    fn activity_log_is_newest_first_and_capped() {
        let d = dir("activity");
        for i in 0..600 {
            record_activity_in(
                &d,
                &ActivityEntry {
                    t_ms: i,
                    client: "claude-ai".into(),
                    tool: "tap_text".into(),
                    target: "Settings".into(),
                    ok: i % 2 == 0,
                    note: String::new(),
                    approval: String::new(),
                },
            );
        }
        let recent = recent_activity_in(&d, 5);
        assert_eq!(recent.len(), 5);
        assert_eq!(recent[0].t_ms, 599);
        assert!(fs::metadata(d.join(ACTIVITY_FILE)).unwrap().len() <= ACTIVITY_MAX_BYTES + 512);
        let _ = fs::remove_dir_all(&d);
    }
}

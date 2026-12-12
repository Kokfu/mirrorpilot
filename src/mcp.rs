//! Built-in pure-Rust Model Context Protocol (MCP) stdio server (`adb-mirror mcp`).
//!
//! Speaks JSON-RPC 2.0 over newline-delimited stdin/stdout so AI clients (Claude Desktop,
//! Cursor, Antigravity, Codex, Windsurf) can inspect and control connected physical Android
//! devices natively without fragile shell parsing.
//!
//! Includes Human-in-the-Loop safety: read/observe tools always work, while mutating tools
//! check `is_agent_paused()` and return a structured `PAUSED_BY_HUMAN` response when the user
//! has toggled Human Takeover in the ADB Mirror GUI.

use crate::agents::approvals::{self, Outcome};
use crate::agents::{self, ActivityEntry, AgentPermissions, ToolClass};
use crate::automation::{detect_foreground_app, load_automations, run_automation};
use crate::display::DisplayTarget;
use crate::history;
use crate::{
    broadcast_click_text, broadcast_install_apk, broadcast_keyevent, broadcast_launch_app,
    broadcast_open_url, broadcast_scroll, broadcast_tap_normalized, broadcast_text,
    broadcast_unlock, capture_screenshot, get_status, inspect_ui_tree, is_agent_paused,
    list_devices, load_config, read_logcat, run_doctor, screenshots_dir, start_all, stop_all,
    stop_mirror,
};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::cell::RefCell;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

thread_local! {
    /// Phones the current tool call may touch ("Only these phones"); `None` = any.
    static SCOPE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// AI app name from the MCP handshake (`clientInfo.name`).
static CLIENT_NAME: Mutex<String> = Mutex::new(String::new());

fn in_scope(serial: &str) -> bool {
    SCOPE.with(|s| s.borrow().as_ref().is_none_or(|list| list.iter().any(|x| x == serial)))
}

fn check_scope(serials: &[String]) -> Result<(), String> {
    match serials.iter().find(|s| !in_scope(s)) {
        Some(s) => Err(format!(
            "PHONE_NOT_ALLOWED: The user only lets AI agents use certain phones in MirrorPilot, and '{s}' isn't one of them."
        )),
        None => Ok(()),
    }
}

fn online_in_scope() -> Result<Vec<String>, String> {
    Ok(crate::online_serials()?
        .into_iter()
        .filter(|s| in_scope(s))
        .collect())
}

/// Tools that act on a phone's screen take an optional `display` (see `display`).
const DISPLAY_TOOLS: [&str; 10] = [
    "get_ui_tree",
    "capture_screenshot",
    "tap_text",
    "tap_position",
    "scroll",
    "type_text",
    "press_key",
    "open_url",
    "launch_app",
    "run_automation",
];

fn tool_definitions() -> Value {
    let mut tools = all_tool_definitions();
    if let Some(list) = tools.as_array_mut() {
        for tool in list
            .iter_mut()
            .filter(|t| DISPLAY_TOOLS.iter().any(|n| t["name"] == *n))
        {
            tool["inputSchema"]["properties"]["display"] = json!({
                "type": "string",
                "enum": ["auto", "main", "second"],
                "description": "Which screen to act on when the phone's mirror shows a second screen (Show: Second screen): auto (default) follows the mirror, main is the phone's own screen, second is the second screen (an error if none is open). Without a second screen open, auto and main are the same."
            });
        }
    }
    tools
}

fn all_tool_definitions() -> Value {
    json!([
        {
            "name": "list_devices",
            "description": "List all connected Android ADB devices with custom aliases, screen sizes, battery levels, transport (USB/Wi-Fi), live mirroring PIDs, and second_screen (display id and size) when a mirror shows a second screen.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_status",
            "description": "Get full MirrorPilot status: adb/scrcpy paths, screenshots folder, connected devices, active mirror sessions, and whether agent control is paused by human.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "doctor",
            "description": "Run diagnostics checking adb, scrcpy, connected/unauthorized devices, and setup recommendations.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_ui_tree",
            "description": "Inspect the live Android UI accessibility hierarchy on a device, returning clickable/labeled elements with text, resource_id, bounds, and center [x, y].",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Device serial (optional if only 1 online device)" }
                }
            }
        },
        {
            "name": "capture_screenshot",
            "description": "Capture a PNG screenshot from a connected Android device and return the saved file path (and optionally an inline MCP image content block for vision models).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Device serial (optional if only 1 online device)" },
                    "out_path": { "type": "string", "description": "Optional PNG file name (or path) inside the MirrorPilot screenshots folder; other folders are refused" },
                    "inline_image": { "type": "boolean", "description": "If true, also return the PNG as a native base64 MCP image block" }
                }
            }
        },
        {
            "name": "current_app",
            "description": "Detect the currently open foreground Android app/game package name on one or all online devices.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Optional specific device serial" }
                }
            }
        },
        {
            "name": "read_logcat",
            "description": "Read recent Android logcat lines from a device for debugging app crashes or behavior.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Device serial" },
                    "lines": { "type": "integer", "description": "Number of recent lines (default 80)" }
                }
            }
        },
        {
            "name": "list_automations",
            "description": "List all saved no-code automations available to run.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_pictures",
            "description": "List the saved pictures that \"Tap picture\" and other picture steps look for: name, size in pixels and bytes, whether it has colour, and which automations use it (unused pictures have an empty used_by). Read-only: renaming and deleting pictures is left to the person, in the app or the CLI.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_runs",
            "description": "Recent automation runs, newest first: who started each (you, the app's schedule, the command line or an AI agent), when, how long it took, and per phone whether it passed, the first failed step and its message, and the paths of screenshots the run saved. Read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "automation": { "type": "string", "description": "Only runs of this automation (its ID, or a name or part of one, any case)" },
                    "serial": { "type": "string", "description": "Only runs on this phone" },
                    "failed_only": { "type": "boolean", "description": "Only runs that failed or were stopped" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_RUNS, "description": "How many runs (default 20, at most 200)" }
                }
            }
        },
        {
            "name": "start_mirror",
            "description": "Start scrcpy screen mirroring for a specific device serial or all online devices concurrently (non-blocking). Shows the phone screen unless `show` asks for a second screen or a camera; H.265 and lock-on-close follow the user's Settings unless given. Nothing given here is saved. Waits up to a few seconds to see the mirror running: a failed start (one serial) is an error whose text is JSON with `error_code` (h265_unsupported, camera_unsupported, camera_unavailable, new_display_unsupported, new_display_refused, option_unsupported, scrcpy_mismatch, unauthorized, phone_offline, phone_not_found, port_in_use, input_blocked, disconnected, encoder_unavailable, scrcpy_error), `message` and `fix`; with several phones each result carries them.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Specific serial, or omit to mirror all online devices" },
                    "force": { "type": "boolean", "description": "Restart mirroring if already running" },
                    "show": { "type": "string", "enum": ["screen", "second_screen", "camera"], "description": "What the window shows: the phone screen (default), a second empty screen just for the PC (scrcpy 3.0+), or a phone camera (scrcpy 2.2+, Android 12+, view only)" },
                    "h265": { "type": "boolean", "description": "Ask for H.265 video (sharper; not every phone encodes it). Omit to follow Settings" },
                    "lock_on_close": { "type": "boolean", "description": "Lock the phone when its mirror window closes. Omit to follow Settings" },
                    "camera_facing": { "type": "string", "enum": ["front", "back"], "description": "Which camera to show (only with show = camera; scrcpy 2.2+)" },
                    "display_size": { "type": "string", "pattern": "^[0-9]+x[0-9]+$", "description": "Second-screen size as WIDTHxHEIGHT, e.g. 1920x1080, each 200 to 4096 (only with show = second_screen). Omit for the phone's own size" }
                }
            }
        },
        {
            "name": "stop_mirror",
            "description": "Stop active scrcpy mirroring for a specific device serial or all active sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Specific serial, or omit to stop all" }
                }
            }
        },
        {
            "name": "unlock_devices",
            "description": "Wake, swipe up, and unlock sleeping/locked Android device(s) using each device's saved Note/PIN (skips safely if already unlocked).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "tap_text",
            "description": "Size-independent tap: locate a visible button/label in the UI tree on target device(s) and tap its center. When the UI tree has no text (games, Flutter, Canvas), it reads the text from a screenshot with Windows' offline text recognition; such taps say \"(read from a screenshot)\".",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Visible text or content-desc to tap" },
                    "exact": { "type": "boolean" },
                    "read_screenshot": {
                        "type": "string",
                        "enum": ["auto", "always", "never"],
                        "description": "When to also read the text from a screenshot if the UI tree doesn't have it: auto (default) only when the tree has almost no text; always; never."
                    },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "tap_position",
            "description": "Tap normalized screen coordinates (nx: 0.0..1.0, ny: 0.0..1.0) on target device(s).",
            "inputSchema": {
                "type": "object",
                "required": ["nx", "ny"],
                "properties": {
                    "nx": { "type": "number" },
                    "ny": { "type": "number" },
                    "landscape": { "type": "boolean" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "scroll",
            "description": "Perform a clean, smooth directional scroll or page-flip ('up', 'down', 'left', 'right') on target device(s).",
            "inputSchema": {
                "type": "object",
                "required": ["direction"],
                "properties": {
                    "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
                    "landscape": { "type": "boolean", "description": "Set true when device is in landscape orientation" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "type_text",
            "description": "Type text into the focused input field on target device(s).",
            "inputSchema": {
                "type": "object",
                "required": ["text"],
                "properties": {
                    "text": { "type": "string" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "press_key",
            "description": "Send an Android key event (e.g. HOME, BACK, ENTER, APP_SWITCH, WAKEUP) to target device(s).",
            "inputSchema": {
                "type": "object",
                "required": ["keycode"],
                "properties": {
                    "keycode": { "type": "string" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "open_url",
            "description": "Open a URL in Chrome or default browser on target device(s). Links with a user name before the address (user@host) are refused with URL_NOT_ALLOWED.",
            "inputSchema": {
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string" },
                    "browser": { "type": "string", "description": "Optional e.g. 'chrome'" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "launch_app",
            "description": "Launch an installed Android app or game by package name on target device(s).",
            "inputSchema": {
                "type": "object",
                "required": ["package"],
                "properties": {
                    "package": { "type": "string" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "install_apk",
            "description": "Batch-install a local .apk file onto one or all online Android devices concurrently. apk_path must be a full path on a local drive letter ending in .apk (e.g. C:\\Users\\me\\Downloads\\app.apk); network shares (\\\\server\\...), device paths (\\\\.\\...), relative paths and '..' are refused with APK_PATH_NOT_ALLOWED.",
            "inputSchema": {
                "type": "object",
                "required": ["apk_path"],
                "properties": {
                    "apk_path": { "type": "string", "description": "Absolute path on a local drive, e.g. C:\\Users\\me\\Downloads\\app.apk" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "run_automation",
            "description": "Run a saved no-code automation by its exact name or ID (case-insensitive; see list_automations) across selected/online devices. Needs both \"Control phones\" and \"Install apps & run automations\". The run stops early with PAUSED_BY_HUMAN, NOT_PERMITTED or PHONE_NOT_ALLOWED if the user pauses agents or changes those settings while it runs.",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "description": "Exact automation name or ID" },
                    "repeat": { "type": "integer", "minimum": 1, "maximum": MAX_AGENT_REPEAT, "description": "How many times to run it (1-100; larger values are capped at 100). Omit to use the automation's own setting." },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        }
    ])
}

fn is_mutating_tool(name: &str) -> bool {
    agents::tool_class(name) != ToolClass::Read
}

fn extract_serials(args: &Value) -> Result<Vec<String>, String> {
    if let Some(arr) = args.get("serials").and_then(|v| v.as_array()) {
        let list: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !list.is_empty() {
            check_scope(&list)?;
            return Ok(list);
        }
    }
    if let Some(single) = args.get("serial").and_then(|v| v.as_str()) {
        if !single.trim().is_empty() {
            let list = vec![single.to_string()];
            check_scope(&list)?;
            return Ok(list);
        }
    }
    let online = online_in_scope()?;
    if online.is_empty() {
        return Err("No online ADB devices found.".to_string());
    }
    Ok(online)
}

fn resolve_single_serial(args: &Value) -> Result<String, String> {
    if let Some(s) = args.get("serial").and_then(|v| v.as_str()) {
        if !s.trim().is_empty() {
            check_scope(&[s.to_string()])?;
            return Ok(s.to_string());
        }
    }
    let online = online_in_scope()?;
    match online.len() {
        1 => Ok(online[0].clone()),
        0 => Err("No online ADB devices found.".to_string()),
        _ => Err(format!(
            "Multiple online devices connected ({}); please specify 'serial'.",
            online.join(", ")
        )),
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Where an agent's `out_path` may save a screenshot: only inside `base` (the screenshots
/// folder), as a `.png`. Without this an agent, even a paused or look-only one, could
/// overwrite any file the user can write.
fn screenshot_out_path(base: &Path, raw: &str) -> Result<PathBuf, String> {
    let refuse = || {
        format!(
            "OUT_PATH_NOT_ALLOWED: Screenshots can only be saved as .png files inside {}. Give a file name such as 'login.png', or leave out_path out.",
            base.display()
        )
    };
    let p = Path::new(raw.trim());
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err(refuse());
    }
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else if p.components().any(|c| matches!(c, Component::Prefix(_) | Component::RootDir)) {
        // `C:name` or `\\name`: relative to some other drive or root.
        return Err(refuse());
    } else {
        base.join(p)
    };
    let lower = |q: &Path| PathBuf::from(q.to_string_lossy().to_lowercase());
    let inside = lower(&full).starts_with(lower(base))
        && full.components().count() > base.components().count();
    let png = full
        .extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("png"));
    if inside && png {
        Ok(full)
    } else {
        Err(refuse())
    }
}

fn has_explicit_serials(args: &Value) -> bool {
    let has_arr = args
        .get("serials")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().any(|v| v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)))
        .unwrap_or(false);
    let has_single = args
        .get("serial")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    has_arr || has_single
}

struct ToolOutcome {
    data: Value,
    image_png_base64: Option<String>,
}

impl ToolOutcome {
    fn json(data: Value) -> Self {
        Self {
            data,
            image_png_base64: None,
        }
    }
}

/// Starts the error text of a tool that sent something to phones and it worked on none.
const FAILED_ON_ALL_PHONES: &str = "FAILED_ON_ALL_PHONES";

/// A tool that acts on several phones answers with a `results` list, one entry per phone
/// with its own `ok`. When there is at least one entry and every `ok` is false, nothing
/// happened anywhere, so the call is an error (`isError`, and failed in the activity log),
/// still with every phone's message. Some phones failing is still a success: the list
/// says which.
fn fail_if_every_phone_failed(outcome: ToolOutcome) -> Result<ToolOutcome, String> {
    let all_failed = outcome
        .data
        .get("results")
        .and_then(Value::as_array)
        .is_some_and(|list| {
            !list.is_empty()
                && list
                    .iter()
                    .all(|r| r.get("ok").and_then(Value::as_bool) == Some(false))
        });
    if !all_failed {
        return Ok(outcome);
    }
    Err(format!(
        "{FAILED_ON_ALL_PHONES}: it didn't work on any phone. Each phone's reason:\n{}",
        serde_json::to_string_pretty(&outcome.data).unwrap_or_default()
    ))
}

const PAUSED_MSG: &str = "PAUSED_BY_HUMAN: Human operator has paused AI agent actions in ADB Mirror GUI. Wait until human resumes control.";

/// Most runs `list_runs` gives at once.
const MAX_LIST_RUNS: u64 = 200;

/// Most times an agent may ask `run_automation` to repeat.
const MAX_AGENT_REPEAT: u32 = 100;

/// Longest `client` and `tool` kept in the activity log.
const ACTIVITY_FIELD_MAX: usize = 64;

/// Why a running automation must stop now, or `None` to let it go on. Checked again
/// and again while `run_automation` runs, so pausing or narrowing access takes effect
/// mid-run.
fn should_stop(paused: bool, perms: &AgentPermissions, targets: &[String]) -> Option<&'static str> {
    if paused {
        return Some(PAUSED_MSG);
    }
    if let Some(refusal) = perms.refusal_for_tool("run_automation") {
        return Some(refusal);
    }
    if targets.iter().any(|s| !perms.allows_serial(s)) {
        return Some(
            "PHONE_NOT_ALLOWED: The user changed which phones AI agents may use in MirrorPilot, and this automation's phones are no longer all allowed.",
        );
    }
    None
}

/// The agent's `repeat` for `run_automation`, kept to 1..=100.
fn agent_repeat(args: &Value) -> Option<u32> {
    args.get("repeat")
        .and_then(|v| v.as_u64())
        .map(|n| n.clamp(1, MAX_AGENT_REPEAT as u64) as u32)
}

/// The site an agent's link opens, checked before anything happens. A user name in front
/// of the address (`https://accounts.google.com@evil.example/`) is refused: the part
/// before `@` can look like the site while the link goes elsewhere, and a long one pushes
/// the real site out of the "Ask me first" prompt. Links without `http://` or
/// `https://` are opened as `https://`, as `broadcast_open_url` does.
fn check_agent_url(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    let lower = url.to_ascii_lowercase();
    let rest = ["https://", "http://"]
        .iter()
        .find(|p| lower.starts_with(*p))
        .map_or(url, |p| &url[p.len()..]);
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let refuse = |why: &str| {
        Err(format!(
            "URL_NOT_ALLOWED: {why}. Give a plain web address such as https://example.com/page."
        ))
    };
    if authority.contains('@') {
        return refuse("the link has a user name before the address (an '@' before the first '/'), which can hide the site it really opens");
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().map(|h| format!("[{h}]")).unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    if host.trim().is_empty() {
        return refuse("the link has no site in it");
    }
    Ok(host.to_ascii_lowercase())
}

/// Checks an agent's `apk_path` without touching the file system: only an absolute
/// path on a local drive letter, with no `..`, ending in `.apk`. Network shares (which
/// make Windows sign in to another computer), device paths and relative paths are refused.
fn check_apk_path(raw: &str) -> Result<&Path, String> {
    use std::path::{Component, Prefix};
    let refuse = |why: &str| {
        Err(format!(
            "APK_PATH_NOT_ALLOWED: '{raw}' {why}. Give the full path of an .apk file on a local drive, like C:\\Users\\me\\Downloads\\app.apk."
        ))
    };
    let path = Path::new(raw);
    let mut parts = path.components();
    let local_drive = matches!(
        parts.next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    );
    if !local_drive || !matches!(parts.next(), Some(Component::RootDir)) {
        return refuse("isn't a full path on a local drive letter (network shares, device paths and relative paths aren't allowed)");
    }
    if raw.split(['\\', '/']).any(|part| part == "..")
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return refuse("contains '..'");
    }
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"))
    {
        return refuse("doesn't end in .apk");
    }
    Ok(path)
}

/// The automation whose id or name is exactly `name` (case-insensitive). With no exact
/// match, the error lists up to 5 names that contain it.
fn find_automation<'a>(
    list: &'a [crate::automation::Automation],
    name: &str,
) -> Result<&'a crate::automation::Automation, String> {
    let q = name.trim().to_lowercase();
    if q.is_empty() {
        return Err(
            "Missing 'name': give the exact name or ID of a saved automation (see list_automations)."
                .to_string(),
        );
    }
    if let Some(a) = list
        .iter()
        .find(|a| a.id.to_lowercase() == q || a.name.to_lowercase() == q)
    {
        return Ok(a);
    }
    let close: Vec<String> = list
        .iter()
        .filter(|a| a.name.to_lowercase().contains(&q))
        .take(5)
        .map(|a| format!("'{}'", a.name))
        .collect();
    Err(if close.is_empty() {
        format!("Automation '{name}' not found. Use the exact name or ID from list_automations.")
    } else {
        format!(
            "Automation '{name}' not found. Use the exact name or ID. Did you mean: {}?",
            close.join(", ")
        )
    })
}

/// A failed `start_mirror` as the tool's error text: JSON with `error_code` (stable, e.g.
/// `h265_unsupported`), the plain `message`, the `fix` the user can apply and the log path.
fn start_failure_text(res: &crate::StartResult) -> String {
    json!({
        "error_code": res.error_code.map_or("start_failed", |c| c.as_str()),
        "message": res.message,
        "fix": res.fix,
        "serial": res.serial,
        "log_path": res.log_path,
    })
    .to_string()
}

/// The optional `display` argument (auto when left out).
fn display_arg(args: &Value) -> Result<DisplayTarget, String> {
    match args.get("display") {
        None | Some(Value::Null) => Ok(DisplayTarget::Auto),
        Some(Value::String(s)) => DisplayTarget::parse(s),
        Some(_) => Err("'display' must be one of: auto, main, second.".to_string()),
    }
}

/// Pause and permission switches, in that order: the refusal for `name`, if any.
fn refusal_now(name: &str) -> Result<AgentPermissions, String> {
    if is_mutating_tool(name) && is_agent_paused() {
        return Err(PAUSED_MSG.to_string());
    }
    let (perms, _unreadable) = agents::load_permissions();
    if let Some(refusal) = perms.refusal_for_tool(name) {
        return Err(refusal.to_string());
    }
    Ok(perms)
}

/// Runs one tool call. The second value is how "Ask me first" was answered, for the
/// activity log (empty when nobody was asked).
fn call_tool(name: &str, args: &Value) -> (Result<ToolOutcome, String>, &'static str) {
    let perms = match refusal_now(name) {
        Ok(p) => p,
        Err(e) => return (Err(e), ""),
    };
    let display = match display_arg(args) {
        Ok(d) => d,
        Err(e) => return (Err(e), ""),
    };
    // Every phone this call touches acts on that screen until the call ends.
    let _display = crate::display::choose(None, display);
    let scope = (!perms.only_serials.is_empty()).then(|| perms.only_serials.clone());
    SCOPE.with(|s| *s.borrow_mut() = scope);
    let mut approval = "";
    let result = ask_first(name, args, &perms).and_then(|answer| {
        approval = answer;
        call_tool_scoped(name, args, &perms)
    });
    SCOPE.with(|s| *s.borrow_mut() = None);
    (result, approval)
}

const DENIED_MSG: &str = "DENIED_BY_HUMAN: The user said no to this action in MirrorPilot. Don't try it again unless the user asks you to.";

const UNAVAILABLE_MSG: &str = "APPROVAL_UNAVAILABLE: The user wants MirrorPilot to ask them before agents act, but the MirrorPilot window isn't open to ask. Ask the user to open MirrorPilot, then try again.";

fn timeout_msg(secs: u64) -> String {
    format!("APPROVAL_TIMEOUT: The user didn't answer MirrorPilot's question about this action within {secs} seconds, so it wasn't done. Ask the user whether to try again.")
}

/// "Ask me before acting": when the settings say `name` asks first, shows the request in
/// MirrorPilot and waits for the answer. `Ok` carries the activity-log word for the
/// answer ("" when nobody was asked). Refusals that need no question (a phone that isn't
/// allowed, a bad APK path, an unknown automation) come first, so the person is never
/// asked about something that would fail anyway.
fn ask_first(name: &str, args: &Value, perms: &AgentPermissions) -> Result<&'static str, String> {
    let Some(group) = perms.ask.asks_for_tool(name) else {
        return Ok("");
    };
    let mut phones: Vec<String> = Vec::new();
    if let Some(arr) = args.get("serials").and_then(|v| v.as_array()) {
        phones.extend(arr.iter().filter_map(|v| v.as_str()).map(str::to_string));
    }
    if let Some(s) = args.get("serial").and_then(|v| v.as_str()) {
        phones.push(s.to_string());
    }
    phones.retain(|s| !s.trim().is_empty());
    check_scope(&phones)?;
    let mut detail = call_detail(name, args).unwrap_or_default();
    match name {
        "tap_position" => {
            let pct = |k: &str| args.get(k).and_then(|v| v.as_f64()).map(|v| (v * 100.0).round());
            if let (Some(x), Some(y)) = (pct("nx"), pct("ny")) {
                detail = format!("{x}% across, {y}% down");
            }
        }
        "install_apk" => {
            let raw = args
                .get("apk_path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'apk_path'")?;
            let apk = check_apk_path(raw)?;
            detail = apk
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        "open_url" => {
            let url = args.get("url").and_then(|v| v.as_str()).ok_or("Missing 'url'")?;
            let host = check_agent_url(url)?;
            // The site first, so a long link can't push it out of the prompt.
            detail = format!("{host} \u{b7} {}", url.trim());
        }
        "run_automation" => {
            let raw = args
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'name'")?;
            let list = load_automations();
            let auto = find_automation(&list, raw)?;
            detail = format!("\u{201c}{}\u{201d}", auto.name.trim());
            if let Some(n) = agent_repeat(args).filter(|n| *n > 1) {
                detail.push_str(&format!(", {n} times"));
            }
        }
        _ => {}
    }
    let client = CLIENT_NAME.lock().map(|c| c.clone()).unwrap_or_default();
    let ask = approvals::Ask {
        client,
        tool: name.to_string(),
        detail,
        all_phones: phones.is_empty(),
        phones,
    };
    let timeout = perms.ask.timeout();
    let answer = match approvals::ask(group, ask, timeout) {
        Outcome::Allowed => "allowed",
        Outcome::AllowedForAWhile => "allowed_for_a_while",
        Outcome::Denied => return Err(DENIED_MSG.to_string()),
        Outcome::TimedOut => return Err(timeout_msg(timeout.as_secs())),
        Outcome::Unavailable => return Err(UNAVAILABLE_MSG.to_string()),
    };
    // The person may have paused agents or changed the switches while deciding.
    let now = refusal_now(name)?;
    if now.only_serials != perms.only_serials {
        return Err("PHONE_NOT_ALLOWED: The user changed which phones AI agents may use in MirrorPilot while deciding. Try again.".to_string());
    }
    Ok(answer)
}

fn call_tool_scoped(
    name: &str,
    args: &Value,
    perms: &AgentPermissions,
) -> Result<ToolOutcome, String> {
    let scoped = !perms.only_serials.is_empty();
    match name {
        "list_devices" => {
            let mut devices = list_devices()?;
            devices.retain(|d| in_scope(&d.serial));
            Ok(ToolOutcome::json(json!({ "devices": devices })))
        }
        "get_status" => {
            let mut status = get_status()?;
            status.devices.retain(|d| in_scope(&d.serial));
            status.sessions.retain(|s| in_scope(&s.serial));
            Ok(ToolOutcome::json(json!({
                "agent_paused": is_agent_paused(),
                "status": status
            })))
        }
        "doctor" => Ok(ToolOutcome::json(json!(run_doctor()))),
        "get_ui_tree" => {
            let serial = resolve_single_serial(args)?;
            let elements = inspect_ui_tree(&serial)?;
            Ok(ToolOutcome::json(
                json!({ "serial": serial, "count": elements.len(), "elements": elements }),
            ))
        }
        "capture_screenshot" => {
            let serial = resolve_single_serial(args)?;
            let out = args
                .get("out_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|raw| screenshot_out_path(&screenshots_dir(), raw))
                .transpose()?;
            let inline_image = args
                .get("inline_image")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let path = capture_screenshot(&serial, out.as_deref())?;
            let image_png_base64 = if inline_image {
                std::fs::read(&path).ok().map(|bytes| base64_encode(&bytes))
            } else {
                None
            };
            Ok(ToolOutcome {
                data: json!({
                    "serial": serial,
                    "path": path.display().to_string(),
                    "inline_image_included": image_png_base64.is_some()
                }),
                image_png_base64,
            })
        }
        "current_app" => {
            let serials = extract_serials(args)?;
            let mut rows = Vec::new();
            for s in serials {
                let pkg = detect_foreground_app(&s).ok().flatten();
                rows.push(json!({ "serial": s, "package": pkg }));
            }
            Ok(ToolOutcome::json(json!({ "devices": rows })))
        }
        "read_logcat" => {
            let serial = resolve_single_serial(args)?;
            let lines = args
                .get("lines")
                .and_then(|v| v.as_u64())
                .unwrap_or(80) as usize;
            let text = read_logcat(&serial, lines)?;
            Ok(ToolOutcome::json(
                json!({ "serial": serial, "logcat": text }),
            ))
        }
        "list_automations" => {
            // Custom Unlock PINs never go to agents; running the automation still uses them.
            let list = crate::automation::without_pins(&load_automations(), crate::automation::HIDDEN_PIN);
            let mut body = json!({ "automations": list });
            // Tell the agent (and so the user) when the automations file couldn't be read.
            let warnings: Vec<String> = crate::take_data_warnings()
                .into_iter()
                .map(|w| w.message)
                .collect();
            if !warnings.is_empty() {
                body["warnings"] = json!(warnings);
            }
            Ok(ToolOutcome::json(body))
        }
        "list_pictures" => {
            let automations = load_automations();
            let pictures = crate::pictures::list_pictures(&automations);
            let missing: Vec<Value> = crate::pictures::missing_pictures(&automations, &pictures)
                .into_iter()
                .map(|(name, used_by)| json!({ "name": name, "used_by": used_by }))
                .collect();
            Ok(ToolOutcome::json(json!({ "pictures": pictures, "missing": missing })))
        }
        "list_runs" => Ok(ToolOutcome::json(list_runs_body(args))),
        "start_mirror" => {
            let mut opts = load_config();
            crate::MirrorOverrides::from_mcp_args(args)?.apply(&mut opts);
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Some(serial) = args.get("serial").and_then(|v| v.as_str()) {
                check_scope(&[serial.to_string()])?;
                // Waits a moment to see the mirror running; a failure is an error with its code.
                let res = crate::start_mirror_checked(serial, None, &opts, force);
                if !res.started && !res.already_running {
                    return Err(start_failure_text(&res));
                }
                Ok(ToolOutcome::json(json!(res)))
            } else if scoped {
                let mut res = Vec::new();
                for serial in online_in_scope()? {
                    res.push(crate::start_mirror_checked(&serial, None, &opts, force));
                }
                Ok(ToolOutcome::json(json!({ "results": res })))
            } else {
                let res = start_all(&opts, force)?;
                Ok(ToolOutcome::json(json!({ "results": res })))
            }
        }
        "stop_mirror" => {
            if let Some(serial) = args.get("serial").and_then(|v| v.as_str()) {
                check_scope(&[serial.to_string()])?;
                Ok(ToolOutcome::json(json!(stop_mirror(serial)?)))
            } else if scoped {
                let mut res = Vec::new();
                for d in list_devices()?.into_iter().filter(|d| d.mirroring && in_scope(&d.serial)) {
                    res.push(stop_mirror(&d.serial)?);
                }
                Ok(ToolOutcome::json(json!({ "results": res })))
            } else {
                Ok(ToolOutcome::json(json!({ "results": stop_all()? })))
            }
        }
        "unlock_devices" => {
            let serials = extract_serials(args)?;
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_unlock(&serials, None)? }),
            ))
        }
        "tap_text" => {
            let serials = extract_serials(args)?;
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'query'")?;
            let exact = args.get("exact").and_then(|v| v.as_bool()).unwrap_or(false);
            let ocr = match args.get("read_screenshot").and_then(|v| v.as_str()) {
                None => crate::ocr::OcrMode::Auto,
                Some(s) => crate::ocr::OcrMode::parse(s)
                    .ok_or("'read_screenshot' must be \"auto\", \"always\" or \"never\"")?,
            };
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_click_text(&serials, query, exact, ocr)? }),
            ))
        }
        "tap_position" => {
            let serials = extract_serials(args)?;
            let nx = args.get("nx").and_then(|v| v.as_f64()).ok_or("Missing 'nx'")? as f32;
            let ny = args.get("ny").and_then(|v| v.as_f64()).ok_or("Missing 'ny'")? as f32;
            let landscape = args
                .get("landscape")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_tap_normalized(&serials, nx, ny, landscape)? }),
            ))
        }
        "scroll" => {
            let serials = extract_serials(args)?;
            let dir = args
                .get("direction")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'direction'")?;
            let landscape = args
                .get("landscape")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_scroll(&serials, dir, landscape)? }),
            ))
        }
        "type_text" => {
            let serials = extract_serials(args)?;
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'text'")?;
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_text(&serials, text)? }),
            ))
        }
        "press_key" => {
            let serials = extract_serials(args)?;
            let keycode = args
                .get("keycode")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'keycode'")?;
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_keyevent(&serials, keycode)? }),
            ))
        }
        "open_url" => {
            let serials = extract_serials(args)?;
            let url = args
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'url'")?;
            check_agent_url(url)?;
            let browser = args.get("browser").and_then(|v| v.as_str());
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_open_url(&serials, url, browser)? }),
            ))
        }
        "launch_app" => {
            let serials = extract_serials(args)?;
            let package = args
                .get("package")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'package'")?;
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_launch_app(&serials, package)? }),
            ))
        }
        "install_apk" => {
            let apk = args
                .get("apk_path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'apk_path'")?;
            let apk = check_apk_path(apk)?;
            let serials = extract_serials(args)?;
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_install_apk(&serials, apk)? }),
            ))
        }
        "run_automation" => {
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'name'")?;
            let repeat = agent_repeat(args);
            let list = load_automations();
            let mut auto = find_automation(&list, name)?.clone();
            // An agent's `display` wins over the automation's own choice.
            let display = display_arg(args)?;
            if !display.is_auto() {
                auto.display = display;
            }
            let auto = &auto;
            let mut serials = extract_serials(args)?;
            if !has_explicit_serials(args) && !auto.excluded_serials.is_empty() {
                serials.retain(|s| !auto.excluded_serials.contains(s));
                if serials.is_empty() {
                    return Err("No target devices selected for this automation (all online devices are excluded in its 'Run On' selector).".to_string());
                }
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let stopped_by: Mutex<Option<&'static str>> = Mutex::new(None);
            let client = CLIENT_NAME.lock().map(|c| c.clone()).unwrap_or_default();
            let mut recorder = history::Recorder::start(
                auto,
                &serials,
                repeat,
                history::StartedBy::Agent,
                &client,
            );
            // A watcher re-checks pause and permissions while the run goes on, and stops
            // it when they no longer allow it. Dropping `done_tx` ends the watcher.
            let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
            let report = std::thread::scope(|scope| {
                let (serials, cancel, stopped_by) = (&serials, &cancel, &stopped_by);
                scope.spawn(move || {
                    let tick = std::time::Duration::from_millis(250);
                    while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                        done_rx.recv_timeout(tick)
                    {
                        let (perms, _unreadable) = agents::load_permissions();
                        if let Some(reason) = should_stop(is_agent_paused(), &perms, serials) {
                            if let Ok(mut s) = stopped_by.lock() {
                                *s = Some(reason);
                            }
                            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                    }
                });
                let report = run_automation(auto, serials, repeat, cancel, |_, _, _, done| {
                    if done.is_some() {
                        recorder.step_done();
                    }
                });
                drop(done_tx);
                report
            });
            let stop_reason = stopped_by.lock().ok().and_then(|s| *s);
            recorder.finish(&report, stop_reason);
            if let Some(reason) = stop_reason {
                return Err(format!(
                    "{reason} The automation '{}' was stopped after {} step(s).",
                    auto.name, report.steps_executed
                ));
            }
            // `completed` only means "not cancelled"; failed steps make this an error result,
            // with the whole report still in the body.
            let failed_steps = report.logs.iter().filter(|l| !l.ok).count();
            let failed = failed_steps > 0 || !report.completed;
            let mut body = json!(report);
            body["failed_steps"] = json!(failed_steps);
            if failed {
                return Err(serde_json::to_string_pretty(&body).unwrap_or_default());
            }
            Ok(ToolOutcome::json(body))
        }
        other => Err(format!("Unknown MCP tool '{other}'")),
    }
}

/// `list_runs`: recorded runs, newest first, with only the phones the agent may see
/// (a run on none of them is left out).
fn list_runs_body(args: &Value) -> Value {
    let text = |k: &str| {
        args.get(k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let filter = history::Filter {
        automation: text("automation"),
        phone: text("serial"),
        failed_only: args.get("failed_only").and_then(|v| v.as_bool()).unwrap_or(false),
    };
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, MAX_LIST_RUNS) as usize;
    // A phone the agent may not use is never looked up, so the filter can't tell it
    // whether that phone took part in a run.
    if filter.phone.as_deref().is_some_and(|p| !in_scope(p)) {
        return json!({ "runs": [] });
    }
    let (runs, skipped) = history::load();
    let runs: Vec<history::RunRecord> = runs
        .into_iter()
        .filter_map(|r| history::scoped_for(r, in_scope))
        .filter(|r| filter.matches(r))
        .take(limit)
        .collect();
    let mut body = json!({ "runs": runs });
    if skipped > 0 {
        body["damaged_lines_skipped"] = json!(skipped);
    }
    body
}

pub fn handle_jsonrpc_request(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

    // Notifications (no id) do not receive responses
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => {
            let client = req
                .pointer("/params/clientInfo/name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            agents::register_client(&client);
            if let Ok(mut c) = CLIENT_NAME.lock() {
                *c = client;
            }
            json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": crate::brand::mcp_server_name(),
                "version": env!("CARGO_PKG_VERSION")
            }
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_definitions() }),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(json!({}));
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (outcome, approval) = call_tool(tool_name, &args);
            let outcome = outcome.and_then(fail_if_every_phone_failed);
            log_activity(tool_name, &args, &outcome, approval);
            match outcome {
                Ok(outcome) => {
                    let mut content = vec![json!({
                        "type": "text",
                        "text": serde_json::to_string_pretty(&outcome.data).unwrap_or_default()
                    })];
                    if let Some(b64) = outcome.image_png_base64 {
                        content.push(json!({
                            "type": "image",
                            "data": b64,
                            "mimeType": "image/png"
                        }));
                    }
                    json!({
                        "content": content,
                        "isError": false
                    })
                }
                Err(err) => json!({
                    "content": [{
                        "type": "text",
                        "text": err
                    }],
                    "isError": true
                }),
            }
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id.unwrap_or(Value::Null),
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            }));
        }
    };

    Some(json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "result": result
    }))
}

/// What a call targets, safe to log and to show: typed text only as its length.
fn call_detail(tool: &str, args: &Value) -> Option<String> {
    match tool {
        "tap_text" => args.get("query").and_then(|v| v.as_str()).map(|q| format!("\u{201c}{q}\u{201d}")),
        "type_text" => args
            .get("text")
            .and_then(|v| v.as_str())
            .map(|t| format!("{} characters", t.chars().count())),
        "press_key" => args.get("keycode").and_then(|v| v.as_str()).map(str::to_string),
        "launch_app" => args.get("package").and_then(|v| v.as_str()).map(str::to_string),
        "open_url" => args.get("url").and_then(|v| v.as_str()).map(str::to_string),
        "scroll" => args.get("direction").and_then(|v| v.as_str()).map(str::to_string),
        "run_automation" => args.get("name").and_then(|v| v.as_str()).map(str::to_string),
        _ => None,
    }
}

/// Short, non-sensitive summary of a call's target for the activity log. Typed text is
/// never logged, only its length.
fn activity_target(tool: &str, args: &Value) -> String {
    let phones = if let Some(s) = args.get("serial").and_then(|v| v.as_str()) {
        s.to_string()
    } else if let Some(a) = args.get("serials").and_then(|v| v.as_array()) {
        format!("{} phones", a.len())
    } else {
        String::new()
    };
    let detail = call_detail(tool, args);
    let mut parts: Vec<String> = detail.into_iter().collect();
    if !phones.is_empty() {
        parts.push(phones);
    }
    let mut out = parts.join(" \u{b7} ");
    if out.chars().count() > 80 {
        out = out.chars().take(79).collect::<String>() + "\u{2026}";
    }
    out
}

fn log_activity(tool: &str, args: &Value, outcome: &Result<ToolOutcome, String>, approval: &str) {
    let client = CLIENT_NAME.lock().map(|c| c.clone()).unwrap_or_default();
    let mut entry = activity_entry(&client, tool, args, outcome);
    entry.approval = approval.to_string();
    agents::record_activity(&entry);
}

fn cap_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The activity-log line for one `tools/call`. Every client is logged, the
/// connection-test name included, since any client can claim that name.
fn activity_entry(
    client: &str,
    tool: &str,
    args: &Value,
    outcome: &Result<ToolOutcome, String>,
) -> ActivityEntry {
    let note = match outcome {
        Ok(_) => String::new(),
        Err(e) => match e.split_once(':') {
            Some((code, _)) if code.chars().all(|c| c.is_ascii_uppercase() || c == '_') => {
                code.to_string()
            }
            _ => "failed".to_string(),
        },
    };
    ActivityEntry {
        t_ms: agents::now_ms(),
        client: cap_chars(client, ACTIVITY_FIELD_MAX),
        tool: cap_chars(tool, ACTIVITY_FIELD_MAX),
        target: activity_target(tool, args),
        ok: outcome.is_ok(),
        note,
        approval: String::new(),
    }
}

pub fn run_stdio_server() -> Result<(), String> {
    let result = run_stdio_loop();
    agents::unregister_client();
    result
}

fn run_stdio_loop() -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line_res in stdin.lock().lines() {
        let line = line_res.map_err(|e| e.to_string())?;
        // Some hosts (e.g. .NET pipes) prefix the first line with a UTF-8 BOM.
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                let _ = writeln!(stdout, "{err_resp}");
                let _ = stdout.flush();
                continue;
            }
        };
        if let Some(resp) = handle_jsonrpc_request(&req) {
            let _ = writeln!(stdout, "{resp}");
            let _ = stdout.flush();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phone_failing_is_an_error_with_each_reason() {
        let none_worked = ToolOutcome::json(json!({ "results": [
            { "serial": "A", "ok": false, "message": "Couldn't open com.x." },
            { "serial": "B", "ok": false, "message": "Couldn't open com.x." },
        ]}));
        let err = fail_if_every_phone_failed(none_worked).err().expect("an error");
        assert!(err.starts_with("FAILED_ON_ALL_PHONES: "));
        assert!(err.contains("\"serial\": \"B\""));
        assert!(err.contains("Couldn't open com.x."));
        // The activity log names the code, so Recent activity can say why.
        let entry = activity_entry("c", "launch_app", &json!({}), &Err(err));
        assert!(!entry.ok);
        assert_eq!(entry.note, "FAILED_ON_ALL_PHONES");
    }

    #[test]
    fn some_or_no_results_are_not_an_error() {
        let some = json!({ "results": [
            { "serial": "A", "ok": true, "message": "Opened" },
            { "serial": "B", "ok": false, "message": "Couldn't open" },
        ]});
        assert!(fail_if_every_phone_failed(ToolOutcome::json(some)).is_ok());
        // No phones: nothing failed.
        assert!(fail_if_every_phone_failed(ToolOutcome::json(json!({ "results": [] }))).is_ok());
        // Mirror results have no `ok`: they say what happened in other fields.
        let mirrors = json!({ "results": [ { "serial": "A", "started": false, "already_running": true } ]});
        assert!(fail_if_every_phone_failed(ToolOutcome::json(mirrors)).is_ok());
        assert!(fail_if_every_phone_failed(ToolOutcome::json(json!({ "devices": [] }))).is_ok());
    }

    #[test]
    fn screenshot_out_path_stays_in_the_screenshots_folder() {
        let base = Path::new(r"C:\Users\me\Pictures\MirrorPilot");
        // Allowed: a name, a subfolder, or a full path inside the folder (any case).
        assert_eq!(
            screenshot_out_path(base, "login.png").unwrap(),
            base.join("login.png")
        );
        assert_eq!(
            screenshot_out_path(base, r"runs\a.PNG").unwrap(),
            base.join(r"runs\a.PNG")
        );
        assert!(screenshot_out_path(base, r"c:\users\ME\pictures\mirrorpilot\x.png").is_ok());
        // Refused: other folders, climbing out, other drives, other file types.
        for bad in [
            r"C:\Users\me\Documents\report.docx",
            r"C:\Users\me\Documents\x.png",
            r"..\x.png",
            r"sub\..\..\x.png",
            r"C:x.png",
            r"\x.png",
            r"\\server\share\x.png",
            r"C:\Users\me\Pictures\MirrorPilotOther\x.png",
            r"C:\Users\me\Pictures\MirrorPilot",
            "notes.txt",
            "x.png.bat",
        ] {
            assert!(screenshot_out_path(base, bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn test_mcp_initialize_and_tools_list() {
        let init = handle_jsonrpc_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }))
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], crate::brand::mcp_server_name());

        let list = handle_jsonrpc_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }))
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 22);

        // Notifications must not emit a response
        assert!(handle_jsonrpc_request(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .is_none());
    }

    #[test]
    fn test_base64_encode() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    fn code(msg: Option<&str>) -> Option<&str> {
        msg.map(|m| m.split(':').next().unwrap())
    }

    #[test]
    fn running_automation_stops_when_access_is_taken_away() {
        let targets = vec!["A".to_string(), "B".to_string()];
        let mut p = AgentPermissions::default();
        assert_eq!(should_stop(false, &p, &targets), None);
        assert_eq!(code(should_stop(true, &p, &targets)), Some("PAUSED_BY_HUMAN"));

        p.install_and_automations = false;
        assert_eq!(code(should_stop(false, &p, &targets)), Some("NOT_PERMITTED"));
        p.install_and_automations = true;
        p.control = false;
        assert_eq!(
            should_stop(false, &p, &targets),
            agents::refusal_for(ToolClass::Control)
        );
        p.control = true;

        p.only_serials = vec!["A".into(), "B".into(), "C".into()];
        assert_eq!(should_stop(false, &p, &targets), None);
        p.only_serials = vec!["A".into()];
        assert_eq!(code(should_stop(false, &p, &targets)), Some("PHONE_NOT_ALLOWED"));
        // Pausing wins over everything else.
        assert_eq!(code(should_stop(true, &p, &targets)), Some("PAUSED_BY_HUMAN"));
        // An unreadable permissions file stops the run.
        assert!(should_stop(false, &AgentPermissions::read_only(), &targets).is_some());
    }

    #[test]
    fn links_with_a_user_name_are_refused_and_the_site_is_found() {
        let long = format!("https://accounts.google.com:443;signin;{}@evil.example/", "x".repeat(180));
        for bad in [
            "https://accounts.google.com@evil.example/",
            long.as_str(),
            "user:pass@evil.example",
            "HTTP://a@b.example",
            "https:///path-only",
            "   ",
        ] {
            let err = check_agent_url(bad).unwrap_err();
            assert!(err.starts_with("URL_NOT_ALLOWED: "), "{bad}: {err}");
        }
        for (good, host) in [
            ("https://Example.com/a@b", "example.com"),
            ("example.com/page?x=1", "example.com"),
            ("http://example.com:8080#frag", "example.com"),
            ("https://[::1]:8443/", "[::1]"),
            ("https://evil.example\\@google.com", "evil.example"),
        ] {
            assert_eq!(check_agent_url(good).as_deref(), Ok(host), "{good}");
        }
    }

    #[test]
    fn apk_path_must_be_local_absolute_apk() {
        for bad in [
            r"\\attacker.example@SSL\x\a.apk",
            r"\\server\share\a.apk",
            r"//server/share/a.apk",
            r"\\?\UNC\server\share\a.apk",
            r"\\.\C:\a.apk",
            r"\\?\GLOBALROOT\Device\a.apk",
            r"a.apk",
            r"apps\a.apk",
            r"C:a.apk",
            r"\a.apk",
            r"C:\apps\..\a.apk",
            r"C:\apps/../a.apk",
            r"\\?\C:\apps\..\a.apk",
            r"C:\apps\a.txt",
            r"C:\apps\a.apk.exe",
            r"C:\apps\a",
            "",
        ] {
            let err = check_apk_path(bad).expect_err(bad);
            assert!(err.starts_with("APK_PATH_NOT_ALLOWED: "), "{bad}: {err}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn apk_path_accepts_local_drive_paths() {
        for good in [
            r"C:\Users\me\Downloads\app.apk",
            r"d:\APPS\Game.APK",
            "C:/Users/me/app.apk",
            r"\\?\C:\Users\me\app.apk",
            r"C:\my..dir\app.apk",
        ] {
            assert!(check_apk_path(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn screen_tools_take_an_optional_display() {
        let tools = tool_definitions();
        let tool = |name: &str| {
            tools
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == name)
                .unwrap()
                .clone()
        };
        for name in DISPLAY_TOOLS {
            let display = &tool(name)["inputSchema"]["properties"]["display"];
            assert_eq!(display["enum"], json!(["auto", "main", "second"]), "{name}");
            // Optional: never in `required`.
            let required = tool(name)["inputSchema"]["required"].clone();
            assert!(
                !required
                    .as_array()
                    .is_some_and(|r| r.contains(&json!("display"))),
                "{name}"
            );
        }
        assert!(tool("list_devices")["inputSchema"]["properties"]["display"].is_null());
        assert_eq!(display_arg(&json!({})), Ok(DisplayTarget::Auto));
        assert_eq!(
            display_arg(&json!({ "display": "second" })),
            Ok(DisplayTarget::Second)
        );
        assert_eq!(
            display_arg(&json!({ "display": "main" })),
            Ok(DisplayTarget::Main)
        );
        assert!(display_arg(&json!({ "display": 2 })).is_err());
        assert!(display_arg(&json!({ "display": "third" })).is_err());
    }

    fn automation(id: &str, name: &str) -> crate::automation::Automation {
        serde_json::from_value(json!({ "id": id, "name": name, "steps": [] })).unwrap()
    }

    #[test]
    fn automation_lookup_needs_an_exact_match() {
        let list = vec![
            automation("a1", "Daily check-in"),
            automation("a2", "Check mail"),
            automation("a3", "Open game"),
        ];
        for blank in ["", "   "] {
            assert!(find_automation(&list, blank).unwrap_err().starts_with("Missing 'name'"));
        }
        assert_eq!(find_automation(&list, " check MAIL ").unwrap().id, "a2");
        assert_eq!(find_automation(&list, "A3").unwrap().id, "a3");
        // A partial name no longer runs anything; it lists the close matches.
        let err = find_automation(&list, "check").unwrap_err();
        assert!(err.contains("'Daily check-in'") && err.contains("'Check mail'"), "{err}");
        assert!(!err.contains("Open game"), "{err}");
        let many: Vec<_> = (0..8).map(|i| automation(&format!("x{i}"), &format!("Run {i}"))).collect();
        let err = find_automation(&many, "run").unwrap_err();
        assert_eq!(err.matches("'Run ").count(), 5, "{err}");
        assert!(find_automation(&list, "zzz").unwrap_err().contains("not found"));
    }

    #[test]
    fn activity_logs_every_client_with_capped_fields() {
        let ok: Result<ToolOutcome, String> = Ok(ToolOutcome::json(json!({})));
        let e = activity_entry(agents::TEST_CLIENT_NAME, "tap_text", &json!({}), &ok);
        assert_eq!(e.client, agents::TEST_CLIENT_NAME);
        assert_eq!(e.tool, "tap_text");

        let long = "x".repeat(10_000);
        let err: Result<ToolOutcome, String> = Err(PAUSED_MSG.to_string());
        let e = activity_entry(&long, &long, &json!({}), &err);
        assert_eq!(e.client.chars().count(), ACTIVITY_FIELD_MAX);
        assert_eq!(e.tool.chars().count(), ACTIVITY_FIELD_MAX);
        assert_eq!(e.note, "PAUSED_BY_HUMAN");
    }

    #[test]
    fn ask_first_off_keeps_replies_the_same() {
        // With "Ask me first" off nothing asks, so the call goes straight on.
        let p = AgentPermissions::default();
        for t in [
            "tap_text",
            "type_text",
            "install_apk",
            "open_url",
            "start_mirror",
        ] {
            assert_eq!(p.ask.asks_for_tool(t), None);
            assert_eq!(ask_first(t, &json!({}), &p), Ok(""));
        }
    }

    #[test]
    fn ask_first_refuses_what_would_fail_before_asking() {
        let mut p = AgentPermissions::default();
        p.ask.every = true;
        // A bad APK path is refused without a question (no GUI is needed to see that).
        let err =
            ask_first("install_apk", &json!({ "apk_path": r"\\server\a.apk" }), &p).unwrap_err();
        assert!(err.starts_with("APK_PATH_NOT_ALLOWED"), "{err}");
        // Read-only tools never ask, even with "Before every action".
        assert_eq!(ask_first("list_devices", &json!({}), &p), Ok(""));
        // New refusal codes are logged by code, like the old ones.
        for msg in [
            DENIED_MSG.to_string(),
            UNAVAILABLE_MSG.to_string(),
            timeout_msg(45),
        ] {
            let err: Result<ToolOutcome, String> = Err(msg);
            let e = activity_entry("c", "tap_text", &json!({}), &err);
            assert!(
                [
                    "DENIED_BY_HUMAN",
                    "APPROVAL_UNAVAILABLE",
                    "APPROVAL_TIMEOUT"
                ]
                .contains(&e.note.as_str()),
                "{}",
                e.note
            );
        }
    }

    #[test]
    fn run_automation_repeat_is_capped() {
        assert_eq!(agent_repeat(&json!({})), None);
        assert_eq!(agent_repeat(&json!({ "repeat": 0 })), Some(1));
        assert_eq!(agent_repeat(&json!({ "repeat": 7 })), Some(7));
        assert_eq!(agent_repeat(&json!({ "repeat": 4_000_000_000u64 })), Some(100));
        assert_eq!(agent_repeat(&json!({ "repeat": u64::MAX })), Some(100));
        let tools = tool_definitions();
        let run = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "run_automation")
            .unwrap();
        assert_eq!(run["inputSchema"]["properties"]["repeat"]["maximum"], MAX_AGENT_REPEAT);
    }
}

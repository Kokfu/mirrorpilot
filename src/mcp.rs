//! Built-in pure-Rust Model Context Protocol (MCP) stdio server (`adb-mirror mcp`).
//!
//! Speaks JSON-RPC 2.0 over newline-delimited stdin/stdout so AI clients (Claude Desktop,
//! Cursor, Antigravity, Codex, Windsurf) can inspect and control connected physical Android
//! devices natively without fragile shell parsing.
//!
//! Includes Human-in-the-Loop safety: read/observe tools always work, while mutating tools
//! check `is_agent_paused()` and return a structured `PAUSED_BY_HUMAN` response when the user
//! has toggled Human Takeover in the ADB Mirror GUI.

use crate::agents::{self, ActivityEntry, AgentPermissions, ToolClass};
use crate::automation::{detect_foreground_app, load_automations, run_automation};
use crate::{
    broadcast_click_text, broadcast_install_apk, broadcast_keyevent, broadcast_launch_app,
    broadcast_open_url, broadcast_scroll, broadcast_tap_normalized, broadcast_text,
    broadcast_unlock, capture_screenshot, get_status, inspect_ui_tree, is_agent_paused,
    list_devices, load_config, read_logcat, run_doctor, screenshots_dir, start_all, start_mirror, stop_all,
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
    Ok(list_devices()?
        .into_iter()
        .filter(|d| d.online && in_scope(&d.serial))
        .map(|d| d.serial)
        .collect())
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_devices",
            "description": "List all connected Android ADB devices with custom aliases, screen sizes, battery levels, transport (USB/Wi-Fi), and live mirroring PIDs.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_status",
            "description": "Get full ADB Mirror status: adb/scrcpy paths, screenshots folder, connected devices, active mirror sessions, and whether agent control is paused by human.",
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
            "name": "start_mirror",
            "description": "Start scrcpy screen mirroring for a specific device serial or all online devices concurrently (non-blocking).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "serial": { "type": "string", "description": "Specific serial, or omit to mirror all online devices" },
                    "force": { "type": "boolean", "description": "Restart mirroring if already running" }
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
            "description": "Size-independent tap: locate a visible button/label in the UI tree on target device(s) and tap its center.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Visible text or content-desc to tap" },
                    "exact": { "type": "boolean" },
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
            "description": "Open a URL in Chrome or default browser on target device(s).",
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
            "description": "Batch-install a local .apk file onto one or all online Android devices concurrently.",
            "inputSchema": {
                "type": "object",
                "required": ["apk_path"],
                "properties": {
                    "apk_path": { "type": "string" },
                    "serials": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "run_automation",
            "description": "Run a saved no-code automation by name or ID across selected/online devices.",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "repeat": { "type": "integer" },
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

fn call_tool(name: &str, args: &Value) -> Result<ToolOutcome, String> {
    if is_mutating_tool(name) && is_agent_paused() {
        return Err(
            "PAUSED_BY_HUMAN: Human operator has paused AI agent actions in ADB Mirror GUI. Wait until human resumes control."
                .to_string(),
        );
    }
    let (perms, _unreadable) = agents::load_permissions();
    let class = agents::tool_class(name);
    if !perms.allows(class) {
        return Err(agents::refusal_for(class).unwrap_or("NOT_PERMITTED").to_string());
    }
    let scope = (!perms.only_serials.is_empty()).then(|| perms.only_serials.clone());
    SCOPE.with(|s| *s.borrow_mut() = scope);
    let result = call_tool_scoped(name, args, &perms);
    SCOPE.with(|s| *s.borrow_mut() = None);
    result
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
        "start_mirror" => {
            let opts = load_config();
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Some(serial) = args.get("serial").and_then(|v| v.as_str()) {
                check_scope(&[serial.to_string()])?;
                let res = start_mirror(serial, None, &opts, force)?;
                Ok(ToolOutcome::json(json!(res)))
            } else if scoped {
                let mut res = Vec::new();
                for serial in online_in_scope()? {
                    res.push(start_mirror(&serial, None, &opts, force)?);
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
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_click_text(&serials, query, exact)? }),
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
            let serials = extract_serials(args)?;
            let apk = args
                .get("apk_path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'apk_path'")?;
            Ok(ToolOutcome::json(
                json!({ "results": broadcast_install_apk(&serials, Path::new(apk))? }),
            ))
        }
        "run_automation" => {
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'name'")?;
            let repeat = args.get("repeat").and_then(|v| v.as_u64()).map(|n| n as u32);
            let list = load_automations();
            let q = name.trim().to_ascii_lowercase();
            let auto = list
                .iter()
                .find(|a| a.id.to_ascii_lowercase() == q || a.name.to_ascii_lowercase() == q)
                .or_else(|| list.iter().find(|a| a.name.to_ascii_lowercase().contains(&q)))
                .ok_or_else(|| format!("Automation '{name}' not found"))?;
            let mut serials = extract_serials(args)?;
            if !has_explicit_serials(args) && !auto.excluded_serials.is_empty() {
                serials.retain(|s| !auto.excluded_serials.contains(s));
                if serials.is_empty() {
                    return Err("No target devices selected for this automation (all online devices are excluded in its 'Run On' selector).".to_string());
                }
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let report = run_automation(auto, &serials, repeat, &cancel, |_, _, _, _| {});
            Ok(ToolOutcome::json(json!(report)))
        }
        other => Err(format!("Unknown MCP tool '{other}'")),
    }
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
            let outcome = call_tool(tool_name, &args);
            log_activity(tool_name, &args, &outcome);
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
    let detail = match tool {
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
    };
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

fn log_activity(tool: &str, args: &Value, outcome: &Result<ToolOutcome, String>) {
    let client = CLIENT_NAME.lock().map(|c| c.clone()).unwrap_or_default();
    if client == agents::TEST_CLIENT_NAME {
        return;
    }
    let note = match outcome {
        Ok(_) => String::new(),
        Err(e) => match e.split_once(':') {
            Some((code, _)) if code.chars().all(|c| c.is_ascii_uppercase() || c == '_') => {
                code.to_string()
            }
            _ => "failed".to_string(),
        },
    };
    agents::record_activity(&ActivityEntry {
        t_ms: agents::now_ms(),
        client,
        tool: tool.to_string(),
        target: activity_target(tool, args),
        ok: outcome.is_ok(),
        note,
    });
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
        assert_eq!(tools.len(), 20);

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
}

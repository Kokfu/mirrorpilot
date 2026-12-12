//! No-code visual automation engine for multi-device workflows.
//!
//! Stores user automations as clean JSON in `%LOCALAPPDATA%\adb-mirror\automations.json`,
//! ships with beginner-friendly starter templates, and executes step-by-step across all
//! target devices concurrently with live progress reporting and instant cancellation.

use crate::{
    app_data_dir, atomic_write, check_before_overwrite, decrypt_note_dpapi, encrypt_note_dpapi,
    read_data_file, DataFile, broadcast_click_text, broadcast_keyevent, broadcast_launch_app,
    broadcast_open_url, broadcast_scroll, broadcast_swipe_normalized, broadcast_tap_normalized,
    broadcast_text, broadcast_unlock, broadcast_wait_text, capture_screenshot, find_adb,
    new_hidden_command, screenshot_png, BroadcastResult,
};
use crate::fastwatch::{watch_and_tap, WatchReport};
use crate::imagematch::{self, Gray};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AutomationStep {
    Unlock {
        /// Optional override PIN/password; if empty, uses each phone's own saved Note/PIN
        #[serde(default)]
        pin: String,
    },
    OpenUrl {
        url: String,
        #[serde(default)]
        browser: String,
    },
    LaunchApp {
        package: String,
    },
    TapText {
        query: String,
        #[serde(default)]
        exact: bool,
    },
    IfTextTap {
        /// Optional popup/banner button: taps if visible on screen, skips cleanly if absent
        query: String,
        #[serde(default)]
        exact: bool,
    },
    WaitText {
        query: String,
        #[serde(default = "default_wait_timeout")]
        timeout_secs: u64,
    },
    Scroll {
        /// "up" (scroll down feed), "down" (scroll up feed), "left" (next page), "right" (prev page)
        direction: String,
    },
    TapPos {
        nx: f32,
        ny: f32,
    },
    SwipePos {
        nx1: f32,
        ny1: f32,
        nx2: f32,
        ny2: f32,
        #[serde(default = "default_swipe_ms")]
        duration_ms: u32,
    },
    TypeText {
        text: String,
    },
    PressKey {
        /// e.g. HOME, BACK, ENTER, WAKEUP, APP_SWITCH, VOLUME_UP, VOLUME_DOWN
        keycode: String,
    },
    Wait {
        ms: u64,
    },
    Screenshot,
    /// Waits for a saved picture to show on screen and taps its centre.
    TapImage {
        /// Name of a picture saved in the data folder's `pictures` folder.
        image: String,
        #[serde(default = "default_image_wait")]
        timeout_secs: u64,
        /// Skip cleanly instead of failing when the picture doesn't show up.
        #[serde(default)]
        optional: bool,
    },
    /// Watches for a saved picture many times a second (through the phone's mirror window
    /// when it's open) and taps it the moment it shows. For things on screen only briefly.
    WatchImage {
        image: String,
        #[serde(default = "default_watch_secs")]
        timeout_secs: u64,
        #[serde(default)]
        optional: bool,
        /// Tap every time it shows (falling or moving things), until it's gone for 3 s.
        #[serde(default)]
        keep_tapping: bool,
    },
}

fn default_image_wait() -> u64 {
    10
}

fn default_watch_secs() -> u64 {
    60
}

fn default_wait_timeout() -> u64 {
    12
}

fn default_swipe_ms() -> u32 {
    260
}

impl AutomationStep {
    pub fn kind_label(&self) -> &'static str {
        match self {
            AutomationStep::Unlock { .. } => "Wake & Unlock",
            AutomationStep::OpenUrl { .. } => "Open Website",
            AutomationStep::LaunchApp { .. } => "Open App / Game",
            AutomationStep::TapText { .. } => "Tap by Text",
            AutomationStep::IfTextTap { .. } => "If Text -> Tap",
            AutomationStep::WaitText { .. } => "Wait for Text",
            AutomationStep::Scroll { .. } => "Scroll / Page",
            AutomationStep::TapPos { .. } => "Tap Screen %",
            AutomationStep::SwipePos { .. } => "Swipe Screen %",
            AutomationStep::TypeText { .. } => "Type Text",
            AutomationStep::PressKey { .. } => "Press Button",
            AutomationStep::Wait { .. } => "Wait / Pause",
            AutomationStep::Screenshot => "Take Screenshot",
            AutomationStep::TapImage { .. } => "Tap Picture",
            AutomationStep::WatchImage { .. } => "Watch Picture (fast)",
        }
    }

    /// The saved picture a "Tap picture" or "Watch picture" step looks for.
    pub fn picture_mut(&mut self) -> Option<&mut String> {
        match self {
            AutomationStep::TapImage { image, .. } | AutomationStep::WatchImage { image, .. } => {
                Some(image)
            }
            _ => None,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            AutomationStep::Unlock { pin } => {
                if pin.trim().is_empty() {
                    "Wake & Unlock (using each phone's saved Note/PIN)".to_string()
                } else {
                    "Wake & Unlock (custom PIN)".to_string()
                }
            }
            AutomationStep::OpenUrl { url, browser } => {
                if browser.trim().is_empty() {
                    format!("Open {url}")
                } else {
                    format!("Open {url} in {browser}")
                }
            }
            AutomationStep::LaunchApp { package } => format!("Launch {package}"),
            AutomationStep::TapText { query, .. } => format!("Tap '{query}'"),
            AutomationStep::IfTextTap { query, .. } => format!("If '{query}' visible -> Tap"),
            AutomationStep::WaitText {
                query,
                timeout_secs,
            } => format!("Wait for '{query}' (max {timeout_secs}s)"),
            AutomationStep::Scroll { direction } => match direction.as_str() {
                "up" => "Scroll Down (feed)".to_string(),
                "down" => "Scroll Up (feed)".to_string(),
                "left" => "Next Page (→)".to_string(),
                "right" => "Previous Page (←)".to_string(),
                other => format!("Scroll {other}"),
            },
            AutomationStep::TapPos { nx, ny } => {
                format!("Tap ({:.0}%, {:.0}%)", nx * 100.0, ny * 100.0)
            }
            AutomationStep::SwipePos {
                nx1,
                ny1,
                nx2,
                ny2,
                duration_ms,
            } => format!(
                "Swipe ({:.0}%,{:.0}%) → ({:.0}%,{:.0}%) in {duration_ms}ms",
                nx1 * 100.0,
                ny1 * 100.0,
                nx2 * 100.0,
                ny2 * 100.0
            ),
            AutomationStep::TypeText { text } => format!("Type \"{text}\""),
            AutomationStep::PressKey { keycode } => format!("Press {keycode}"),
            AutomationStep::Wait { ms } => {
                if *ms >= 1000 && ms % 100 == 0 {
                    format!("Wait {:.1}s", *ms as f64 / 1000.0)
                } else {
                    format!("Wait {ms}ms")
                }
            }
            AutomationStep::Screenshot => "Take Screenshot on all devices".to_string(),
            AutomationStep::TapImage {
                image,
                timeout_secs,
                optional,
            } => {
                let name = if image.is_empty() { "(no picture chosen)" } else { image };
                if *optional {
                    format!("Tap picture '{name}' if it shows within {timeout_secs}s")
                } else {
                    format!("Tap picture '{name}' (wait up to {timeout_secs}s)")
                }
            }
            AutomationStep::WatchImage {
                image,
                timeout_secs,
                optional,
                keep_tapping,
            } => {
                let name = if image.is_empty() { "(no picture chosen)" } else { image };
                let what = if *keep_tapping { "tap it every time it shows" } else { "tap it" };
                let skip = if *optional { ", skip if not seen" } else { "" };
                format!("Watch for picture '{name}' and {what} (up to {timeout_secs}s{skip})")
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Automation {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_repeat")]
    pub repeat: u32,
    /// Optional auto-run interval in minutes (0 = manual only)
    #[serde(default)]
    pub schedule_mins: u32,
    /// Optional per-automation excluded device serials (unchecked devices in the Run On selector)
    #[serde(default)]
    pub excluded_serials: Vec<String>,
    pub steps: Vec<AutomationStep>,
}

fn default_repeat() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AutomationStore {
    pub automations: Vec<Automation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepExecutionReport {
    pub loop_index: u32,
    pub step_index: usize,
    pub step_summary: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub automation_name: String,
    pub completed: bool,
    pub cancelled: bool,
    pub steps_executed: usize,
    pub logs: Vec<StepExecutionReport>,
}

pub fn automations_path() -> PathBuf {
    app_data_dir().join("automations.json")
}

pub fn default_starter_automations() -> Vec<Automation> {
    vec![
        Automation {
            id: "template-browse-rust".to_string(),
            name: "Browse Website & Scroll".to_string(),
            description: "Wakes & unlocks phones, opens Wikipedia in Chrome, waits for load, scrolls smoothly, and saves screenshots.".to_string(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            steps: vec![
                AutomationStep::Unlock { pin: String::new() },
                AutomationStep::OpenUrl {
                    url: "https://en.m.wikipedia.org/wiki/Rust_(programming_language)".to_string(),
                    browser: "chrome".to_string(),
                },
                AutomationStep::WaitText {
                    query: "Rust".to_string(),
                    timeout_secs: 15,
                },
                AutomationStep::Scroll {
                    direction: "up".to_string(),
                },
                AutomationStep::Wait { ms: 800 },
                AutomationStep::Scroll {
                    direction: "up".to_string(),
                },
                AutomationStep::Wait { ms: 800 },
                AutomationStep::Scroll {
                    direction: "down".to_string(),
                },
                AutomationStep::Wait { ms: 600 },
                AutomationStep::Screenshot,
            ],
        },
        Automation {
            id: "template-open-chrome-search".to_string(),
            name: "Open Google & Screenshot".to_string(),
            description: "Wakes & unlocks phones, opens Google in Chrome, pauses, and captures screenshots.".to_string(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            steps: vec![
                AutomationStep::Unlock { pin: String::new() },
                AutomationStep::OpenUrl {
                    url: "https://www.google.com".to_string(),
                    browser: "chrome".to_string(),
                },
                AutomationStep::Wait { ms: 2500 },
                AutomationStep::Screenshot,
            ],
        },
        Automation {
            id: "template-home-reset".to_string(),
            name: "Clean Return Home".to_string(),
            description: "Wakes & unlocks phones, returns to Home screen, and flips cleanly to Page 2 and back.".to_string(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            steps: vec![
                AutomationStep::Unlock { pin: String::new() },
                AutomationStep::PressKey {
                    keycode: "HOME".to_string(),
                },
                AutomationStep::Wait { ms: 700 },
                AutomationStep::Scroll {
                    direction: "left".to_string(),
                },
                AutomationStep::Wait { ms: 700 },
                AutomationStep::Scroll {
                    direction: "right".to_string(),
                },
            ],
        },
    ]
}

/// Copy of `automations.json` as it was before the last save that changed it.
pub const BACKUP_FILE: &str = "automations.backup.json";
/// Copy that MirrorPilot/ADB Mirror 0.7 can read, written only while an automation uses a
/// step 0.7 doesn't know ("Tap picture"); those steps are left out of it.
pub const FOR_07_FILE: &str = "automations.for-0.7.json";

pub fn load_automations() -> Vec<Automation> {
    load_automations_from(&automations_path())
}

/// Reads automations from `path`. A fresh profile gets the starter set. A file that can't
/// be read is moved aside (never overwritten) and the starters are used, with a warning.
pub(crate) fn load_automations_from(path: &Path) -> Vec<Automation> {
    match read_data_file::<AutomationStore>(path, "Automations", "the starter automations are in use") {
        // A PIN that can't be decrypted (file from another Windows account) stays as
        // stored; the Unlock step then asks for it again instead of typing it.
        DataFile::Loaded(store) => map_pins(&store.automations, |p| {
            decrypt_note_dpapi(p).unwrap_or_else(|| p.to_string())
        }),
        DataFile::Missing | DataFile::SetAside { .. } => {
            let starters = default_starter_automations();
            let _ = save_automations_to(path, &starters);
            starters
        }
    }
}

pub fn save_automations(list: &[Automation]) -> Result<(), String> {
    save_automations_to(&automations_path(), list)
}

/// Saves automations. Before replacing the file it copies the current version to
/// [`BACKUP_FILE`], and it keeps [`FOR_07_FILE`] in step for going back to 0.7.
pub(crate) fn save_automations_to(path: &Path, list: &[Automation]) -> Result<(), String> {
    let encrypted = map_pins(list, encrypt_note_dpapi);
    let store = AutomationStore {
        automations: encrypted.clone(),
    };
    let json = serde_json::to_string_pretty(&store).map_err(|e| e.to_string())?;
    let previous = check_before_overwrite::<AutomationStore>(path, "Automations")?;
    if let Some(prev) = previous {
        // An older version may have written PINs in plain text: encrypt them in the
        // backup copy too.
        let prev = match serde_json::from_slice::<AutomationStore>(&prev) {
            Ok(old) if has_plaintext_pins(&old.automations) => serde_json::to_string_pretty(
                &AutomationStore {
                    automations: map_pins(&old.automations, encrypt_note_dpapi),
                },
            )
            .map(String::into_bytes)
            .unwrap_or(prev),
            _ => prev,
        };
        if prev != json.as_bytes() {
            atomic_write(&path.with_file_name(BACKUP_FILE), &prev)?;
        }
    }
    atomic_write(path, json.as_bytes())?;
    let for_07 = path.with_file_name(FOR_07_FILE);
    match readable_by_07(&encrypted) {
        Some(old) => {
            let json = serde_json::to_string_pretty(&AutomationStore { automations: old })
                .map_err(|e| e.to_string())?;
            atomic_write(&for_07, json.as_bytes())?;
        }
        None => {
            let _ = fs::remove_file(&for_07);
        }
    }
    Ok(())
}

/// Text shown instead of a custom Unlock PIN to AI agents and in `mirrorpilot automations`.
pub const HIDDEN_PIN: &str = "(hidden)";

/// The list with every custom Unlock PIN passed through `f` (empty PINs are left alone).
fn map_pins(list: &[Automation], f: impl Fn(&str) -> String) -> Vec<Automation> {
    let mut out = list.to_vec();
    for a in &mut out {
        for step in &mut a.steps {
            if let AutomationStep::Unlock { pin } = step {
                if !pin.is_empty() {
                    *pin = f(pin);
                }
            }
        }
    }
    out
}

/// True when a custom Unlock PIN in `list` is stored as plain text.
pub fn has_plaintext_pins(list: &[Automation]) -> bool {
    list.iter().flat_map(|a| &a.steps).any(|s| {
        matches!(s, AutomationStep::Unlock { pin } if !pin.is_empty() && !pin.starts_with("dpapi:"))
    })
}

/// The list with custom Unlock PINs replaced by `replacement`: for showing automations
/// to AI agents and scripts, or copying one to share.
pub fn without_pins(list: &[Automation], replacement: &str) -> Vec<Automation> {
    map_pins(list, |_| replacement.to_string())
}

/// True for steps that version 0.7 can't read (one such step makes 0.7 discard the file).
fn is_new_in_08(step: &AutomationStep) -> bool {
    matches!(step, AutomationStep::TapImage { .. } | AutomationStep::WatchImage { .. })
}

/// The list without steps 0.7 can't read, or `None` when the list needs no changes.
fn readable_by_07(list: &[Automation]) -> Option<Vec<Automation>> {
    if !list.iter().any(|a| a.steps.iter().any(is_new_in_08)) {
        return None;
    }
    Some(
        list.iter()
            .map(|a| {
                let mut a = a.clone();
                let before = a.steps.len();
                a.steps.retain(|s| !is_new_in_08(s));
                let removed = before - a.steps.len();
                if removed > 0 {
                    let note = format!("[{removed} Tap picture step(s) left out for version 0.7]");
                    a.description = if a.description.is_empty() {
                        note
                    } else {
                        format!("{} {note}", a.description)
                    };
                }
                a
            })
            .collect(),
    )
}

/// Extracts the foreground package name from `dumpsys window` output across Android 10–15 OEMs.
pub fn parse_foreground_package(dumpsys: &str) -> Option<String> {
    for line in dumpsys.lines() {
        if !line.contains("mCurrentFocus=") && !line.contains("mFocusedApp=") {
            continue;
        }
        // Look for tokens like `com.gof.global/com.unity3d.player.MyMainPlayerActivity`
        for token in line.split_whitespace() {
            let cleaned = token.trim_matches(|c| c == '{' || c == '}' || c == ',');
            if let Some((pkg, activity)) = cleaned.split_once('/') {
                if !pkg.is_empty()
                    && !activity.is_empty()
                    && pkg.contains('.')
                    && pkg
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
                {
                    return Some(pkg.to_string());
                }
            }
        }
    }
    None
}

fn is_launcher_package(pkg: &str) -> bool {
    let lower = pkg.to_ascii_lowercase();
    lower.contains("launcher")
        || lower == "com.miui.home"
        || lower == "com.sec.android.app.launcher"
        || lower == "com.oppo.launcher"
        || lower == "com.android.systemui"
}

/// Detects the currently open foreground app/game package on a single device.
pub fn detect_foreground_app(serial: &str) -> Result<Option<String>, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = new_hidden_command(&adb)
        .args(["-s", serial, "shell", "dumpsys", "window"])
        .output()
        .map_err(|e| format!("Failed to inspect foreground app: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_foreground_package(&text))
}

/// Scans online devices and returns `(serial, package)` of an open app/game,
/// preferring a real open app/game over a Home launcher screen.
pub fn detect_any_open_app(serials: &[String]) -> Result<(String, String), String> {
    let mut fallback: Option<(String, String)> = None;
    for serial in serials {
        if let Ok(Some(pkg)) = detect_foreground_app(serial) {
            if !is_launcher_package(&pkg) {
                return Ok((serial.clone(), pkg));
            }
            if fallback.is_none() {
                fallback = Some((serial.clone(), pkg));
            }
        }
    }
    fallback.ok_or_else(|| {
        "No open app detected (unlock a phone and open the app/game you want first).".to_string()
    })
}

/// Lists user-installed third-party packages (plus Chrome/Settings) from a connected device
/// so non-coders can pick apps/games from a dropdown instead of memorizing package IDs.
pub fn list_device_packages(serial: &str) -> Result<Vec<String>, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = new_hidden_command(&adb)
        .args(["-s", serial, "shell", "pm", "list", "packages", "-3"])
        .output()
        .map_err(|e| format!("Failed to list packages: {e}"))?;
    let mut pkgs: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().strip_prefix("package:"))
        .map(str::to_string)
        .collect();
    for common in ["com.android.chrome", "com.android.settings"] {
        if !pkgs.iter().any(|p| p == common) {
            pkgs.push(common.to_string());
        }
    }
    pkgs.sort();
    Ok(pkgs)
}

fn summarize_broadcast(results: Result<Vec<BroadcastResult>, String>) -> (bool, String) {
    match results {
        Ok(list) => {
            let ok_cnt = list.iter().filter(|r| r.ok).count();
            let total = list.len();
            let errs: Vec<String> = list
                .iter()
                .filter(|r| !r.ok)
                .map(|r| format!("{}: {}", r.serial, r.message))
                .collect();
            if errs.is_empty() {
                (true, format!("OK on {ok_cnt}/{total} device(s)"))
            } else {
                (
                    ok_cnt > 0,
                    format!("OK {ok_cnt}/{total} ({})", errs.join("; ")),
                )
            }
        }
        Err(e) => (false, e),
    }
}

/// Looks for `image` on one phone until `timeout_secs` pass, then taps it.
/// Returns Ok(Some(score)) when tapped, Ok(None) when it never showed up.
fn tap_image_on(serial: &str, picture: &Gray, from_short_side: Option<u32>, timeout_secs: u64) -> Result<Option<f32>, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        let png = screenshot_png(serial)?;
        let (screen, _) = imagematch::decode_png_gray(&png)?;
        if let Some(f) = imagematch::find(&screen, picture, from_short_side) {
            if f.score >= imagematch::MATCH_THRESHOLD {
                let out = new_hidden_command(&adb)
                    .args(["-s", serial, "shell", &format!("input tap {} {}", f.x, f.y)])
                    .output()
                    .map_err(|e| e.to_string())?;
                return if out.status.success() {
                    Ok(Some(f.score))
                } else {
                    Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
                };
            }
        }
        if std::time::Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(400));
    }
}

fn execute_tap_image(serials: &[String], image: &str, timeout_secs: u64, optional: bool) -> (bool, String) {
    if image.trim().is_empty() {
        return (false, "No picture chosen for this step".to_string());
    }
    let (picture, short_side) = match imagematch::load_picture(image) {
        Ok(p) => p,
        Err(e) => return (false, e),
    };
    let results: Vec<Result<Option<f32>, String>> = thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let picture = &picture;
                scope.spawn(move || tap_image_on(serial, picture, short_side, timeout_secs))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("crashed".to_string())))
            .collect()
    });
    let total = serials.len();
    let tapped = results.iter().filter(|r| matches!(r, Ok(Some(_)))).count();
    let missing = results.iter().filter(|r| matches!(r, Ok(None))).count();
    let errors: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    let ok = errors.is_empty() && (optional || missing == 0);
    let mut msg = format!("Tapped '{image}' on {tapped}/{total} device(s)");
    if missing > 0 {
        msg.push_str(&format!(
            "; not seen on {missing}{}",
            if optional { " (skipped)" } else { "" }
        ));
    }
    if let Some(e) = errors.first() {
        msg.push_str(&format!("; {e}"));
    }
    (ok, msg)
}

fn execute_watch_image(
    serials: &[String],
    image: &str,
    timeout_secs: u64,
    optional: bool,
    keep_tapping: bool,
    cancel: &AtomicBool,
) -> (bool, String) {
    if image.trim().is_empty() {
        return (false, "No picture chosen for this step".to_string());
    }
    let (picture, short_side) = match imagematch::load_picture(image) {
        Ok(p) => p,
        Err(e) => return (false, e),
    };
    let timeout = Duration::from_secs(timeout_secs.max(1));
    let results: Vec<Result<WatchReport, String>> = thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let picture = &picture;
                scope.spawn(move || {
                    watch_and_tap(serial, picture, short_side, timeout, keep_tapping, cancel)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("crashed".to_string())))
            .collect()
    });
    let total = serials.len();
    let seen: Vec<&WatchReport> = results.iter().filter_map(|r| r.as_ref().ok()).filter(|r| r.taps > 0).collect();
    let missing = results.iter().filter(|r| matches!(r, Ok(rep) if rep.taps == 0)).count();
    let errors: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    let cancelled = results.iter().any(|r| matches!(r, Ok(rep) if rep.cancelled));
    let ok = errors.is_empty() && (optional || missing == 0) && !cancelled;
    let taps: u32 = seen.iter().map(|r| r.taps).sum();
    let mut msg = if keep_tapping {
        format!("Tapped '{image}' {taps} time(s) on {}/{total} device(s)", seen.len())
    } else {
        format!("Tapped '{image}' on {}/{total} device(s)", seen.len())
    };
    // How quickly it looked: the worst phone, and where its screen came from.
    if let Some(r) = results.iter().filter_map(|r| r.as_ref().ok()).max_by_key(|r| r.ms_per_look()) {
        let source = match r.adb_reason {
            Some(why) if r.window_looks * 2 < r.looks => format!("adb: {why}"),
            _ => "mirror window".to_string(),
        };
        msg.push_str(&format!(" (looked every ~{} ms via {source})", r.ms_per_look()));
    }
    if missing > 0 {
        msg.push_str(&format!(
            "; not seen on {missing}{}",
            if optional { " (skipped)" } else { "" }
        ));
    }
    if cancelled {
        msg.push_str("; stopped");
    }
    if let Some(e) = errors.first() {
        msg.push_str(&format!("; {e}"));
    }
    (ok, msg)
}

/// Runs one step. Long "Watch picture" steps run until done; [`run_automation`] can stop them.
pub fn execute_step(serials: &[String], step: &AutomationStep) -> (bool, String) {
    execute_step_cancellable(serials, step, &AtomicBool::new(false))
}

fn execute_step_cancellable(serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> (bool, String) {
    match step {
        AutomationStep::WatchImage {
            image,
            timeout_secs,
            optional,
            keep_tapping,
        } => execute_watch_image(serials, image, *timeout_secs, *optional, *keep_tapping, cancel),
        AutomationStep::TapImage {
            image,
            timeout_secs,
            optional,
        } => execute_tap_image(serials, image, *timeout_secs, *optional),
        AutomationStep::Unlock { pin } if pin.starts_with("dpapi:") => (
            false,
            "This step's custom PIN was saved under another Windows account and can't be read here. Type it again in the Unlock step.".to_string(),
        ),
        AutomationStep::Unlock { pin } if pin == HIDDEN_PIN => (
            false,
            "This step's custom PIN was left out when the automation was shared. Type it again in the Unlock step.".to_string(),
        ),
        AutomationStep::Unlock { pin } => {
            let opt_pin = if pin.trim().is_empty() {
                None
            } else {
                Some(pin.as_str())
            };
            summarize_broadcast(broadcast_unlock(serials, opt_pin))
        }
        AutomationStep::OpenUrl { url, browser } => {
            let pkg = if browser.trim().is_empty() {
                None
            } else {
                Some(browser.as_str())
            };
            summarize_broadcast(broadcast_open_url(serials, url, pkg))
        }
        AutomationStep::LaunchApp { package } => {
            summarize_broadcast(broadcast_launch_app(serials, package))
        }
        AutomationStep::TapText { query, exact } => {
            summarize_broadcast(broadcast_click_text(serials, query, *exact))
        }
        AutomationStep::IfTextTap { query, exact } => match broadcast_click_text(serials, query, *exact) {
            Ok(list) => {
                let tapped = list.iter().filter(|r| r.ok).count();
                let total = list.len();
                (
                    true,
                    if tapped == 0 {
                        format!("'{query}' not visible — skipped cleanly on {total} device(s)")
                    } else {
                        format!("Tapped '{query}' on {tapped}/{total} device(s)")
                    },
                )
            }
            Err(e) => (false, e),
        },
        AutomationStep::WaitText {
            query,
            timeout_secs,
        } => summarize_broadcast(broadcast_wait_text(serials, query, false, *timeout_secs)),
        AutomationStep::Scroll { direction } => {
            summarize_broadcast(broadcast_scroll(serials, direction, false))
        }
        AutomationStep::TapPos { nx, ny } => {
            summarize_broadcast(broadcast_tap_normalized(serials, *nx, *ny, false))
        }
        AutomationStep::SwipePos {
            nx1,
            ny1,
            nx2,
            ny2,
            duration_ms,
        } => summarize_broadcast(broadcast_swipe_normalized(
            serials,
            *nx1,
            *ny1,
            *nx2,
            *ny2,
            *duration_ms,
            false,
        )),
        AutomationStep::TypeText { text } => summarize_broadcast(broadcast_text(serials, text)),
        AutomationStep::PressKey { keycode } => {
            summarize_broadcast(broadcast_keyevent(serials, keycode))
        }
        AutomationStep::Wait { ms } => {
            // Short slices so Stop (or an agent pause) ends the wait at once.
            let mut remaining = *ms;
            while remaining > 0 {
                if cancel.load(Ordering::Relaxed) {
                    return (false, format!("Stopped after waiting {}ms", ms - remaining));
                }
                let chunk = remaining.min(100);
                thread::sleep(Duration::from_millis(chunk));
                remaining -= chunk;
            }
            (true, format!("Waited {ms}ms"))
        }
        AutomationStep::Screenshot => {
            let mut ok_cnt = 0usize;
            thread::scope(|scope| {
                let handles: Vec<_> = serials
                    .iter()
                    .map(|serial| scope.spawn(move || capture_screenshot(serial, None).is_ok()))
                    .collect();
                for h in handles {
                    if matches!(h.join(), Ok(true)) {
                        ok_cnt += 1;
                    }
                }
            });
            (
                ok_cnt == serials.len(),
                format!("Saved screenshots for {ok_cnt}/{} device(s)", serials.len()),
            )
        }
    }
}

pub fn run_automation<F>(
    automation: &Automation,
    serials: &[String],
    repeat_override: Option<u32>,
    cancel_flag: &Arc<AtomicBool>,
    mut on_progress: F,
) -> RunReport
where
    F: FnMut(u32, usize, &str, Option<&StepExecutionReport>),
{
    let total_loops = repeat_override.unwrap_or(automation.repeat).max(1);
    let mut logs = Vec::new();
    let mut cancelled = false;

    'outer: for loop_idx in 1..=total_loops {
        for (step_idx, step) in automation.steps.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                cancelled = true;
                break 'outer;
            }
            let summary = step.summary();
            on_progress(loop_idx, step_idx, &summary, None);

            // Make Wait steps interruptible every 100ms so clicking Stop responds immediately
            let (ok, detail) = match step {
                AutomationStep::Wait { ms } => {
                    let mut remaining = *ms;
                    while remaining > 0 {
                        if cancel_flag.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'outer;
                        }
                        let chunk = remaining.min(100);
                        thread::sleep(Duration::from_millis(chunk));
                        remaining -= chunk;
                    }
                    (true, format!("Waited {ms}ms"))
                }
                other => execute_step_cancellable(serials, other, cancel_flag),
            };
            if cancel_flag.load(Ordering::Relaxed) && matches!(step, AutomationStep::WatchImage { .. }) {
                cancelled = true;
            }

            let report = StepExecutionReport {
                loop_index: loop_idx,
                step_index: step_idx,
                step_summary: summary.clone(),
                ok,
                detail,
            };
            on_progress(loop_idx, step_idx, &summary, Some(&report));
            logs.push(report);
        }
    }

    RunReport {
        automation_name: automation.name.clone(),
        completed: !cancelled,
        cancelled,
        steps_executed: logs.len(),
        logs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{data_warnings_snapshot, set_aside_data_files_in_for_tests as set_aside_in};

    fn auto_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mirrorpilot-auto-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// automations.json written by v0.7.0 (its starter set), plus one automation that uses
    /// every step kind v0.7.0 knows. v0.7.0 itself reads this file without changes.
    const V070_AUTOMATIONS: &str = include_str!("../tests/fixtures/v0.7.0/automations.json");

    /// Step kinds v0.7.0 can read; any other kind makes it discard the whole file.
    const V070_KINDS: &[&str] = &[
        "unlock", "open_url", "launch_app", "tap_text", "if_text_tap", "wait_text", "scroll",
        "tap_pos", "swipe_pos", "type_text", "press_key", "wait", "screenshot",
    ];

    fn picture_step() -> AutomationStep {
        AutomationStep::TapImage {
            image: "ok-button".into(),
            timeout_secs: 10,
            optional: false,
        }
    }

    #[test]
    fn v070_automations_load_unchanged() {
        let dir = auto_test_dir("v070");
        let path = dir.join("automations.json");
        fs::write(&path, V070_AUTOMATIONS).unwrap();
        let list = load_automations_from(&path);
        assert_eq!(list.len(), 4);
        assert_eq!(list[3].name, "Every 0.7 step");
        assert_eq!(list[3].steps.len(), 13);
        assert_eq!((list[3].repeat, list[3].schedule_mins), (2, 30));
        assert_eq!(list[3].excluded_serials, vec!["FAKE0002".to_string()]);
        assert!(set_aside_in(&dir).is_empty());
        // Loading didn't rewrite it, and saving it again gives the same JSON, except that
        // the custom Unlock PIN is now encrypted.
        assert_eq!(fs::read_to_string(&path).unwrap(), V070_AUTOMATIONS);
        assert!(has_plaintext_pins(&list));
        save_automations_to(&path, &list).unwrap();
        let mut original: serde_json::Value = serde_json::from_str(V070_AUTOMATIONS).unwrap();
        let mut saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let pin_of = |v: &mut serde_json::Value| -> String {
            let steps = v["automations"][3]["steps"].as_array_mut().unwrap();
            let unlock = steps.iter_mut().find(|s| s["kind"] == "unlock" && s["pin"] != "").unwrap();
            let pin = unlock["pin"].as_str().unwrap().to_string();
            unlock["pin"] = serde_json::Value::String(String::new());
            pin
        };
        assert_eq!(pin_of(&mut original), "0000");
        let stored = pin_of(&mut saved);
        if cfg!(windows) {
            assert!(stored.starts_with("dpapi:"), "PIN saved in plain text");
        }
        assert_eq!(saved, original);
        assert_eq!(load_automations_from(&path), list, "the PIN reads back");
        assert!(!dir.join(FOR_07_FILE).exists(), "nothing 0.7 can't read");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_automations_are_set_aside_and_starters_used() {
        let dir = auto_test_dir("bad");
        let path = dir.join("automations.json");
        // A step kind this version doesn't know, as a newer version might write.
        let bad = r#"{ "automations": [ { "id": "a", "name": "Mine", "steps": [ { "kind": "from_the_future" } ] } ] }"#;
        fs::write(&path, bad).unwrap();
        let list = load_automations_from(&path);
        assert_eq!(list, default_starter_automations());
        let kept = set_aside_in(&dir);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].starts_with("automations.json.unreadable-"), "{kept:?}");
        assert_eq!(fs::read_to_string(dir.join(&kept[0])).unwrap(), bad);
        assert!(
            data_warnings_snapshot().iter().any(|w| w.kept_as.as_deref() == Some(kept[0].as_str())
                && w.message.contains("starter automations are in use")),
            "a warning names the kept file"
        );
        // The starters were saved in its place.
        let store: AutomationStore =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(store.automations, default_starter_automations());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_keeps_a_backup_of_the_previous_version() {
        let dir = auto_test_dir("backup");
        let path = dir.join("automations.json");
        let backup = dir.join(BACKUP_FILE);
        let mut list = default_starter_automations();
        save_automations_to(&path, &list).unwrap();
        assert!(!backup.exists(), "no earlier version yet");
        let first = fs::read(&path).unwrap();

        list[0].name = "Renamed".into();
        save_automations_to(&path, &list).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), first);

        // Saving the same list again keeps the useful backup.
        save_automations_to(&path, &list).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), first);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_for_07_leaves_out_picture_steps() {
        let dir = auto_test_dir("for07");
        let path = dir.join("automations.json");
        let for_07 = dir.join(FOR_07_FILE);
        let mut list = default_starter_automations();
        list[2].steps.insert(1, picture_step());
        save_automations_to(&path, &list).unwrap();

        let raw = fs::read_to_string(&for_07).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        for a in value["automations"].as_array().unwrap() {
            for step in a["steps"].as_array().unwrap() {
                let kind = step["kind"].as_str().unwrap();
                assert!(V070_KINDS.contains(&kind), "{kind}");
            }
        }
        let old: AutomationStore = serde_json::from_str(&raw).unwrap();
        assert_eq!(old.automations[0], list[0]);
        assert_eq!(old.automations[2].steps.len(), list[2].steps.len() - 1);
        assert!(old.automations[2].description.contains("Tap picture"));
        // The real file still has the picture step.
        assert_eq!(load_automations_from(&path), list);

        // Without picture steps the main file is readable by 0.7, so the copy goes away.
        list[2].steps.remove(1);
        save_automations_to(&path, &list).unwrap();
        assert!(!for_07.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pins_are_hidden_from_agents_and_shared_copies() {
        let mut list = default_starter_automations();
        list[0].steps.insert(0, AutomationStep::Unlock { pin: "4821".to_string() });
        let shown = without_pins(&list, HIDDEN_PIN);
        let json = serde_json::to_string(&shown).unwrap();
        assert!(!json.contains("4821"));
        assert_eq!(shown[0].steps[0], AutomationStep::Unlock { pin: HIDDEN_PIN.to_string() });
        // Steps without a custom PIN are unchanged.
        assert_eq!(shown[1], list[1]);
        // A hidden PIN is never typed into the phone.
        let (ok, msg) = execute_step(&[], &shown[0].steps[0]);
        assert!(!ok && msg.contains("Type it again"), "{msg}");
    }

    #[test]
    fn test_automation_roundtrip_json() {
        let starters = default_starter_automations();
        assert_eq!(starters.len(), 3);
        let store = AutomationStore {
            automations: starters,
        };
        let json = serde_json::to_string_pretty(&store).unwrap();
        let parsed: AutomationStore = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.automations.len(), 3);
        assert_eq!(parsed.automations[0].name, "Browse Website & Scroll");
    }

    /// Needs a phone or emulator and a saved picture that is NOT on its screen:
    /// `$env:MP_TEST_SERIAL="emulator-5554"; $env:MP_TEST_PICTURE_NAME="Lap"; cargo test stop_ends_a_watch -- --ignored --nocapture`.
    /// Pressing Stop (the cancel flag) must end a long watch at once.
    #[test]
    #[ignore]
    fn stop_ends_a_watch() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        let image = std::env::var("MP_TEST_PICTURE_NAME").expect("set MP_TEST_PICTURE_NAME");
        let auto = Automation {
            id: "stop-test".to_string(),
            name: "Stop test".to_string(),
            description: String::new(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            steps: vec![
                AutomationStep::WatchImage { image, timeout_secs: 120, optional: false, keep_tapping: false },
                AutomationStep::Wait { ms: 5000 },
            ],
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(2500));
            flag.store(true, Ordering::SeqCst);
            std::time::Instant::now()
        });
        let report = run_automation(&auto, &[serial], None, &cancel, |_, _, _, _| {});
        let returned = std::time::Instant::now();
        let stopped_at = stopper.join().unwrap();
        let late = returned.saturating_duration_since(stopped_at);
        println!("cancelled: {}, steps run: {}, returned {} ms after Stop, log: {:?}",
            report.cancelled, report.steps_executed, late.as_millis(),
            report.logs.iter().map(|l| (&l.step_summary, l.ok, &l.detail)).collect::<Vec<_>>());
        assert!(report.cancelled);
        assert_eq!(report.steps_executed, 1, "the Wait after it must not run");
        assert!(late < Duration::from_millis(1500), "took {late:?} to stop");
    }

    #[test]
    fn test_step_summaries() {
        let s = AutomationStep::TapPos { nx: 0.5, ny: 0.25 };
        assert_eq!(s.summary(), "Tap (50%, 25%)");
        let w = AutomationStep::Wait { ms: 1500 };
        assert_eq!(w.summary(), "Wait 1.5s");
    }

    #[test]
    fn wait_step_stops_when_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let setter = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::Relaxed);
        });
        let start = std::time::Instant::now();
        let (ok, _) = execute_step_cancellable(&[], &AutomationStep::Wait { ms: 60_000 }, &cancel);
        setter.join().unwrap();
        assert!(!ok);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn test_parse_foreground_package() {
        let oppo = "  mCurrentFocus=Window{5fdd1 u0 com.gof.global/com.unity3d.player.MyMainPlayerActivity}\n";
        assert_eq!(parse_foreground_package(oppo), Some("com.gof.global".to_string()));

        let huawei = "  mFocusedApp=AppWindowToken{23f4b1f token=Token{4ccbebe ActivityRecord{9e71937 u0 com.huawei.android.launcher/.unihome.UniHomeLauncher t1}}}\n";
        assert_eq!(
            parse_foreground_package(huawei),
            Some("com.huawei.android.launcher".to_string())
        );

        let locked = "  mCurrentFocus=null\n  mFocusedApp=null\n";
        assert_eq!(parse_foreground_package(locked), None);
    }
}

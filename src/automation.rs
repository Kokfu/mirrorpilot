//! No-code visual automation engine for multi-device workflows.
//!
//! Stores user automations as clean JSON in `%LOCALAPPDATA%\adb-mirror\automations.json`,
//! ships with beginner-friendly starter templates, and executes step-by-step across all
//! target devices concurrently with live progress reporting and instant cancellation.

use crate::{
    app_data_dir, atomic_write, check_before_overwrite, read_data_file, DataFile, broadcast_click_text, broadcast_keyevent, broadcast_launch_app,
    broadcast_open_url, broadcast_scroll, broadcast_swipe_normalized, broadcast_tap_normalized,
    broadcast_text, broadcast_unlock, broadcast_wait_text, capture_screenshot, find_adb,
    new_hidden_command, screenshot_png, BroadcastResult,
};
use crate::fastwatch::{watch_and_tap_with, WatchReport};
use crate::imagematch::{self, Picture, PictureMatch, Rgb, Search};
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
        /// Match strictness, colour check and where to look (`min_score`, `check_colour`,
        /// `region` in the JSON; each left out when not set).
        #[serde(flatten)]
        matching: PictureMatch,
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
        #[serde(flatten)]
        matching: PictureMatch,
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

    /// How a "Tap picture" or "Watch picture" step matches its picture.
    pub fn picture_match_mut(&mut self) -> Option<&mut PictureMatch> {
        match self {
            AutomationStep::TapImage { matching, .. } | AutomationStep::WatchImage { matching, .. } => {
                Some(matching)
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
                matching,
            } => {
                let name = if image.is_empty() { "(no picture chosen)" } else { image };
                let how = matching.describe();
                if *optional {
                    let how = how.map(|h| format!(" ({h})")).unwrap_or_default();
                    format!("Tap picture '{name}' if it shows within {timeout_secs}s{how}")
                } else {
                    let how = how.map(|h| format!("; {h}")).unwrap_or_default();
                    format!("Tap picture '{name}' (wait up to {timeout_secs}s{how})")
                }
            }
            AutomationStep::WatchImage {
                image,
                timeout_secs,
                optional,
                keep_tapping,
                matching,
            } => {
                let name = if image.is_empty() { "(no picture chosen)" } else { image };
                let what = if *keep_tapping { "tap it every time it shows" } else { "tap it" };
                let skip = if *optional { ", skip if not seen" } else { "" };
                let how = matching.describe().map(|h| format!("; {h}")).unwrap_or_default();
                format!("Watch for picture '{name}' and {what} (up to {timeout_secs}s{skip}{how})")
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
        DataFile::Loaded(store) => store.automations,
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
    let store = AutomationStore {
        automations: list.to_vec(),
    };
    let json = serde_json::to_string_pretty(&store).map_err(|e| e.to_string())?;
    let previous = check_before_overwrite::<AutomationStore>(path, "Automations")?;
    if let Some(prev) = previous {
        if prev != json.as_bytes() {
            atomic_write(&path.with_file_name(BACKUP_FILE), &prev)?;
        }
    }
    atomic_write(path, json.as_bytes())?;
    let for_07 = path.with_file_name(FOR_07_FILE);
    match readable_by_07(list) {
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

/// What one phone's "Tap picture" found.
#[derive(Debug, Default)]
struct PictureSeen {
    /// The score of the spot tapped; `None` when it never showed up or `cancel` was set.
    tapped: Option<f32>,
    /// The most similar spot seen in any look.
    best: Option<f32>,
    /// A spot matched but had another colour.
    wrong_colour: bool,
}

/// The colour to check for, when the step asks and the picture was saved in colour.
fn colour_to_check(picture: &Picture, matching: &PictureMatch) -> Option<[f32; 3]> {
    picture.colour.filter(|_| matching.check_colour)
}

/// Run log note for a colour check that can't be done.
const NO_COLOUR_NOTE: &str = "; colour not checked: this picture was saved without colour, cut it out again";

/// The " (best match 0.74, needs 0.80)" note for phones that didn't see the picture.
fn miss_note(best: Option<f32>, wrong_colour: bool, matching: &PictureMatch) -> String {
    imagematch::miss_hint(best, matching.threshold(), wrong_colour)
        .map(|h| format!(" ({h})"))
        .unwrap_or_default()
}

/// Looks for `picture` on one phone until `timeout_secs` pass, then taps it. A look that
/// doesn't find it at the expected size also tries a few other sizes.
fn tap_image_on(
    serial: &str,
    picture: &Picture,
    matching: &PictureMatch,
    timeout_secs: u64,
    cancel: &AtomicBool,
) -> Result<PictureSeen, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    let colour = colour_to_check(picture, matching);
    let mut seen = PictureSeen::default();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(seen);
        }
        let png = screenshot_png(serial)?;
        let search = Search {
            min_score: matching.threshold(),
            region: matching.region(),
            scales: &imagematch::SIZES,
            colour: None,
        };
        let verdict = match colour {
            Some(want) => {
                let (w, h, rgba) = imagematch::decode_png_rgba(&png)?;
                let screen = Rgb::from_rgba(w, h, &rgba);
                let search = Search { colour: Some((&screen, want)), ..search };
                imagematch::look_for(&screen.to_gray(), &picture.gray, picture.short_side, &search)
            }
            None => {
                let (screen, _) = imagematch::decode_png_gray(&png)?;
                imagematch::look_for(&screen, &picture.gray, picture.short_side, &search)
            }
        };
        if let Some(b) = verdict.best {
            seen.best = Some(seen.best.map_or(b.score, |s| s.max(b.score)));
        }
        seen.wrong_colour |= verdict.wrong_colour;
        if let Some(f) = verdict.hit {
            let out = new_hidden_command(&adb)
                .args(["-s", serial, "shell", &format!("input tap {} {}", f.x, f.y)])
                .output()
                .map_err(|e| e.to_string())?;
            return if out.status.success() {
                seen.tapped = Some(f.score);
                Ok(seen)
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            };
        }
        if std::time::Instant::now() >= deadline {
            return Ok(seen);
        }
        // Pause before the next look, in short pieces so Stop answers quickly.
        for _ in 0..4 {
            if cancel.load(Ordering::Relaxed) {
                return Ok(seen);
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn execute_tap_image(
    serials: &[String],
    image: &str,
    matching: &PictureMatch,
    timeout_secs: u64,
    optional: bool,
    cancel: &AtomicBool,
) -> (bool, String) {
    if image.trim().is_empty() {
        return (false, "No picture chosen for this step".to_string());
    }
    let picture = match imagematch::load_full_picture(image) {
        Ok(p) => p,
        Err(e) => return (false, e),
    };
    let results: Vec<Result<PictureSeen, String>> = thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let picture = &picture;
                scope.spawn(move || tap_image_on(serial, picture, matching, timeout_secs, cancel))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("crashed".to_string())))
            .collect()
    });
    let total = serials.len();
    let tapped = results.iter().filter(|r| matches!(r, Ok(s) if s.tapped.is_some())).count();
    let missed: Vec<&PictureSeen> = results.iter().filter_map(|r| r.as_ref().ok()).filter(|s| s.tapped.is_none()).collect();
    let missing = missed.len();
    let errors: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    let cancelled = cancel.load(Ordering::Relaxed);
    let ok = errors.is_empty() && (optional || missing == 0) && !cancelled;
    let mut msg = format!("Tapped '{image}' on {tapped}/{total} device(s)");
    if cancelled {
        msg.push_str("; stopped");
    } else if missing > 0 {
        let best = missed.iter().filter_map(|s| s.best).reduce(f32::max);
        let wrong_colour = missed.iter().any(|s| s.wrong_colour);
        msg.push_str(&format!(
            "; not seen on {missing}{}{}",
            if optional { " (skipped)" } else { "" },
            miss_note(best, wrong_colour, matching)
        ));
    }
    if matching.check_colour && picture.colour.is_none() {
        msg.push_str(NO_COLOUR_NOTE);
    }
    if let Some(e) = errors.first() {
        msg.push_str(&format!("; {e}"));
    }
    (ok, msg)
}

fn execute_watch_image(
    serials: &[String],
    image: &str,
    matching: &PictureMatch,
    timeout_secs: u64,
    optional: bool,
    keep_tapping: bool,
    cancel: &AtomicBool,
) -> (bool, String) {
    if image.trim().is_empty() {
        return (false, "No picture chosen for this step".to_string());
    }
    let picture = match imagematch::load_full_picture(image) {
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
                    watch_and_tap_with(serial, picture, matching, timeout, keep_tapping, cancel)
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
    let missed: Vec<&WatchReport> = results.iter().filter_map(|r| r.as_ref().ok()).filter(|r| r.taps == 0).collect();
    let missing = missed.len();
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
        let source = if r.window_looks * 2 >= r.looks { "mirror window" } else { "adb" };
        msg.push_str(&format!(" (looked every ~{} ms via {source})", r.ms_per_look()));
    }
    if missing > 0 {
        let best = missed.iter().filter(|r| r.best_score > -1.0).map(|r| r.best_score).reduce(f32::max);
        let wrong_colour = missed.iter().any(|r| r.wrong_colour);
        msg.push_str(&format!(
            "; not seen on {missing}{}{}",
            if optional { " (skipped)" } else { "" },
            miss_note(best, wrong_colour, matching)
        ));
    }
    if matching.check_colour && picture.colour.is_none() {
        msg.push_str(NO_COLOUR_NOTE);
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
            matching,
        } => execute_watch_image(serials, image, matching, *timeout_secs, *optional, *keep_tapping, cancel),
        AutomationStep::TapImage {
            image,
            timeout_secs,
            optional,
            matching,
        } => execute_tap_image(serials, image, matching, *timeout_secs, *optional, cancel),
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
            thread::sleep(Duration::from_millis(*ms));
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
            if cancel_flag.load(Ordering::Relaxed)
                && matches!(step, AutomationStep::WatchImage { .. } | AutomationStep::TapImage { .. })
            {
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

/// Finds the automation `query` names: its exact id, then its exact name (any case), then
/// the one name that contains it (any case). Refuses, naming the candidates, when the
/// query fits several automations, so a run never picks one by accident.
pub fn find_automation<'a>(list: &'a [Automation], query: &str) -> Result<&'a Automation, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Give the name or id of an automation.".to_string());
    }
    if let Some(a) = list.iter().find(|a| a.id == q) {
        return Ok(a);
    }
    let lower = q.to_lowercase();
    let quoted = |hits: &[&Automation], show_id: bool| -> String {
        hits.iter()
            .map(|a| if show_id { format!("'{}' (id {})", a.name, a.id) } else { format!("'{}'", a.name) })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let exact: Vec<&Automation> = list.iter().filter(|a| a.name.trim().to_lowercase() == lower).collect();
    match exact.as_slice() {
        [one] => return Ok(one),
        [] => {}
        several => {
            return Err(format!(
                "Several automations are called '{q}': {}. Use the id instead.",
                quoted(several, true)
            ))
        }
    }
    let partial: Vec<&Automation> = list.iter().filter(|a| a.name.to_lowercase().contains(&lower)).collect();
    match partial.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("Automation '{q}' not found.")),
        several => Err(format!(
            "'{q}' fits {} automations: {}. Use the full name.",
            several.len(),
            quoted(several, false)
        )),
    }
}

/// What makes `step` unable to run as set up, in plain words, or `None` when it's ready.
pub fn step_problem(step: &AutomationStep) -> Option<&'static str> {
    match step {
        AutomationStep::TapImage { image, .. } | AutomationStep::WatchImage { image, .. }
            if image.trim().is_empty() =>
        {
            Some("Choose a picture (or cut one out).")
        }
        AutomationStep::TapText { query, .. }
        | AutomationStep::IfTextTap { query, .. }
        | AutomationStep::WaitText { query, .. }
            if query.trim().is_empty() =>
        {
            Some("Type the text to look for.")
        }
        AutomationStep::OpenUrl { url, .. } if url.trim().is_empty() => Some("Type a web address."),
        AutomationStep::LaunchApp { package } if package.trim().is_empty() => {
            Some("Type or pick the app to open.")
        }
        AutomationStep::TypeText { text } if text.is_empty() => Some("Type the text to send."),
        _ => None,
    }
}

/// Everything that stops `automation` from running as set up, first problem first.
/// Each step's problem names its number ("Step 3: …").
pub fn problems(automation: &Automation) -> Vec<String> {
    let mut out = Vec::new();
    if automation.name.trim().is_empty() {
        out.push("Give the automation a name.".to_string());
    }
    for (i, step) in automation.steps.iter().enumerate() {
        if let Some(p) = step_problem(step) {
            out.push(format!("Step {} ({}): {p}", i + 1, step.kind_label()));
        }
    }
    out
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
            matching: PictureMatch::default(),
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
        // Loading didn't rewrite it, and saving it again gives the same JSON.
        assert_eq!(fs::read_to_string(&path).unwrap(), V070_AUTOMATIONS);
        save_automations_to(&path, &list).unwrap();
        let original: serde_json::Value = serde_json::from_str(V070_AUTOMATIONS).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, original);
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

    #[test]
    fn test_step_summaries() {
        let s = AutomationStep::TapPos { nx: 0.5, ny: 0.25 };
        assert_eq!(s.summary(), "Tap (50%, 25%)");
        let w = AutomationStep::Wait { ms: 1500 };
        assert_eq!(w.summary(), "Wait 1.5s");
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

    fn named(id: &str, name: &str) -> Automation {
        Automation {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            steps: vec![AutomationStep::Screenshot],
        }
    }

    #[test]
    fn find_automation_prefers_id_then_exact_name_then_one_partial() {
        let list = vec![
            named("a1", "Daily login"),
            named("a2", "Daily login (Copy)"),
            named("a3", "Claim rewards"),
            named("Claim", "Something else"),
        ];
        assert_eq!(find_automation(&list, "a2").unwrap().id, "a2");
        // An id wins over a name that contains the same word.
        assert_eq!(find_automation(&list, "Claim").unwrap().id, "Claim");
        // The exact name wins even though another name contains it.
        assert_eq!(find_automation(&list, "  daily LOGIN ").unwrap().id, "a1");
        assert_eq!(find_automation(&list, "rewards").unwrap().id, "a3");
        assert_eq!(find_automation(&list, "COPY").unwrap().id, "a2");
    }

    #[test]
    fn find_automation_refuses_when_unclear() {
        let list = vec![named("a1", "Daily login"), named("a2", "Daily login (Copy)"), named("a3", "Mail")];
        let err = find_automation(&list, "daily").unwrap_err();
        assert!(err.contains("'Daily login'") && err.contains("'Daily login (Copy)'"), "{err}");
        assert!(!err.contains("Mail"), "{err}");
        assert!(find_automation(&list, "nothing like it").unwrap_err().contains("not found"));
        assert!(find_automation(&list, "   ").is_err());

        let twins = vec![named("x1", "Same"), named("x2", "same")];
        let err = find_automation(&twins, "Same").unwrap_err();
        assert!(err.contains("x1") && err.contains("x2"), "{err}");
        assert_eq!(find_automation(&twins, "x2").unwrap().id, "x2");
    }

    #[test]
    fn problems_name_the_steps_that_cannot_run() {
        let mut a = named("a", "Ready");
        a.steps = vec![
            AutomationStep::TapText { query: "OK".into(), exact: false },
            AutomationStep::Wait { ms: 100 },
        ];
        assert!(problems(&a).is_empty());

        a.name = "  ".into();
        a.steps = vec![
            AutomationStep::Wait { ms: 100 },
            AutomationStep::TapImage { image: String::new(), timeout_secs: 10, optional: false, matching: PictureMatch::default() },
            AutomationStep::WatchImage { image: " ".into(), timeout_secs: 60, optional: true, keep_tapping: false, matching: PictureMatch::default() },
            AutomationStep::IfTextTap { query: String::new(), exact: false },
            AutomationStep::WaitText { query: " ".into(), timeout_secs: 12 },
            AutomationStep::OpenUrl { url: String::new(), browser: "chrome".into() },
        ];
        let p = problems(&a);
        assert_eq!(p.len(), 6, "{p:?}");
        assert!(p[0].contains("name"), "{p:?}");
        assert!(p[1].starts_with("Step 2 (Tap Picture)") && p[1].contains("picture"), "{p:?}");
        assert!(p[2].starts_with("Step 3"), "{p:?}");
        assert!(p[3].starts_with("Step 4") && p[3].contains("text"), "{p:?}");
        assert!(p[5].starts_with("Step 6") && p[5].contains("web address"), "{p:?}");
        assert_eq!(step_problem(&a.steps[0]), None);
        for starter in default_starter_automations() {
            assert!(problems(&starter).is_empty(), "{}", starter.name);
        }
    }

    #[test]
    fn picture_steps_read_and_save_as_before_unless_matching_is_set() {
        // As 0.8 wrote them: no matching fields.
        let tap = r#"{"kind":"tap_image","image":"ok","timeout_secs":10,"optional":false}"#;
        let watch = r#"{"kind":"watch_image","image":"coin","timeout_secs":60,"optional":true,"keep_tapping":true}"#;
        for json in [tap, watch] {
            let mut step: AutomationStep = serde_json::from_str(json).unwrap();
            assert_eq!(step.picture_match_mut().cloned(), Some(PictureMatch::default()));
            assert_eq!(serde_json::to_string(&step).unwrap(), json, "saved exactly as before");
        }
        let plain: AutomationStep = serde_json::from_str(tap).unwrap();
        assert_eq!(plain.summary(), "Tap picture 'ok' (wait up to 10s)");

        // Strict, colour check, bottom half: saved, read back, and said in the summary.
        let mut step: AutomationStep = serde_json::from_str(tap).unwrap();
        *step.picture_match_mut().unwrap() = PictureMatch {
            min_score: Some(0.9),
            check_colour: true,
            region: Some([0.0, 0.5, 1.0, 1.0]),
        };
        let json = serde_json::to_string(&step).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"tap_image","image":"ok","timeout_secs":10,"optional":false,"min_score":0.9,"check_colour":true,"region":[0.0,0.5,1.0,1.0]}"#
        );
        assert_eq!(serde_json::from_str::<AutomationStep>(&json).unwrap(), step);
        assert_eq!(
            step.summary(),
            "Tap picture 'ok' (wait up to 10s; strict match, checks colour, looks in the bottom half)"
        );
        let watch: AutomationStep = serde_json::from_str(
            r#"{"kind":"watch_image","image":"coin","min_score":0.7,"region":[0.1,0.2,0.3,0.4]}"#,
        )
        .unwrap();
        assert_eq!(
            watch.summary(),
            "Watch for picture 'coin' and tap it (up to 60s; loose match, looks near where it was cut out)"
        );
        // Only one field set: only that one is written.
        let mut only = plain.clone();
        only.picture_match_mut().unwrap().check_colour = true;
        assert!(serde_json::to_string(&only).unwrap().ends_with(r#""optional":false,"check_colour":true}"#));
    }
}

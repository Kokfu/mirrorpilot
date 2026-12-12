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
    new_hidden_command, BroadcastResult,
};
use crate::display::DisplayTarget;
use crate::fastwatch::{watch_and_tap_with, WatchReport};
use crate::imagematch::{self, Gray, Picture, PictureMatch, Search};
pub use crate::ocr::OcrMode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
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
        /// Also read the text from a screenshot when the UI tree doesn't have it (`ocr` in the
        /// JSON, left out for `never`, which is what steps saved before it existed do).
        #[serde(default, skip_serializing_if = "OcrMode::is_never")]
        ocr: OcrMode,
    },
    IfTextTap {
        /// Optional popup/banner button: taps if visible on screen, skips cleanly if absent
        query: String,
        #[serde(default)]
        exact: bool,
        /// Also read the text from a screenshot when the UI tree doesn't have it (`ocr` in the
        /// JSON, left out for `never`, which is what steps saved before it existed do).
        #[serde(default, skip_serializing_if = "OcrMode::is_never")]
        ocr: OcrMode,
    },
    WaitText {
        query: String,
        #[serde(default = "default_wait_timeout")]
        timeout_secs: u64,
        /// Also read the text from a screenshot when the UI tree doesn't have it (`ocr` in the
        /// JSON, left out for `never`, which is what steps saved before it existed do).
        #[serde(default, skip_serializing_if = "OcrMode::is_never")]
        ocr: OcrMode,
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
    /// Starts an If block: the steps up to its Else (or End if) run only on the phones
    /// where the saved picture shows within `wait_secs`.
    IfImage {
        image: String,
        #[serde(default = "default_if_wait")]
        wait_secs: u64,
    },
    /// Starts an If block that checks for text on screen, like [`AutomationStep::IfImage`].
    IfText {
        query: String,
        #[serde(default)]
        exact: bool,
        #[serde(default = "default_if_wait")]
        wait_secs: u64,
        /// Also read the text from a screenshot when the UI tree doesn't have it (`ocr` in the
        /// JSON, left out for `never`, which is what steps saved before it existed do).
        #[serde(default, skip_serializing_if = "OcrMode::is_never")]
        ocr: OcrMode,
    },
    /// The steps after it run on the phones that reached the If but where it didn't hold.
    Else,
    /// Ends an If block: every phone that reached the If carries on.
    EndIf,
    /// Waits until a saved picture is no longer on screen.
    WaitImageGone {
        image: String,
        #[serde(default = "default_image_wait")]
        timeout_secs: u64,
        /// Count it as fine instead of failed when the picture is still there at the end.
        #[serde(default)]
        optional: bool,
    },
}

/// One step of an automation and whether it's turned on. In the JSON it is the step's own
/// fields plus `"enabled": false` when turned off (left out while on, so files with every
/// step on save exactly as before). It derefs to its [`AutomationStep`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Step {
    #[serde(flatten)]
    pub action: AutomationStep,
    /// Off: the step stays in the automation but runs skip it, and say so in the run log.
    /// Turning off an If leaves out its whole block. Else and End if follow their If and
    /// ignore this.
    #[serde(default = "step_on", skip_serializing_if = "is_step_on")]
    pub enabled: bool,
}

fn step_on() -> bool {
    true
}

fn is_step_on(enabled: &bool) -> bool {
    *enabled
}

impl Step {
    /// A list of steps, all turned on.
    pub fn list(steps: Vec<AutomationStep>) -> Vec<Step> {
        steps.into_iter().map(Step::from).collect()
    }

    /// True when this step itself is turned off (Else and End if never are).
    pub fn is_off(&self) -> bool {
        !self.enabled && !matches!(self.action, AutomationStep::Else | AutomationStep::EndIf)
    }
}

impl From<AutomationStep> for Step {
    fn from(action: AutomationStep) -> Self {
        Step {
            action,
            enabled: true,
        }
    }
}

impl std::ops::Deref for Step {
    type Target = AutomationStep;
    fn deref(&self) -> &AutomationStep {
        &self.action
    }
}

impl std::ops::DerefMut for Step {
    fn deref_mut(&mut self) -> &mut AutomationStep {
        &mut self.action
    }
}

impl AsRef<AutomationStep> for Step {
    fn as_ref(&self) -> &AutomationStep {
        &self.action
    }
}

impl AsRef<AutomationStep> for AutomationStep {
    fn as_ref(&self) -> &AutomationStep {
        self
    }
}

impl PartialEq<AutomationStep> for Step {
    fn eq(&self, other: &AutomationStep) -> bool {
        self.action == *other
    }
}

fn default_if_wait() -> u64 {
    3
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
            AutomationStep::Unlock { .. } => "Unlock",
            AutomationStep::OpenUrl { .. } => "Website",
            AutomationStep::LaunchApp { .. } => "App or game",
            AutomationStep::TapText { .. } => "Tap text",
            AutomationStep::IfTextTap { .. } => "Tap if shown",
            AutomationStep::WaitText { .. } => "Wait for text",
            AutomationStep::Scroll { .. } => "Scroll",
            AutomationStep::TapPos { .. } => "Tap screen",
            AutomationStep::SwipePos { .. } => "Swipe screen",
            AutomationStep::TypeText { .. } => "Type",
            AutomationStep::PressKey { .. } => "Key",
            AutomationStep::Wait { .. } => "Wait",
            AutomationStep::Screenshot => "Screenshot",
            AutomationStep::TapImage { .. } => "Tap picture",
            AutomationStep::WatchImage { .. } => "Watch picture",
            AutomationStep::IfImage { .. } => "If picture shown",
            AutomationStep::IfText { .. } => "If text shown",
            AutomationStep::Else => "Else",
            AutomationStep::EndIf => "End if",
            AutomationStep::WaitImageGone { .. } => "Wait until picture gone",
        }
    }

    /// The saved picture a picture step ("Tap picture", "If picture shown", …) looks for.
    pub fn picture_mut(&mut self) -> Option<&mut String> {
        match self {
            AutomationStep::TapImage { image, .. } | AutomationStep::WatchImage { image, .. } => {
                Some(image)
            }
            AutomationStep::IfImage { image, .. } | AutomationStep::WaitImageGone { image, .. } => {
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

    /// The saved picture a picture step looks for, read-only.
    pub fn picture(&self) -> Option<&str> {
        match self {
            AutomationStep::TapImage { image, .. }
            | AutomationStep::WatchImage { image, .. }
            | AutomationStep::IfImage { image, .. }
            | AutomationStep::WaitImageGone { image, .. } => Some(image),
            _ => None,
        }
    }

    /// True for the steps that start an If block.
    pub fn starts_block(&self) -> bool {
        matches!(self, AutomationStep::IfImage { .. } | AutomationStep::IfText { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            AutomationStep::Unlock { pin } => {
                if pin.trim().is_empty() {
                    "Unlock (using each phone's saved Note/PIN)".to_string()
                } else {
                    "Unlock (custom PIN)".to_string()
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
            AutomationStep::TapText { query, ocr, .. } => format!("Tap '{query}'{}", ocr_note(*ocr)),
            AutomationStep::IfTextTap { query, ocr, .. } => format!("Tap '{query}' if shown{}", ocr_note(*ocr)),
            AutomationStep::WaitText {
                query,
                timeout_secs,
                ocr,
            } => format!("Wait for '{query}' (max {timeout_secs}s){}", ocr_note(*ocr)),
            AutomationStep::Scroll { direction } => match direction.as_str() {
                "up" => "Scroll down (feed)".to_string(),
                "down" => "Scroll up (feed)".to_string(),
                "left" => "Next page (→)".to_string(),
                "right" => "Previous page (←)".to_string(),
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
            AutomationStep::Screenshot => "Screenshot on every phone".to_string(),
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
            AutomationStep::IfImage { image, wait_secs } => {
                let name = if image.is_empty() { "(no picture chosen)" } else { image };
                format!("If picture '{name}' shows (look up to {wait_secs}s)")
            }
            AutomationStep::IfText { query, exact, wait_secs, ocr } => {
                let exact = if *exact { " exactly" } else { "" };
                format!("If text '{query}' shows{exact} (look up to {wait_secs}s){}", ocr_note(*ocr))
            }
            AutomationStep::Else => "Else (phones where it didn't show)".to_string(),
            AutomationStep::EndIf => "End if".to_string(),
            AutomationStep::WaitImageGone {
                image,
                timeout_secs,
                optional,
            } => {
                let name = if image.is_empty() { "(no picture chosen)" } else { image };
                let skip = if *optional { ", fine if it stays" } else { "" };
                format!("Wait until picture '{name}' is gone (max {timeout_secs}s{skip})")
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
    /// Which screen the steps act on when a phone's mirror shows a second screen: whatever
    /// the mirror shows (the default), the phone's own screen, or the second screen.
    #[serde(default, skip_serializing_if = "DisplayTarget::is_auto")]
    pub display: DisplayTarget,
    pub steps: Vec<Step>,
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

/// Said after a text step's summary when it also reads screenshots.
fn ocr_note(mode: OcrMode) -> &'static str {
    match mode {
        OcrMode::Never => "",
        OcrMode::Auto => " · screenshot text: Auto",
        OcrMode::Always => " · screenshot text: Always",
    }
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
            display: DisplayTarget::Auto,
            steps: Step::list(vec![
                AutomationStep::Unlock { pin: String::new() },
                AutomationStep::OpenUrl {
                    url: "https://en.m.wikipedia.org/wiki/Rust_(programming_language)".to_string(),
                    browser: "chrome".to_string(),
                },
                AutomationStep::WaitText {
                    query: "Rust".to_string(),
                    timeout_secs: 15,
                    ocr: OcrMode::Auto,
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
            ]),
        },
        Automation {
            id: "template-open-chrome-search".to_string(),
            name: "Open Google & Screenshot".to_string(),
            description: "Wakes & unlocks phones, opens Google in Chrome, pauses, and captures screenshots.".to_string(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            display: DisplayTarget::Auto,
            steps: Step::list(vec![
                AutomationStep::Unlock { pin: String::new() },
                AutomationStep::OpenUrl {
                    url: "https://www.google.com".to_string(),
                    browser: "chrome".to_string(),
                },
                AutomationStep::Wait { ms: 2500 },
                AutomationStep::Screenshot,
            ]),
        },
        Automation {
            id: "template-home-reset".to_string(),
            name: "Clean Return Home".to_string(),
            description: "Wakes & unlocks phones, returns to Home screen, and flips cleanly to Page 2 and back.".to_string(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            display: DisplayTarget::Auto,
            steps: Step::list(vec![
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
            ]),
        },
    ]
}

/// Copy of `automations.json` as it was before the last save that changed it.
pub const BACKUP_FILE: &str = "automations.backup.json";
/// Copy that MirrorPilot/ADB Mirror 0.7 can read, written only while an automation uses a
/// step 0.7 doesn't know ("Tap picture", "If picture shown", …); those steps (and whole
/// If blocks) are left out of it.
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
            if let AutomationStep::Unlock { pin } = &mut step.action {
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
        matches!(&s.action, AutomationStep::Unlock { pin } if !pin.is_empty() && !pin.starts_with("dpapi:"))
    })
}

/// The list with custom Unlock PINs replaced by `replacement`: for showing automations
/// to AI agents and scripts, or copying one to share.
pub fn without_pins(list: &[Automation], replacement: &str) -> Vec<Automation> {
    map_pins(list, |_| replacement.to_string())
}

/// True for steps that version 0.7 can't read (one such step makes 0.7 discard the file).
fn unknown_to_07(step: &AutomationStep) -> bool {
    !matches!(
        step,
        AutomationStep::Unlock { .. }
            | AutomationStep::OpenUrl { .. }
            | AutomationStep::LaunchApp { .. }
            | AutomationStep::TapText { .. }
            | AutomationStep::IfTextTap { .. }
            | AutomationStep::WaitText { .. }
            | AutomationStep::Scroll { .. }
            | AutomationStep::TapPos { .. }
            | AutomationStep::SwipePos { .. }
            | AutomationStep::TypeText { .. }
            | AutomationStep::PressKey { .. }
            | AutomationStep::Wait { .. }
            | AutomationStep::Screenshot
    )
}

/// The list without steps 0.7 can't read, or `None` when the list needs no changes.
/// A whole If block (from the If to its End if) is left out, steps inside it too: 0.7
/// would otherwise run both the If and the Else steps on every phone.
fn readable_by_07(list: &[Automation]) -> Option<Vec<Automation>> {
    // 0.7 doesn't know that a step can be turned off: it would run it.
    if !list
        .iter()
        .any(|a| a.steps.iter().any(|s| unknown_to_07(s) || s.is_off()))
    {
        return None;
    }
    Some(
        list.iter()
            .map(|a| {
                let mut a = a.clone();
                let (mut pictures, mut in_blocks, mut depth, mut off) =
                    (0usize, 0usize, 0usize, 0usize);
                a.steps = std::mem::take(&mut a.steps)
                    .into_iter()
                    .filter(|s| {
                        if s.starts_block() || depth > 0 {
                            if s.starts_block() {
                                depth += 1;
                            } else if *s == AutomationStep::EndIf {
                                depth -= 1;
                            }
                            in_blocks += 1;
                            false
                        } else if matches!(s.action, AutomationStep::Else | AutomationStep::EndIf) {
                            in_blocks += 1;
                            false
                        } else if unknown_to_07(s) {
                            pictures += 1;
                            false
                        } else if s.is_off() {
                            off += 1;
                            false
                        } else {
                            true
                        }
                    })
                    .collect();
                let removed = pictures + in_blocks + off;
                if removed > 0 {
                    let mut what: Vec<&str> = Vec::new();
                    if pictures > 0 {
                        what.push("picture steps");
                    }
                    if in_blocks > 0 {
                        what.push("If blocks");
                    }
                    if off > 0 {
                        what.push("steps turned off");
                    }
                    let what = what.join(" and ");
                    let note = format!("[{removed} step(s) left out for version 0.7: {what}]");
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
    let target = crate::display::target(serial)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    let colour = colour_to_check(picture, matching);
    let mut seen = PictureSeen::default();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(seen);
        }
        let shot = crate::screenshot_with(&adb, serial)?;
        let search = Search {
            min_score: matching.threshold(),
            region: matching.region(),
            scales: &imagematch::SIZES,
            colour: None,
        };
        let verdict = match colour {
            Some(want) => {
                let screen = shot.rgb()?;
                let search = Search { colour: Some((&screen, want)), ..search };
                imagematch::look_for(&screen.to_gray(), &picture.gray, picture.short_side, &search)
            }
            None => {
                let screen = shot.gray()?;
                imagematch::look_for(&screen, &picture.gray, picture.short_side, &search)
            }
        };
        if let Some(b) = verdict.best {
            seen.best = Some(seen.best.map_or(b.score, |s| s.max(b.score)));
        }
        seen.wrong_colour |= verdict.wrong_colour;
        if let Some(f) = verdict.hit {
            let out = new_hidden_command(&adb)
                .args([
                    "-s",
                    serial,
                    "shell",
                    &target.input(&format!("tap {} {}", f.x, f.y)),
                ])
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
        let source = match r.adb_reason {
            Some(why) if r.window_looks * 2 < r.looks => format!("adb: {why}"),
            _ => "mirror window".to_string(),
        };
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

/// Sleeps `ms`, checking `cancel` every 100 ms. True when Stop was pressed.
fn pause_unless_stopped(ms: u64, cancel: &AtomicBool) -> bool {
    let mut left = ms;
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let chunk = left.min(100);
        thread::sleep(Duration::from_millis(chunk));
        left -= chunk;
    }
    cancel.load(Ordering::Relaxed)
}

/// Runs `cmd` and returns its output, or `Ok(None)` (ending the command) as soon as Stop is
/// pressed; it checks every 50 ms, so a slow screenshot doesn't hold Stop up.
fn output_unless_stopped(mut cmd: Command, cancel: &AtomicBool) -> Result<Option<Output>, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Read on the side so a big output never fills the pipe while this waits.
    let mut stdout = child.stdout.take();
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = reader.join().unwrap_or_default();
                return Ok(Some(Output { status, stdout, stderr: Vec::new() }));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                return Err(e.to_string());
            }
        }
    }
}

/// Runs `look` on every phone at once and collects the answers in the same order.
fn on_each_phone<L>(serials: &[String], look: L) -> Vec<Result<bool, String>>
where
    L: Fn(&str) -> Result<bool, String> + Sync,
{
    thread::scope(|scope| {
        let look = &look;
        let handles: Vec<_> = serials.iter().map(|s| scope.spawn(move || look(s))).collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("crashed".to_string())))
            .collect()
    })
}

/// Looks at one phone's screen until `picture` shows (`want_shown`) or is gone (not
/// `want_shown`), for up to `secs` seconds; at least one look. Ok(true) when that happened
/// in time, Ok(false) when it didn't or Stop was pressed, Err when no look worked at all.
fn wait_for_picture_on(
    serial: &str,
    picture: &Gray,
    from_short_side: Option<u32>,
    secs: u64,
    want_shown: bool,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let second = crate::display::target(serial)?.second;
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    let mut looked = false;
    let mut last_err = String::new();
    loop {
        // Raw pixels over USB, a PNG over Wi-Fi; a phone whose raw screenshot can't be read
        // gets PNGs from the next look on.
        let format = crate::ShotFormat::for_serial(serial);
        let mut cmd = new_hidden_command(&adb);
        cmd.args(["-s", serial, "exec-out"]).args(format.screencap_args());
        let screen = match second {
            // A second screen: copied from its mirror window (quick, nothing to stop).
            Some(s) => crate::display::second_screen_png(serial, s)
                .and_then(|png| imagematch::decode_png_gray(&png))
                .map(|(g, _)| g),
            None => match output_unless_stopped(cmd, cancel) {
                Ok(None) => return Ok(false),
                Ok(Some(out)) => {
                    crate::Screenshot::from_output(format, out, serial).and_then(|s| s.gray())
                }
                Err(e) => Err(e),
            },
        };
        match screen {
            Ok(screen) => {
                looked = true;
                let shown = imagematch::find(&screen, picture, from_short_side)
                    .is_some_and(|f| f.score >= imagematch::MATCH_THRESHOLD);
                if shown == want_shown {
                    return Ok(true);
                }
            }
            Err(e) => last_err = e,
        }
        if std::time::Instant::now() >= deadline {
            return if looked { Ok(false) } else { Err(last_err) };
        }
        if pause_unless_stopped(400, cancel) {
            return Ok(false);
        }
    }
}

/// Looks for `query` in one phone's screen text (its UI tree, and a screenshot when `ocr` says
/// to) for up to `secs` seconds.
/// Ok(true) when it showed, Ok(false) when it didn't or Stop was pressed, Err when no look worked.
fn wait_for_text_on(
    adb: &Path,
    serial: &str,
    query: &str,
    exact: bool,
    secs: u64,
    ocr: OcrMode,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let target = crate::display::target(serial)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    let mut looked = false;
    let mut last_err = String::new();
    for look in 0u32.. {
        let mut cmd = new_hidden_command(adb);
        cmd.args(["-s", serial, "shell", &crate::ui_dump_command_for(&target)]);
        let tree = match output_unless_stopped(cmd, cancel) {
            Ok(None) => return Ok(false),
            Ok(Some(out)) => match crate::ui_xml_from(&target, &out.stdout) {
                Ok(xml) => Ok(xml),
                Err(e) if target.second_open => Err(e),
                Err(_) => Err("couldn't read the screen's text (is the phone unlocked?)".to_string()),
            },
            Err(e) => Err(e),
        };
        // A screenshot only every other look, so a long wait doesn't keep a CPU core busy
        // reading text that isn't there yet.
        let mode = if look % 2 == 0 { ocr } else { OcrMode::Never };
        match crate::found_or_screenshot(adb, serial, &target, query, exact, mode, tree) {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => looked = true,
            Err(e) => last_err = e,
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        if std::time::Instant::now() >= deadline {
            return if looked { Ok(false) } else { Err(last_err) };
        }
        if pause_unless_stopped(400, cancel) {
            return Ok(false);
        }
    }
    Ok(false)
}

/// Whether an If step holds on each of `serials` (same order); `Err` = couldn't check that phone.
fn check_on_phones(serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> Vec<Result<bool, String>> {
    let all = |e: String| serials.iter().map(|_| Err(e.clone())).collect();
    match step {
        AutomationStep::IfImage { image, wait_secs } => {
            if image.trim().is_empty() {
                return all("No picture chosen for this step".to_string());
            }
            let (picture, short_side) = match imagematch::load_picture(image) {
                Ok(p) => p,
                Err(e) => return all(e),
            };
            on_each_phone(serials, |serial| {
                wait_for_picture_on(serial, &picture, short_side, *wait_secs, true, cancel)
            })
        }
        AutomationStep::IfText { query, exact, wait_secs, ocr } => {
            let q = query.trim();
            if q.is_empty() {
                return all("No text to look for in this step".to_string());
            }
            let Some(adb) = find_adb() else {
                return all("adb not found".to_string());
            };
            on_each_phone(serials, |serial| wait_for_text_on(&adb, serial, q, *exact, *wait_secs, *ocr, cancel))
        }
        _ => all("This step isn't an If".to_string()),
    }
}

fn execute_wait_image_gone(
    serials: &[String],
    image: &str,
    timeout_secs: u64,
    optional: bool,
    cancel: &AtomicBool,
) -> (bool, String) {
    if image.trim().is_empty() {
        return (false, "No picture chosen for this step".to_string());
    }
    let (picture, short_side) = match imagematch::load_picture(image) {
        Ok(p) => p,
        Err(e) => return (false, e),
    };
    let results = on_each_phone(serials, |serial| {
        wait_for_picture_on(serial, &picture, short_side, timeout_secs, false, cancel)
    });
    let total = serials.len();
    let gone = results.iter().filter(|r| matches!(r, Ok(true))).count();
    let still = results.iter().filter(|r| matches!(r, Ok(false))).count();
    let errors: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    let cancelled = cancel.load(Ordering::Relaxed);
    let ok = errors.is_empty() && (optional || still == 0) && !cancelled;
    let mut msg = format!("'{image}' gone on {gone}/{total} device(s)");
    if cancelled {
        msg.push_str("; stopped");
    } else if still > 0 {
        msg.push_str(&format!(
            "; still there on {still}{}",
            if optional { " (counted as fine)" } else { "" }
        ));
    }
    if let Some(e) = errors.first() {
        msg.push_str(&format!("; {e}"));
    }
    (ok, msg)
}

/// Logged for a step that no phone reached because of an If.
pub const SKIPPED_NO_PHONE: &str = "skipped: condition not met on any phone";

/// What a run asks of the phones. [`run_automation`] uses the real phones; tests use a fake.
pub(crate) trait StepExecutor {
    /// Runs an ordinary step (not If, Else or End if) on `serials`.
    fn run_step(&mut self, serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> (bool, String);
    /// Whether an If step holds on each of `serials`, in the same order.
    /// `Err` means that phone couldn't be checked.
    fn check(&mut self, serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> Vec<Result<bool, String>>;
}

/// The connected phones, through adb.
struct Phones;

impl StepExecutor for Phones {
    fn run_step(&mut self, serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> (bool, String) {
        execute_step_cancellable(serials, step, cancel)
    }

    fn check(&mut self, serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> Vec<Result<bool, String>> {
        check_on_phones(serials, step, cancel)
    }
}

/// An If block the run is inside.
struct OpenBlock {
    /// Phones that reached the If.
    entered: Vec<String>,
    /// Phones where it held: they run the steps up to Else.
    held: Vec<String>,
    /// Phones that couldn't be checked: they skip both parts of the block.
    unchecked: Vec<String>,
}

impl OpenBlock {
    /// Phones that run the steps after Else.
    fn otherwise(&self) -> Vec<String> {
        self.entered
            .iter()
            .filter(|s| !self.held.contains(s) && !self.unchecked.contains(s))
            .cloned()
            .collect()
    }
}

/// Checks an If step on the `active` phones and opens its block; also gives the step's log.
fn open_block<E: StepExecutor>(
    exec: &mut E,
    active: &[String],
    step: &AutomationStep,
    cancel: &AtomicBool,
) -> (OpenBlock, bool, String) {
    let mut block = OpenBlock { entered: active.to_vec(), held: Vec::new(), unchecked: Vec::new() };
    if active.is_empty() {
        return (block, true, SKIPPED_NO_PHONE.to_string());
    }
    let results = exec.check(active, step, cancel);
    let mut errors = Vec::new();
    for (i, serial) in active.iter().enumerate() {
        match results.get(i) {
            Some(Ok(true)) => block.held.push(serial.clone()),
            Some(Ok(false)) => {}
            Some(Err(e)) => {
                block.unchecked.push(serial.clone());
                errors.push(format!("{serial}: {e}"));
            }
            None => {
                block.unchecked.push(serial.clone());
                errors.push(format!("{serial}: no answer"));
            }
        }
    }
    let total = active.len();
    let mut detail = match block.held.len() {
        0 => format!("Not shown on any of {total} phone(s)"),
        n if n == total => format!("Shown on all {total} phone(s)"),
        n => format!("Shown on {n}/{total} phone(s): {}", block.held.join(", ")),
    };
    if cancel.load(Ordering::Relaxed) {
        detail.push_str("; stopped");
    }
    if !errors.is_empty() {
        detail.push_str(&format!(
            "; couldn't check {} (skips this If and its Else)",
            errors.join("; ")
        ));
    }
    (block, errors.is_empty(), detail)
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
        AutomationStep::TapText { query, exact, ocr } => {
            summarize_broadcast(broadcast_click_text(serials, query, *exact, *ocr))
        }
        AutomationStep::IfTextTap { query, exact, ocr } => match broadcast_click_text(serials, query, *exact, *ocr) {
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
            ocr,
        } => summarize_broadcast(broadcast_wait_text(serials, query, false, *timeout_secs, *ocr)),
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
        AutomationStep::WaitImageGone {
            image,
            timeout_secs,
            optional,
        } => execute_wait_image_gone(serials, image, *timeout_secs, *optional, cancel),
        // On its own (outside a run) an If only reports where it holds.
        AutomationStep::IfImage { .. } | AutomationStep::IfText { .. } => {
            let (_, ok, detail) = open_block(&mut Phones, serials, step, cancel);
            (ok, detail)
        }
        AutomationStep::Else | AutomationStep::EndIf => {
            (true, "Marks part of an If block; nothing to do on its own".to_string())
        }
    }
}

pub fn run_automation<F>(
    automation: &Automation,
    serials: &[String],
    repeat_override: Option<u32>,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: F,
) -> RunReport
where
    F: FnMut(u32, usize, &str, Option<&StepExecutionReport>),
{
    // Steps act on the automation's chosen screen while it runs (see `display`).
    let _display = crate::display::choose(Some(serials), automation.display);
    let report = run_automation_with(&mut Phones, automation, serials, repeat_override, cancel_flag, on_progress);
    // The text recognition engine holds tens of MiB; it's made again when next needed.
    crate::ocr::release();
    report
}

/// Runs the steps in `part` of `automation` once (the editor's "Run this step" and "Run from
/// here"); see [`part_to_run`]. Starting inside an If block runs as if the If had held on
/// every phone: its Else part, if any, is then skipped. Step numbers in the report are the
/// automation's own.
pub fn run_automation_part<F>(
    automation: &Automation,
    serials: &[String],
    part: std::ops::Range<usize>,
    cancel_flag: &Arc<AtomicBool>,
    on_progress: F,
) -> RunReport
where
    F: FnMut(u32, usize, &str, Option<&StepExecutionReport>),
{
    // Same screen choice as a whole run (see `run_automation`).
    let _display = crate::display::choose(Some(serials), automation.display);
    let report = run_part_with(
        &mut Phones,
        automation,
        serials,
        part,
        1,
        cancel_flag,
        on_progress,
    );
    crate::ocr::release();
    report
}

/// The steps "Run this step" runs for step `idx`: the step, or for an If its whole block up
/// to and with its End if.
pub fn part_to_run(steps: &[Step], idx: usize) -> std::ops::Range<usize> {
    let end = match steps.get(idx) {
        Some(s) if s.starts_block() => block_end(steps, idx).unwrap_or(idx),
        _ => idx,
    };
    idx..(end + 1).min(steps.len())
}

/// Where the If at `start` ends: the index of its End if.
fn block_end<S: AsRef<AutomationStep>>(steps: &[S], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, s) in steps.iter().enumerate().skip(start) {
        match s.as_ref() {
            a if a.starts_block() => depth += 1,
            AutomationStep::EndIf => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Which steps a run leaves out: the ones turned off, and every step of an If block whose
/// If is turned off (up to and with its End if).
pub fn steps_off(steps: &[Step]) -> Vec<bool> {
    // For each If not ended yet: whether it, or an If around it, is off.
    let mut open: Vec<bool> = Vec::new();
    steps
        .iter()
        .map(|s| {
            let inside_off = open.last().copied().unwrap_or(false);
            match &s.action {
                a if a.starts_block() => {
                    let off = inside_off || s.is_off();
                    open.push(off);
                    off
                }
                AutomationStep::Else => inside_off,
                AutomationStep::EndIf => {
                    open.pop();
                    inside_off
                }
                _ => inside_off || s.is_off(),
            }
        })
        .collect()
}

/// Logged for a step that is turned off.
pub const SKIPPED_OFF: &str = "Turned off: skipped";
/// Logged for an If that is turned off.
pub const SKIPPED_OFF_BLOCK: &str = "Turned off: skipped, with the steps up to its End if";

/// The If blocks open at step `start`, as a run that starts there sees them: each If held on
/// every phone (an empty set when `start` is after its Else, so its Else part runs).
fn blocks_open_at(steps: &[Step], start: usize, serials: &[String]) -> Vec<OpenBlock> {
    // For each If not ended yet: whether its Else has passed.
    let mut open: Vec<bool> = Vec::new();
    for s in steps.iter().take(start) {
        match &s.action {
            a if a.starts_block() => open.push(false),
            AutomationStep::Else => {
                if let Some(in_else) = open.last_mut() {
                    *in_else = true;
                }
            }
            AutomationStep::EndIf => {
                open.pop();
            }
            _ => {}
        }
    }
    open.into_iter()
        .map(|in_else| OpenBlock {
            entered: serials.to_vec(),
            held: if in_else {
                Vec::new()
            } else {
                serials.to_vec()
            },
            unchecked: Vec::new(),
        })
        .collect()
}

/// Runs `automation` through `exec`. Every step runs on all the phones still active at that
/// point: an If narrows them to the phones where it held, Else switches to the rest of the
/// phones that reached the If, End if brings them all back. Each round starts afresh.
/// An automation whose If / Else / End if steps don't match runs nothing.
pub(crate) fn run_automation_with<E, F>(
    exec: &mut E,
    automation: &Automation,
    serials: &[String],
    repeat_override: Option<u32>,
    cancel_flag: &AtomicBool,
    on_progress: F,
) -> RunReport
where
    E: StepExecutor,
    F: FnMut(u32, usize, &str, Option<&StepExecutionReport>),
{
    let rounds = repeat_override.unwrap_or(automation.repeat).max(1);
    run_part_with(
        exec,
        automation,
        serials,
        0..automation.steps.len(),
        rounds,
        cancel_flag,
        on_progress,
    )
}

/// Runs steps `part` of `automation` through `exec`, `rounds` times; see
/// [`run_automation_with`] and [`run_automation_part`].
fn run_part_with<E, F>(
    exec: &mut E,
    automation: &Automation,
    serials: &[String],
    part: std::ops::Range<usize>,
    rounds: u32,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> RunReport
where
    E: StepExecutor,
    F: FnMut(u32, usize, &str, Option<&StepExecutionReport>),
{
    let total_loops = rounds.max(1);
    let mut logs = Vec::new();
    let mut cancelled = false;
    let mut skipped_off = 0usize;
    let end = part.end.min(automation.steps.len());
    let start = part.start.min(end);
    let off = steps_off(&automation.steps);

    if let Some((i, problem)) = block_problems(&automation.steps).into_iter().next() {
        let summary = automation.steps[i].summary();
        let report = StepExecutionReport {
            loop_index: 1,
            step_index: i,
            step_summary: summary.clone(),
            ok: false,
            detail: format!("Nothing was run. Step {}: {problem}", i + 1),
        };
        on_progress(1, i, &summary, Some(&report));
        logs.push(report);
        return RunReport {
            automation_name: automation.name.clone(),
            completed: false,
            cancelled: false,
            steps_executed: 0,
            logs,
        };
    }

    'outer: for loop_idx in 1..=total_loops {
        // Each round starts on every phone, outside any If (or inside the Ifs around `start`).
        let mut active: Vec<String> = serials.to_vec();
        let mut blocks: Vec<OpenBlock> = blocks_open_at(&automation.steps, start, serials);
        let mut step_idx = start;
        while step_idx < end {
            let step = &automation.steps[step_idx];
            if cancel_flag.load(Ordering::Relaxed) {
                cancelled = true;
                break 'outer;
            }
            let summary = step.summary();
            // A step turned off is only noted. Else and End if still do their part, for a
            // run that starts inside a block that is turned off.
            if off[step_idx] && !matches!(step.action, AutomationStep::Else | AutomationStep::EndIf)
            {
                let (detail, next) = match block_end(&automation.steps, step_idx) {
                    Some(end_if) if step.starts_block() => (SKIPPED_OFF_BLOCK, end_if + 1),
                    _ => (SKIPPED_OFF, step_idx + 1),
                };
                let report = StepExecutionReport {
                    loop_index: loop_idx,
                    step_index: step_idx,
                    step_summary: summary.clone(),
                    ok: true,
                    detail: detail.to_string(),
                };
                on_progress(loop_idx, step_idx, &summary, Some(&report));
                logs.push(report);
                skipped_off += 1;
                step_idx = next;
                continue;
            }
            on_progress(loop_idx, step_idx, &summary, None);

            // Make Wait steps interruptible every 100ms so clicking Stop responds immediately
            let (ok, detail) = match &step.action {
                AutomationStep::IfImage { .. } | AutomationStep::IfText { .. } => {
                    let (block, ok, detail) = open_block(exec, &active, &step.action, cancel_flag);
                    active = block.held.clone();
                    blocks.push(block);
                    (ok, detail)
                }
                AutomationStep::Else => {
                    if let Some(block) = blocks.last() {
                        active = block.otherwise();
                    }
                    if active.is_empty() {
                        (true, SKIPPED_NO_PHONE.to_string())
                    } else {
                        (true, format!("Runs on {} phone(s) where it didn't show", active.len()))
                    }
                }
                AutomationStep::EndIf => {
                    if let Some(block) = blocks.pop() {
                        active = block.entered;
                    }
                    if active.is_empty() {
                        (true, SKIPPED_NO_PHONE.to_string())
                    } else {
                        (true, format!("All {} phone(s) carry on", active.len()))
                    }
                }
                _ if !blocks.is_empty() && active.is_empty() => (true, SKIPPED_NO_PHONE.to_string()),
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
                other => exec.run_step(&active, other, cancel_flag),
            };
            if cancel_flag.load(Ordering::Relaxed)
                && matches!(
                    step.action,
                    AutomationStep::WatchImage { .. }
                        | AutomationStep::TapImage { .. }
                        | AutomationStep::IfImage { .. }
                        | AutomationStep::IfText { .. }
                        | AutomationStep::WaitImageGone { .. }
                )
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
            step_idx += 1;
        }
    }

    RunReport {
        automation_name: automation.name.clone(),
        completed: !cancelled,
        cancelled,
        // Steps turned off are in the log but weren't run.
        steps_executed: logs.len() - skipped_off,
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
        AutomationStep::IfImage { image, .. } | AutomationStep::WaitImageGone { image, .. }
            if image.trim().is_empty() =>
        {
            Some("Choose a picture (or cut one out).")
        }
        AutomationStep::IfText { query, .. } if query.trim().is_empty() => {
            Some("Type the text to look for.")
        }
        _ => None,
    }
}

/// Where the If / Else / End if steps of `steps` don't match up, as (step index, plain words),
/// in step order. A run refuses to start while there are any.
pub fn block_problems<S: AsRef<AutomationStep>>(steps: &[S]) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    // The Ifs not ended yet: (step index, has its Else).
    let mut open: Vec<(usize, bool)> = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        match step.as_ref() {
            s if s.starts_block() => open.push((i, false)),
            AutomationStep::Else => match open.last_mut() {
                None => out.push((i, "This Else has no If above it.")),
                Some((_, true)) => out.push((i, "Its If already has an Else; remove one of them.")),
                Some((_, has_else)) => *has_else = true,
            },
            AutomationStep::EndIf if open.pop().is_none() => {
                out.push((i, "This End if has no If above it."));
            }
            _ => {}
        }
    }
    out.extend(open.into_iter().map(|(i, _)| (i, "This If needs an End if below the steps it's for.")));
    out.sort_by_key(|(i, _)| *i);
    out
}

/// How far the editor indents each step: one level for every If it's inside.
/// If, Else and End if line up with the steps around their block.
pub fn block_depths<S: AsRef<AutomationStep>>(steps: &[S]) -> Vec<usize> {
    let mut depth = 0usize;
    steps
        .iter()
        .map(|step| match step.as_ref() {
            s if s.starts_block() => {
                depth += 1;
                depth - 1
            }
            AutomationStep::Else => depth.saturating_sub(1),
            AutomationStep::EndIf => {
                depth = depth.saturating_sub(1);
                depth
            }
            _ => depth,
        })
        .collect()
}

/// Everything that stops `automation` from running as set up, first problem first.
/// Each step's problem names its number ("Step 3: …"). Steps turned off don't count.
pub fn problems(automation: &Automation) -> Vec<String> {
    part_problems(automation, 0..automation.steps.len())
}

/// Like [`problems`], for running only the steps in `part`: unmatched If / Else / End if
/// anywhere still count, a step's own problem only inside `part`.
pub fn part_problems(automation: &Automation, part: std::ops::Range<usize>) -> Vec<String> {
    let mut out = Vec::new();
    if automation.name.trim().is_empty() {
        out.push("Give the automation a name.".to_string());
    }
    let blocks = block_problems(&automation.steps);
    let off = steps_off(&automation.steps);
    for (i, step) in automation.steps.iter().enumerate() {
        let block_problem = blocks.iter().filter(|(at, _)| *at == i).map(|(_, p)| *p);
        let own = step_problem(step).filter(|_| part.contains(&i) && !off[i]);
        for p in own.into_iter().chain(block_problem) {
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
        list[2].steps.insert(1, picture_step().into());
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
        assert!(old.automations[2].description.contains("left out for version 0.7: picture steps"));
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
        list[0].steps.insert(0, AutomationStep::Unlock { pin: "4821".to_string() }.into());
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
            display: DisplayTarget::Auto,
            steps: Step::list(vec![
                AutomationStep::WatchImage { image, timeout_secs: 120, optional: false, keep_tapping: false, matching: Default::default() },
                AutomationStep::Wait { ms: 5000 },
            ]),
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

    fn named(id: &str, name: &str) -> Automation {
        Automation {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            display: DisplayTarget::Auto,
            steps: Step::list(vec![AutomationStep::Screenshot]),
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
    fn text_steps_saved_before_screenshot_text_keep_working_the_same() {
        let old: AutomationStep = serde_json::from_str(r#"{"kind":"tap_text","query":"OK","exact":true}"#).unwrap();
        assert_eq!(old, AutomationStep::TapText { query: "OK".into(), exact: true, ocr: OcrMode::Never });
        // Never isn't written, so the file looks as it did; the others are.
        assert!(!serde_json::to_string(&old).unwrap().contains("ocr"));
        let auto = AutomationStep::IfText { query: "Claim".into(), exact: false, wait_secs: 3, ocr: OcrMode::Auto };
        let json = serde_json::to_string(&auto).unwrap();
        assert!(json.contains(r#""ocr":"auto""#), "{json}");
        assert_eq!(serde_json::from_str::<AutomationStep>(&json).unwrap(), auto);
        assert_eq!(auto.summary(), "If text 'Claim' shows (look up to 3s) · screenshot text: Auto");
    }

    #[test]
    fn problems_name_the_steps_that_cannot_run() {
        let mut a = named("a", "Ready");
        a.steps = Step::list(vec![
            AutomationStep::TapText { query: "OK".into(), exact: false, ocr: OcrMode::Never },
            AutomationStep::Wait { ms: 100 },
        ]);
        assert!(problems(&a).is_empty());

        a.name = "  ".into();
        a.steps = Step::list(vec![
            AutomationStep::Wait { ms: 100 },
            AutomationStep::TapImage { image: String::new(), timeout_secs: 10, optional: false, matching: PictureMatch::default() },
            AutomationStep::WatchImage { image: " ".into(), timeout_secs: 60, optional: true, keep_tapping: false, matching: PictureMatch::default() },
            AutomationStep::IfTextTap { query: String::new(), exact: false, ocr: OcrMode::Never },
            AutomationStep::WaitText { query: " ".into(), timeout_secs: 12, ocr: OcrMode::Never },
            AutomationStep::OpenUrl { url: String::new(), browser: "chrome".into() },
        ]);
        let p = problems(&a);
        assert_eq!(p.len(), 6, "{p:?}");
        assert!(p[0].contains("name"), "{p:?}");
        assert!(p[1].starts_with("Step 2 (Tap picture)") && p[1].contains("picture"), "{p:?}");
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

    // ---- If / Else / End if ----

    /// Fake phones for the runner: records which phones ran each "Type" step, and an If
    /// holds on the phones listed for its text or picture.
    #[derive(Default)]
    struct Fake {
        shows: Vec<(&'static str, Vec<&'static str>)>,
        broken: Vec<&'static str>,
        ran: Vec<(String, Vec<String>)>,
        checks: usize,
        stop_on_check: bool,
    }

    impl StepExecutor for Fake {
        fn run_step(&mut self, serials: &[String], step: &AutomationStep, _: &AtomicBool) -> (bool, String) {
            let what = match step {
                AutomationStep::TypeText { text } => text.clone(),
                other => other.summary(),
            };
            self.ran.push((what, serials.to_vec()));
            (true, "done".into())
        }

        fn check(&mut self, serials: &[String], step: &AutomationStep, cancel: &AtomicBool) -> Vec<Result<bool, String>> {
            self.checks += 1;
            if self.stop_on_check {
                cancel.store(true, Ordering::Relaxed);
            }
            let key = match step {
                AutomationStep::IfText { query, .. } => query.as_str(),
                AutomationStep::IfImage { image, .. } => image.as_str(),
                _ => panic!("check on {step:?}"),
            };
            let shown = self.shows.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone()).unwrap_or_default();
            serials
                .iter()
                .map(|s| {
                    if self.broken.contains(&s.as_str()) {
                        Err("no screen".to_string())
                    } else {
                        Ok(shown.contains(&s.as_str()))
                    }
                })
                .collect()
        }
    }

    fn type_step(text: &str) -> AutomationStep {
        AutomationStep::TypeText { text: text.into() }
    }

    fn if_text(query: &str) -> AutomationStep {
        AutomationStep::IfText { query: query.into(), exact: false, wait_secs: 3, ocr: OcrMode::Never }
    }

    fn phones(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn run_fake(fake: &mut Fake, steps: Vec<AutomationStep>, serials: &[&str], repeat: u32) -> RunReport {
        let mut a = named("c", "Conditions");
        a.steps = Step::list(steps);
        a.repeat = repeat;
        run_automation_with(fake, &a, &phones(serials), None, &AtomicBool::new(false), |_, _, _, _| {})
    }

    fn ran_on(fake: &Fake, what: &str) -> Vec<Vec<String>> {
        fake.ran.iter().filter(|(w, _)| w == what).map(|(_, s)| s.clone()).collect()
    }

    #[test]
    fn if_runs_inside_only_where_it_holds_and_else_on_the_rest() {
        let mut fake = Fake { shows: vec![("Claim", vec!["A", "C"])], ..Default::default() };
        let steps = vec![
            type_step("before"),
            if_text("Claim"),
            type_step("yes"),
            AutomationStep::Else,
            type_step("no"),
            AutomationStep::EndIf,
            type_step("after"),
        ];
        let report = run_fake(&mut fake, steps, &["A", "B", "C"], 1);
        assert!(report.completed && !report.cancelled);
        assert_eq!(report.logs.len(), 7);
        assert!(report.logs.iter().all(|l| l.ok), "{:?}", report.logs);
        assert_eq!(ran_on(&fake, "before"), vec![phones(&["A", "B", "C"])]);
        assert_eq!(ran_on(&fake, "yes"), vec![phones(&["A", "C"])]);
        assert_eq!(ran_on(&fake, "no"), vec![phones(&["B"])]);
        assert_eq!(ran_on(&fake, "after"), vec![phones(&["A", "B", "C"])]);
        assert!(report.logs[1].detail.contains("2/3"), "{}", report.logs[1].detail);
        assert!(report.logs[3].detail.contains("1 phone"), "{}", report.logs[3].detail);
    }

    #[test]
    fn nested_ifs_narrow_step_by_step() {
        let mut fake = Fake {
            shows: vec![("outer", vec!["A", "B"]), ("inner", vec!["B"])],
            ..Default::default()
        };
        let steps = vec![
            if_text("outer"),
            if_text("inner"),
            type_step("both"),
            AutomationStep::Else,
            type_step("outer only"),
            AutomationStep::EndIf,
            type_step("outer again"),
            AutomationStep::Else,
            type_step("not outer"),
            AutomationStep::EndIf,
            type_step("all"),
        ];
        let report = run_fake(&mut fake, steps, &["A", "B", "C"], 1);
        assert!(report.completed);
        assert_eq!(ran_on(&fake, "both"), vec![phones(&["B"])]);
        assert_eq!(ran_on(&fake, "outer only"), vec![phones(&["A"])]);
        assert_eq!(ran_on(&fake, "outer again"), vec![phones(&["A", "B"])]);
        assert_eq!(ran_on(&fake, "not outer"), vec![phones(&["C"])]);
        assert_eq!(ran_on(&fake, "all"), vec![phones(&["A", "B", "C"])]);
    }

    #[test]
    fn steps_no_phone_reaches_are_skipped_not_failed() {
        let mut fake = Fake { shows: vec![("inner", vec!["A"])], ..Default::default() };
        let steps = vec![
            if_text("nowhere"),
            type_step("never"),
            if_text("inner"),
            type_step("never either"),
            AutomationStep::EndIf,
            AutomationStep::Else,
            type_step("everyone"),
            AutomationStep::EndIf,
        ];
        let report = run_fake(&mut fake, steps, &["A", "B"], 1);
        assert!(report.completed);
        assert!(report.logs.iter().all(|l| l.ok), "{:?}", report.logs);
        assert!(ran_on(&fake, "never").is_empty() && ran_on(&fake, "never either").is_empty());
        assert_eq!(ran_on(&fake, "everyone"), vec![phones(&["A", "B"])]);
        // The inner If wasn't even checked: no phone reached it.
        assert_eq!(fake.checks, 1);
        for i in [1, 2, 3, 4] {
            assert_eq!(report.logs[i].detail, SKIPPED_NO_PHONE, "step {}", i + 1);
        }
        assert!(report.logs[0].detail.contains("Not shown"), "{}", report.logs[0].detail);
    }

    #[test]
    fn each_round_starts_again_on_every_phone() {
        let mut fake = Fake { shows: vec![("x", vec!["B"])], ..Default::default() };
        let steps = vec![type_step("start"), if_text("x"), type_step("inside"), AutomationStep::EndIf];
        let report = run_fake(&mut fake, steps, &["A", "B"], 2);
        assert!(report.completed);
        assert_eq!(report.logs.len(), 8);
        assert_eq!(ran_on(&fake, "start"), vec![phones(&["A", "B"]); 2]);
        assert_eq!(ran_on(&fake, "inside"), vec![phones(&["B"]); 2]);
    }

    #[test]
    fn a_phone_that_cant_be_checked_skips_both_parts() {
        let mut fake = Fake { shows: vec![("x", vec!["A"])], broken: vec!["B"], ..Default::default() };
        let steps = vec![
            if_text("x"),
            type_step("yes"),
            AutomationStep::Else,
            type_step("no"),
            AutomationStep::EndIf,
            type_step("after"),
        ];
        let report = run_fake(&mut fake, steps, &["A", "B", "C"], 1);
        assert!(!report.logs[0].ok);
        assert!(report.logs[0].detail.contains("B: no screen"), "{}", report.logs[0].detail);
        assert_eq!(ran_on(&fake, "yes"), vec![phones(&["A"])]);
        assert_eq!(ran_on(&fake, "no"), vec![phones(&["C"])]);
        assert_eq!(ran_on(&fake, "after"), vec![phones(&["A", "B", "C"])]);
    }

    #[test]
    fn stop_during_a_check_ends_the_run() {
        let mut fake = Fake { stop_on_check: true, ..Default::default() };
        let steps = vec![if_text("x"), type_step("yes"), AutomationStep::Else, type_step("no"), AutomationStep::EndIf];
        let report = run_fake(&mut fake, steps, &["A"], 3);
        assert!(report.cancelled && !report.completed);
        assert_eq!(report.logs.len(), 1);
        assert!(report.logs[0].detail.contains("stopped"), "{}", report.logs[0].detail);
        assert!(fake.ran.is_empty());
    }

    #[test]
    fn pause_answers_stop_quickly() {
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(50));
                cancel.store(true, Ordering::Relaxed);
            });
            assert!(pause_unless_stopped(5_000, &cancel));
        });
        assert!(started.elapsed() < Duration::from_millis(1_000), "{:?}", started.elapsed());
        assert!(!pause_unless_stopped(150, &AtomicBool::new(false)));
    }

    #[test]
    fn unmatched_blocks_are_problems_and_nothing_runs() {
        let steps = vec![
            AutomationStep::Else,
            if_text("a"),
            AutomationStep::Else,
            AutomationStep::Else,
            AutomationStep::EndIf,
            AutomationStep::EndIf,
            if_text("b"),
        ];
        let found = block_problems(&steps);
        let at: Vec<usize> = found.iter().map(|(i, _)| *i).collect();
        assert_eq!(at, vec![0, 3, 5, 6], "{found:?}");
        assert!(found[0].1.contains("no If above"));
        assert!(found[1].1.contains("already has an Else"));
        assert!(found[2].1.contains("End if has no If"));
        assert!(found[3].1.contains("needs an End if"));

        let mut a = named("x", "Broken");
        a.steps = Step::list(steps.clone());
        let p = problems(&a);
        assert_eq!(p.len(), 4, "{p:?}");
        assert!(p[0].starts_with("Step 1 (Else)"), "{p:?}");
        assert!(p[3].starts_with("Step 7 (If text shown)"), "{p:?}");

        let mut fake = Fake::default();
        let report = run_fake(&mut fake, steps, &["A"], 1);
        assert!(!report.completed && !report.cancelled);
        assert_eq!(report.steps_executed, 0);
        assert_eq!(report.logs.len(), 1);
        assert!(!report.logs[0].ok && report.logs[0].detail.starts_with("Nothing was run. Step 1:"));
        assert!(fake.ran.is_empty() && fake.checks == 0);

        // Empty picture or text in the new steps.
        a.steps = Step::list(vec![
            AutomationStep::IfImage { image: " ".into(), wait_secs: 3 },
            AutomationStep::EndIf,
            AutomationStep::IfText { query: String::new(), exact: true, wait_secs: 3, ocr: OcrMode::Never },
            AutomationStep::EndIf,
            AutomationStep::WaitImageGone { image: String::new(), timeout_secs: 10, optional: false },
        ]);
        let p = problems(&a);
        assert_eq!(p.len(), 3, "{p:?}");
        assert!(p[0].starts_with("Step 1") && p[0].contains("picture"), "{p:?}");
        assert!(p[1].starts_with("Step 3") && p[1].contains("text"), "{p:?}");
        assert!(p[2].starts_with("Step 5") && p[2].contains("picture"), "{p:?}");
    }

    #[test]
    fn block_depths_indent_the_steps_inside() {
        let steps = vec![
            type_step("a"),
            if_text("x"),
            type_step("b"),
            if_text("y"),
            type_step("c"),
            AutomationStep::Else,
            type_step("d"),
            AutomationStep::EndIf,
            AutomationStep::Else,
            type_step("e"),
            AutomationStep::EndIf,
            type_step("f"),
            AutomationStep::EndIf, // unmatched: stays at the left
        ];
        assert_eq!(block_depths(&steps), vec![0, 0, 1, 1, 2, 1, 2, 1, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn step_names_are_the_add_buttons_words_in_sentence_case() {
        let s = String::new;
        let every = [
            (AutomationStep::Unlock { pin: s() }, "Unlock"),
            (AutomationStep::OpenUrl { url: s(), browser: s() }, "Website"),
            (AutomationStep::LaunchApp { package: s() }, "App or game"),
            (AutomationStep::TapText { query: s(), exact: false, ocr: OcrMode::Never }, "Tap text"),
            (AutomationStep::IfTextTap { query: "Skip".into(), exact: false, ocr: OcrMode::Never }, "Tap if shown"),
            (AutomationStep::WaitText { query: s(), timeout_secs: 1, ocr: OcrMode::Never }, "Wait for text"),
            (AutomationStep::Scroll { direction: "up".into() }, "Scroll"),
            (AutomationStep::TapPos { nx: 0.5, ny: 0.5 }, "Tap screen"),
            (
                AutomationStep::SwipePos { nx1: 0.0, ny1: 0.0, nx2: 1.0, ny2: 1.0, duration_ms: 1 },
                "Swipe screen",
            ),
            (AutomationStep::TypeText { text: s() }, "Type"),
            (AutomationStep::PressKey { keycode: s() }, "Key"),
            (AutomationStep::Wait { ms: 1 }, "Wait"),
            (AutomationStep::Screenshot, "Screenshot"),
            (
                AutomationStep::TapImage { image: s(), timeout_secs: 1, optional: false, matching: Default::default() },
                "Tap picture",
            ),
            (
                AutomationStep::WatchImage {
                    image: s(),
                    timeout_secs: 1,
                    optional: false,
                    keep_tapping: false,
                    matching: Default::default(),
                },
                "Watch picture",
            ),
            (AutomationStep::IfImage { image: s(), wait_secs: 1 }, "If picture shown"),
            (AutomationStep::IfText { query: s(), exact: false, wait_secs: 1, ocr: OcrMode::Never }, "If text shown"),
            (AutomationStep::Else, "Else"),
            (AutomationStep::EndIf, "End if"),
            (AutomationStep::WaitImageGone { image: s(), timeout_secs: 1, optional: false }, "Wait until picture gone"),
        ];
        for (step, name) in &every {
            assert_eq!(step.kind_label(), *name);
            assert!(!name.chars().skip(1).any(|c| c.is_uppercase()), "{name}");
            let summary = step.summary();
            assert!(!summary.contains("->") && !summary.contains("Wake &"), "{summary}");
        }
        assert_eq!(every[0].0.summary(), "Unlock (using each phone's saved Note/PIN)");
        assert_eq!(every[4].0.summary(), "Tap 'Skip' if shown");
        assert_eq!(every[6].0.summary(), "Scroll down (feed)");
        assert_eq!(every[12].0.summary(), "Screenshot on every phone");
    }

    #[test]
    fn condition_steps_json_names_and_defaults() {
        let raw = r#"[
            { "kind": "if_image", "image": "claim" },
            { "kind": "if_text", "query": "Claim" },
            { "kind": "else" },
            { "kind": "end_if" },
            { "kind": "wait_image_gone", "image": "spinner" }
        ]"#;
        let steps: Vec<AutomationStep> = serde_json::from_str(raw).unwrap();
        assert_eq!(
            steps,
            vec![
                AutomationStep::IfImage { image: "claim".into(), wait_secs: 3 },
                AutomationStep::IfText { query: "Claim".into(), exact: false, wait_secs: 3, ocr: OcrMode::Never },
                AutomationStep::Else,
                AutomationStep::EndIf,
                AutomationStep::WaitImageGone { image: "spinner".into(), timeout_secs: 10, optional: false },
            ]
        );
        let back: Vec<AutomationStep> = serde_json::from_str(&serde_json::to_string(&steps).unwrap()).unwrap();
        assert_eq!(back, steps);
        for s in &steps {
            assert!(!s.summary().is_empty() && !s.kind_label().is_empty());
        }
        assert_eq!(steps[0].summary(), "If picture 'claim' shows (look up to 3s)");
        assert_eq!(steps[4].picture(), Some("spinner"));
        assert!(steps[0].starts_block() && steps[1].starts_block() && !steps[2].starts_block());
    }

    #[test]
    fn copy_for_07_leaves_out_whole_if_blocks() {
        let dir = auto_test_dir("for07-if");
        let path = dir.join("automations.json");
        let mut list = default_starter_automations();
        list[2].steps = Step::list(vec![
            AutomationStep::PressKey { keycode: "HOME".into() },
            AutomationStep::IfImage { image: "claim".into(), wait_secs: 3 },
            picture_step(),
            if_text("Again"),
            AutomationStep::PressKey { keycode: "ENTER".into() },
            AutomationStep::EndIf,
            AutomationStep::Else,
            AutomationStep::PressKey { keycode: "BACK".into() },
            AutomationStep::EndIf,
            AutomationStep::WaitImageGone { image: "spinner".into(), timeout_secs: 10, optional: true },
            AutomationStep::Wait { ms: 500 },
        ]);
        save_automations_to(&path, &list).unwrap();
        let raw = fs::read_to_string(dir.join(FOR_07_FILE)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        for a in value["automations"].as_array().unwrap() {
            for step in a["steps"].as_array().unwrap() {
                let kind = step["kind"].as_str().unwrap();
                assert!(V070_KINDS.contains(&kind), "{kind}");
            }
        }
        let old: AutomationStore = serde_json::from_str(&raw).unwrap();
        // Only the steps outside the If block that 0.7 knows are kept: no Back on every phone.
        assert_eq!(
            old.automations[2].steps,
            vec![AutomationStep::PressKey { keycode: "HOME".into() }, AutomationStep::Wait { ms: 500 }]
        );
        let note = &old.automations[2].description;
        assert!(note.contains("[9 step(s) left out for version 0.7: picture steps and If blocks]"), "{note}");
        assert_eq!(load_automations_from(&path), list);
        let _ = fs::remove_dir_all(&dir);
    }

    /// What one Tap picture look costs on a phone, part by part. Only looks, never taps:
    /// `$env:MP_TEST_SERIAL="<serial>"; $env:MP_TEST_PICTURE="<path to a picture PNG>";
    /// cargo test --release tap_picture_look_speed -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tap_picture_look_speed_on_a_phone() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        let path = std::env::var("MP_TEST_PICTURE").expect("set MP_TEST_PICTURE");
        let picture = imagematch::decode_picture(&fs::read(&path).unwrap()).unwrap();
        let adb = find_adb().expect("adb");
        println!("{serial}: screenshots as {:?}", crate::ShotFormat::for_serial(&serial));
        for _ in 0..4 {
            let t = std::time::Instant::now();
            let shot = crate::screenshot_with(&adb, &serial).unwrap();
            let got = t.elapsed().as_millis();
            let t = std::time::Instant::now();
            let screen = shot.gray().unwrap();
            let decoded = t.elapsed().as_millis();
            let t = std::time::Instant::now();
            let search = Search { min_score: PictureMatch::default().threshold(), region: None, scales: &imagematch::SIZES, colour: None };
            let verdict = imagematch::look_for(&screen, &picture.gray, picture.short_side, &search);
            let matched = t.elapsed().as_millis();
            println!(
                "  screenshot {got} ms ({} KB) | to grayscale {decoded} ms | search {matched} ms | best {:?} | would tap: {}",
                shot.bytes.len() / 1024,
                verdict.best.map(|b| (b.x, b.y, (b.score * 1000.0).round() / 1000.0)),
                verdict.hit.is_some(),
            );
        }
    }

    /// Needs the test emulator (never a real phone; nothing here taps):
    /// `$env:MP_TEST_SERIAL="emulator-5554"; cargo test conditions_on_the_emulator -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn conditions_on_the_emulator() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        assert!(serial.starts_with("emulator-"), "only on the emulator");
        let adb = find_adb().expect("adb");
        let serials = vec![serial.clone()];
        let cancel = AtomicBool::new(false);

        // Pictures: a piece of the current screen shows; random noise doesn't.
        let (screen, _) = imagematch::decode_png_gray(&crate::screenshot_png(&serial).unwrap()).unwrap();
        let short = screen.w.min(screen.h);
        let piece = screen.crop(screen.w / 4, screen.h / 3, screen.w / 3, screen.h / 8);
        let t = std::time::Instant::now();
        assert_eq!(wait_for_picture_on(&serial, &piece, Some(short), 3, true, &cancel), Ok(true));
        println!("picture found in {} ms", t.elapsed().as_millis());
        assert_eq!(wait_for_picture_on(&serial, &piece, Some(short), 1, false, &cancel), Ok(false));
        let noise = Gray {
            w: 60,
            h: 60,
            px: (0..3600u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect(),
        };
        assert_eq!(wait_for_picture_on(&serial, &noise, Some(short), 1, true, &cancel), Ok(false));
        assert_eq!(wait_for_picture_on(&serial, &noise, Some(short), 1, false, &cancel), Ok(true));

        // Text that's surely not on screen, with Stop pressed while it looks.
        let t = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(300));
                cancel.store(true, Ordering::Relaxed);
            });
            let r = wait_for_text_on(&adb, &serial, "No such words zq81", false, 60, OcrMode::Never, &cancel);
            assert_eq!(r, Ok(false));
        });
        println!("text look stopped after {} ms", t.elapsed().as_millis());
        assert!(t.elapsed() < Duration::from_millis(1_000));

        // The same for a picture that never shows.
        let cancel = AtomicBool::new(false);
        let t = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(300));
                cancel.store(true, Ordering::Relaxed);
            });
            assert_eq!(wait_for_picture_on(&serial, &noise, Some(short), 60, true, &cancel), Ok(false));
        });
        println!("picture look stopped after {} ms", t.elapsed().as_millis());
        assert!(t.elapsed() < Duration::from_millis(1_000));

        // A whole run: the If doesn't hold, so only the Else steps run.
        let mut a = named("e", "Emulator conditions");
        a.steps = Step::list(vec![
            AutomationStep::IfText { query: "No such words zq81".into(), exact: false, wait_secs: 1, ocr: OcrMode::Never },
            AutomationStep::PressKey { keycode: "HOME".into() },
            AutomationStep::Else,
            AutomationStep::Wait { ms: 100 },
            AutomationStep::EndIf,
        ]);
        let report = run_automation(&a, &serials, None, &Arc::new(AtomicBool::new(false)), |_, _, _, _| {});
        for l in &report.logs {
            println!("{} -> {} ({})", l.step_summary, l.detail, l.ok);
        }
        assert!(report.completed);
        assert_eq!(report.logs[1].detail, SKIPPED_NO_PHONE);
        assert!(report.logs[3].ok && report.logs[3].detail.contains("Waited"));
    }

    fn off(step: AutomationStep) -> Step {
        Step {
            action: step,
            enabled: false,
        }
    }

    fn run_steps(
        fake: &mut Fake,
        steps: Vec<Step>,
        serials: &[&str],
        part: Option<std::ops::Range<usize>>,
    ) -> RunReport {
        let mut a = named("o", "Off steps");
        a.steps = steps;
        let part = part.unwrap_or(0..a.steps.len());
        run_part_with(
            fake,
            &a,
            &phones(serials),
            part,
            1,
            &AtomicBool::new(false),
            |_, _, _, _| {},
        )
    }

    #[test]
    fn a_step_turned_off_is_skipped_and_noted() {
        let mut fake = Fake::default();
        let steps = vec![
            type_step("one").into(),
            off(type_step("two")),
            type_step("three").into(),
        ];
        let report = run_steps(&mut fake, steps, &["A"], None);
        assert_eq!(
            fake.ran.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            ["one", "three"]
        );
        assert_eq!(report.logs.len(), 3);
        assert!(report.logs[1].ok);
        assert_eq!(report.logs[1].detail, SKIPPED_OFF);
        assert_eq!(report.steps_executed, 2, "a step turned off wasn't run");
    }

    #[test]
    fn an_if_turned_off_leaves_out_its_whole_block() {
        let mut fake = Fake {
            shows: vec![("Claim", vec!["A"])],
            ..Default::default()
        };
        let steps = vec![
            off(if_text("Claim")),
            type_step("yes").into(),
            AutomationStep::Else.into(),
            type_step("no").into(),
            AutomationStep::EndIf.into(),
            type_step("after").into(),
        ];
        let report = run_steps(&mut fake, steps, &["A", "B"], None);
        assert_eq!(fake.checks, 0, "the If wasn't checked");
        assert_eq!(
            fake.ran.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            ["after"]
        );
        assert_eq!(ran_on(&fake, "after"), vec![phones(&["A", "B"])]);
        assert_eq!(report.logs.len(), 2);
        assert_eq!(report.logs[0].detail, SKIPPED_OFF_BLOCK);
        assert_eq!(report.logs[1].step_index, 5);
    }

    #[test]
    fn a_step_turned_off_inside_an_if_is_skipped_too() {
        let mut fake = Fake {
            shows: vec![("Claim", vec!["A"])],
            ..Default::default()
        };
        let steps = vec![
            if_text("Claim").into(),
            off(type_step("yes")),
            type_step("yes too").into(),
            AutomationStep::Else.into(),
            off(type_step("no")),
            AutomationStep::EndIf.into(),
        ];
        let report = run_steps(&mut fake, steps, &["A", "B"], None);
        assert_eq!(
            fake.ran.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            ["yes too"]
        );
        assert_eq!(ran_on(&fake, "yes too"), vec![phones(&["A"])]);
        assert_eq!(report.logs[1].detail, SKIPPED_OFF);
        assert_eq!(report.logs[4].detail, SKIPPED_OFF);
    }

    #[test]
    fn else_and_end_if_cant_be_turned_off() {
        let mut fake = Fake {
            shows: vec![("Claim", vec!["A"])],
            ..Default::default()
        };
        let steps = vec![
            if_text("Claim").into(),
            type_step("yes").into(),
            off(AutomationStep::Else),
            type_step("no").into(),
            off(AutomationStep::EndIf),
            type_step("after").into(),
        ];
        run_steps(&mut fake, steps, &["A", "B"], None);
        assert_eq!(ran_on(&fake, "no"), vec![phones(&["B"])]);
        assert_eq!(ran_on(&fake, "after"), vec![phones(&["A", "B"])]);
    }

    #[test]
    fn steps_off_follows_the_if_around_them() {
        let steps = vec![
            off(if_text("outer")),
            if_text("inner").into(),
            type_step("x").into(),
            AutomationStep::EndIf.into(),
            AutomationStep::Else.into(),
            AutomationStep::EndIf.into(),
            type_step("after").into(),
            off(type_step("off")),
        ];
        assert_eq!(
            steps_off(&steps),
            [true, true, true, true, true, true, false, true]
        );
    }

    #[test]
    fn run_this_step_and_run_from_here() {
        let steps: Vec<Step> = Step::list(vec![
            type_step("first"),
            if_text("Claim"),
            type_step("yes"),
            AutomationStep::Else,
            type_step("no"),
            AutomationStep::EndIf,
            type_step("last"),
        ]);
        assert_eq!(part_to_run(&steps, 0), 0..1);
        assert_eq!(part_to_run(&steps, 1), 1..6, "an If runs with its block");
        assert_eq!(part_to_run(&steps, 6), 6..7);

        // One step inside the If runs on every phone, as if the If had held.
        let mut fake = Fake {
            shows: vec![("Claim", vec!["A"])],
            ..Default::default()
        };
        let report = run_steps(
            &mut fake,
            steps.clone(),
            &["A", "B"],
            Some(part_to_run(&steps, 2)),
        );
        assert_eq!(fake.checks, 0);
        assert_eq!(fake.ran, vec![("yes".to_string(), phones(&["A", "B"]))]);
        assert_eq!(report.logs.len(), 1);
        assert_eq!(
            report.logs[0].step_index, 2,
            "numbered as in the automation"
        );

        // From inside the If: the rest of its first part, not its Else part, then the rest.
        let mut fake = Fake::default();
        let report = run_steps(&mut fake, steps.clone(), &["A", "B"], Some(2..steps.len()));
        assert_eq!(ran_on(&fake, "yes"), vec![phones(&["A", "B"])]);
        assert!(ran_on(&fake, "no").is_empty());
        assert_eq!(ran_on(&fake, "last"), vec![phones(&["A", "B"])]);
        assert_eq!(report.logs.len(), 5);

        // From the Else part: those steps run on every phone.
        let mut fake = Fake::default();
        run_steps(&mut fake, steps.clone(), &["A", "B"], Some(4..steps.len()));
        assert_eq!(ran_on(&fake, "no"), vec![phones(&["A", "B"])]);
        assert_eq!(ran_on(&fake, "last"), vec![phones(&["A", "B"])]);

        // The If's block, checked as usual.
        let mut fake = Fake {
            shows: vec![("Claim", vec!["A"])],
            ..Default::default()
        };
        run_steps(
            &mut fake,
            steps.clone(),
            &["A", "B"],
            Some(part_to_run(&steps, 1)),
        );
        assert_eq!(ran_on(&fake, "yes"), vec![phones(&["A"])]);
        assert_eq!(ran_on(&fake, "no"), vec![phones(&["B"])]);
        assert!(ran_on(&fake, "first").is_empty() && ran_on(&fake, "last").is_empty());
    }

    #[test]
    fn part_problems_count_only_the_steps_run_and_not_steps_turned_off() {
        let mut a = named("p", "Parts");
        a.steps = vec![
            type_step("").into(),
            type_step("fine").into(),
            off(AutomationStep::TapImage {
                image: String::new(),
                timeout_secs: 5,
                optional: false,
                matching: Default::default(),
            }),
        ];
        assert_eq!(problems(&a).len(), 1, "{:?}", problems(&a));
        assert!(part_problems(&a, 1..3).is_empty());
        a.steps.push(AutomationStep::EndIf.into());
        assert_eq!(
            part_problems(&a, 1..2).len(),
            1,
            "an End if without an If counts anywhere"
        );
    }

    #[test]
    fn enabled_is_saved_only_when_off_and_older_versions_ignore_it() {
        let mut a = named("j", "Json");
        a.steps = vec![
            Step::from(AutomationStep::Screenshot),
            off(AutomationStep::TapImage {
                image: "Reward".into(),
                timeout_secs: 5,
                optional: true,
                matching: Default::default(),
            }),
            off(AutomationStep::Else),
        ];
        let json = serde_json::to_value(&a).unwrap();
        assert_eq!(
            json["steps"][0],
            serde_json::json!({ "kind": "screenshot" })
        );
        assert_eq!(
            json["steps"][1],
            serde_json::json!({ "kind": "tap_image", "image": "Reward", "timeout_secs": 5, "optional": true, "enabled": false })
        );
        let back: Automation = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(back, a);
        // A step as an older version reads it: the field is ignored (so 0.8 runs the step).
        let old: AutomationStep = serde_json::from_value(json["steps"][1].clone()).unwrap();
        assert_eq!(old, a.steps[1].action);
        // A file from before has no "enabled": every step is on.
        let old_file: Automation = serde_json::from_str(
            r#"{"id":"x","name":"X","steps":[{"kind":"wait","ms":5},{"kind":"else"}]}"#,
        )
        .unwrap();
        assert!(old_file.steps.iter().all(|s| s.enabled));
    }

    #[test]
    fn the_copy_for_07_leaves_out_steps_turned_off() {
        let mut a = named("s", "Seven");
        a.steps = vec![type_step("keep").into(), off(type_step("gone"))];
        let old = readable_by_07(std::slice::from_ref(&a)).expect("a copy is needed");
        assert_eq!(old[0].steps, vec![Step::from(type_step("keep"))]);
        assert!(
            old[0]
                .description
                .contains("1 step(s) left out for version 0.7: steps turned off"),
            "{}",
            old[0].description
        );
        a.steps[1].enabled = true;
        assert!(readable_by_07(&[a]).is_none());
    }
}

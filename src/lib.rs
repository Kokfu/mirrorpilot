pub mod agents;
pub mod applog;
pub mod backup;
pub mod brand;
pub mod diagnostics;
pub mod display;
pub mod fastwatch;
pub mod gridview;
pub mod history;
pub mod imagematch;
pub mod keymap;
pub mod automation;
pub mod mcp;
pub mod mirrorlog;
pub mod ocr;
pub mod pictures;
pub mod sync;
pub mod updates;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Usb,
    Wifi,
    Emulator,
}

impl Transport {
    pub fn label(&self) -> &'static str {
        match self {
            Transport::Usb => "USB",
            Transport::Wifi => "Wi-Fi",
            Transport::Emulator => "Emulator",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub serial: String,
    pub state: String,
    pub online: bool,
    pub alias: Option<String>,
    pub has_note: bool,
    pub model: Option<String>,
    pub product: Option<String>,
    pub device_name: Option<String>,
    pub transport_id: Option<String>,
    pub transport: Transport,
    pub android_version: Option<String>,
    pub screen_size: Option<(u32, u32)>,
    pub battery_level: Option<u8>,
    pub battery_charging: bool,
    pub mirroring: bool,
    pub mirror_pid: Option<u32>,
    /// The second screen its mirror shows (Show: Second screen), once scrcpy has named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_screen: Option<display::SecondScreen>,
}

impl DeviceInfo {
    pub fn display_name(&self) -> String {
        if let Some(ref a) = self.alias {
            if !a.trim().is_empty() {
                return a.trim().to_string();
            }
        }
        if let Some(ref m) = self.model {
            if !m.is_empty() {
                return m.clone();
            }
        }
        self.serial.clone()
    }
}

fn default_true() -> bool {
    true
}

/// Settings saved in `config.json`. Every field has a default (from `Default`), so a file
/// that lacks some of them (hand-edited, or written by an older version) still loads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorOptions {
    pub always_on_top: bool,
    pub stay_awake: bool,
    pub turn_screen_off: bool,
    pub no_audio: bool,
    pub borderless: bool,
    pub max_size: Option<u32>,
    pub max_fps: Option<u32>,
    pub bit_rate: Option<String>,
    #[serde(default)]
    pub auto_mirror_on_launch: bool,
    /// Small, slowly refreshed pictures of each phone's screen on the Devices page.
    #[serde(default)]
    pub card_previews: bool,
    /// Show mirrored phones together in one window (the all-phones window, see `gridview`)
    /// instead of one window each. Off by default.
    #[serde(default)]
    pub one_window: bool,
    #[serde(default)]
    pub keyboard_uhid: bool,
    #[serde(default = "default_true")]
    pub wifi_optimize: bool,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    #[serde(default)]
    pub device_aliases: HashMap<String, String>,
    #[serde(default)]
    pub device_notes: HashMap<String, String>,
    #[serde(default)]
    pub saved_wifi_hosts: Vec<String>,
    #[serde(default)]
    pub extra_args: Vec<String>,
    /// What the mirror window shows: the phone screen (default), a second virtual screen,
    /// or a phone camera.
    #[serde(default)]
    pub video_source: VideoSource,
    /// Ask scrcpy for H.265 video (sharper at the same bit rate; not every phone encodes it).
    #[serde(default)]
    pub h265: bool,
    /// Lock (turn off) the phone screen when its mirror window closes.
    #[serde(default)]
    pub lock_on_close: bool,
    /// Phones (serials) whose H.265 failed: they are mirrored with H.264 even when `h265`
    /// is on. Settings › Mirror can clear the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub h264_phones: Vec<String>,
    /// When a phone can't do H.265, switch it to H.264 by itself (remembered in
    /// `h264_phones`) instead of only offering it.
    #[serde(default = "default_true")]
    pub h265_fallback: bool,
    /// Devices (serials) that couldn't make scrcpy's virtual keyboard: they are mirrored
    /// without `--keyboard=uhid` even when `keyboard_uhid` is on. Added by itself when that
    /// start fails; Settings › Mirroring can clear the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain_keyboard_phones: Vec<String>,
    /// Which camera a camera view uses (scrcpy 2.2+). `None` lets scrcpy pick (the first one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_facing: Option<CameraFacing>,
    /// Size of the second screen (scrcpy 3.0+). `None` makes it the size of the phone screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_size: Option<DisplaySize>,
    /// Set-aside data files whose warning the user has dismissed (file names only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dismissed_set_aside: Vec<String>,
    /// Check GitHub once a day for a newer MirrorPilot or scrcpy (Settings › Updates). Off
    /// by default.
    #[serde(default)]
    pub check_updates: bool,
    /// When the daily update check last ran (Unix seconds, 0 = never).
    #[serde(default)]
    pub last_update_check: u64,
    /// The app has asked once whether to switch the daily update check on.
    #[serde(default)]
    pub asked_about_updates: bool,
    /// Saved notes that couldn't be decrypted on this Windows account, kept as stored so a
    /// save doesn't drop them. Not shown and not used for unlocking.
    #[serde(skip)]
    pub locked_notes: HashMap<String, String>,
}

/// What a mirror window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoSource {
    /// The phone's own screen.
    #[default]
    Screen,
    /// A new virtual display (scrcpy 3.0+): a second screen you can open apps on.
    NewDisplay,
    /// A phone camera (scrcpy 2.2+, Android 12+). Control and screen options don't apply.
    Camera,
}

/// Oldest scrcpy (major, minor) that understands each optional flag.
pub const SCRCPY_FOR_CAMERA: (u32, u32) = (2, 2);
pub const SCRCPY_FOR_NEW_DISPLAY: (u32, u32) = (3, 0);
pub const SCRCPY_FOR_H265: (u32, u32) = (2, 0);
pub const SCRCPY_FOR_LOCK_ON_CLOSE: (u32, u32) = (1, 21);
/// Oldest scrcpy for flags `start_mirror` passes without a Settings switch of their own.
pub const SCRCPY_FOR_NO_AUDIO: (u32, u32) = (2, 0);
pub const SCRCPY_FOR_VIDEO_BIT_RATE: (u32, u32) = (2, 0);
pub const SCRCPY_FOR_KEYBOARD_UHID: (u32, u32) = (2, 4);

/// False when the installed scrcpy (its version known) is too old for `flag`, which is then
/// left out so the mirror still opens. Flags not listed here are always passed.
fn scrcpy_accepts(flag: &str, scrcpy: Option<(u32, u32)>) -> bool {
    let need = match flag {
        "--no-audio" => SCRCPY_FOR_NO_AUDIO,
        "--video-bit-rate" => SCRCPY_FOR_VIDEO_BIT_RATE,
        "--keyboard=uhid" => SCRCPY_FOR_KEYBOARD_UHID,
        _ => return true,
    };
    scrcpy.is_none_or(|v| v >= need)
}

/// scrcpy flags for the optional Settings switches. A switch the installed scrcpy is too
/// old for (when its version is known) is left out, so the mirror still opens.
pub fn optional_feature_args(opts: &MirrorOptions, scrcpy: Option<(u32, u32)>) -> Vec<String> {
    let supports = |need: (u32, u32)| scrcpy.is_none_or(|v| v >= need);
    let mut args = Vec::new();
    match opts.video_source {
        VideoSource::Screen => {}
        VideoSource::NewDisplay if supports(SCRCPY_FOR_NEW_DISPLAY) => {
            args.push(match opts.display_size {
                Some(size) => format!("--new-display={size}"),
                None => "--new-display".to_string(),
            })
        }
        VideoSource::Camera if supports(SCRCPY_FOR_CAMERA) => {
            args.push("--video-source=camera".to_string());
            if let Some(facing) = opts.camera_facing.filter(|_| supports(SCRCPY_FOR_CAMERA_FACING)) {
                args.push(format!("--camera-facing={}", facing.as_str()));
            }
        }
        _ => {}
    }
    if opts.h265 && supports(SCRCPY_FOR_H265) {
        args.push("--video-codec=h265".to_string());
    }
    if opts.lock_on_close
        && opts.video_source != VideoSource::Camera
        && supports(SCRCPY_FOR_LOCK_ON_CLOSE)
    {
        args.push("--power-off-on-close".to_string());
    }
    args
}

/// Oldest Android version (major) each optional mirror feature works on.
pub const ANDROID_FOR_CAMERA: u32 = 12;
pub const ANDROID_FOR_NEW_DISPLAY: u32 = 10;
pub const ANDROID_FOR_AUDIO: u32 = 11;

/// Major Android version from `ro.build.version.release` ("13" -> 13, "8.1.0" -> 8).
pub fn parse_android_major(release: &str) -> Option<u32> {
    release.trim().split('.').next()?.parse().ok()
}

/// The settings adjusted for one phone's Android version (`None` = unknown, nothing is
/// changed), with a note for each feature that phone can't use. Settings apply to every
/// phone, so one old phone must not stop its mirror from opening.
pub fn options_for_android(
    opts: &MirrorOptions,
    android: Option<u32>,
    audio_wanted: bool,
) -> (MirrorOptions, Vec<String>) {
    let mut out = opts.clone();
    let mut notes = Vec::new();
    let Some(v) = android else {
        return (out, notes);
    };
    match opts.video_source {
        VideoSource::Camera if v < ANDROID_FOR_CAMERA => {
            out.video_source = VideoSource::Screen;
            notes.push(format!(
                "Camera needs Android {ANDROID_FOR_CAMERA} or newer (this phone has {v}), so its screen is shown instead."
            ));
        }
        VideoSource::NewDisplay if v < ANDROID_FOR_NEW_DISPLAY => {
            out.video_source = VideoSource::Screen;
            notes.push(format!(
                "A second screen needs Android {ANDROID_FOR_NEW_DISPLAY} or newer (this phone has {v}), so its own screen is shown instead."
            ));
        }
        _ => {}
    }
    if audio_wanted && v < ANDROID_FOR_AUDIO {
        out.no_audio = true;
        notes.push(format!(
            "No sound: playing phone audio on the PC needs Android {ANDROID_FOR_AUDIO} or newer (this phone has {v})."
        ));
    }
    (out, notes)
}

/// The phone's major Android version, from the cached device properties.
fn android_major(serial: &str) -> Option<u32> {
    let adb = find_adb()?;
    parse_android_major(query_device_props(&adb, serial).android_version.as_deref()?)
}

/// True when the mirror will show a camera, so phone-screen options must be left out.
fn shows_camera(opts: &MirrorOptions, scrcpy: Option<(u32, u32)>) -> bool {
    opts.video_source == VideoSource::Camera
        && scrcpy.is_none_or(|v| v >= SCRCPY_FOR_CAMERA)
}

/// Oldest scrcpy that can pick the front or back camera (`--camera-facing`).
pub const SCRCPY_FOR_CAMERA_FACING: (u32, u32) = (2, 2);

impl VideoSource {
    /// Reads a "show" value from the CLI or MCP: `screen`, `second_screen` (or
    /// `second-screen`) or `camera`.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "screen" => Ok(VideoSource::Screen),
            "second_screen" | "new_display" => Ok(VideoSource::NewDisplay),
            "camera" => Ok(VideoSource::Camera),
            _ => Err(format!(
                "Unknown show value '{s}'. Use screen, second_screen or camera."
            )),
        }
    }
}

/// Which phone camera a camera view uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraFacing {
    Front,
    Back,
}

impl CameraFacing {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "front" => Ok(CameraFacing::Front),
            "back" => Ok(CameraFacing::Back),
            _ => Err(format!("Unknown camera facing '{s}'. Use front or back.")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CameraFacing::Front => "front",
            CameraFacing::Back => "back",
        }
    }
}

/// Size of a second screen in pixels, written `WIDTHxHEIGHT` (e.g. `1920x1080`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySize {
    pub width: u32,
    pub height: u32,
}

impl DisplaySize {
    /// Smallest and largest width or height accepted for a second screen.
    pub const MIN: u32 = 200;
    pub const MAX: u32 = 4096;

    pub fn parse(s: &str) -> Result<Self, String> {
        let bad = || format!("Screen size '{s}' isn't WIDTHxHEIGHT, like 1920x1080.");
        let lower = s.trim().to_ascii_lowercase();
        let (w, h) = lower.split_once('x').ok_or_else(bad)?;
        let width: u32 = w.trim().parse().map_err(|_| bad())?;
        let height: u32 = h.trim().parse().map_err(|_| bad())?;
        let range = Self::MIN..=Self::MAX;
        if !range.contains(&width) || !range.contains(&height) {
            return Err(format!(
                "Screen size '{s}' is out of range: width and height must each be {} to {}.",
                Self::MIN,
                Self::MAX
            ));
        }
        Ok(DisplaySize { width, height })
    }
}

impl std::fmt::Display for DisplaySize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// One-off changes to the saved mirror settings for a single start (CLI flags, MCP
/// arguments). `None` keeps what Settings says. Nothing here is saved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MirrorOverrides {
    pub video_source: Option<VideoSource>,
    pub h265: Option<bool>,
    pub lock_on_close: Option<bool>,
    pub camera_facing: Option<CameraFacing>,
    pub display_size: Option<DisplaySize>,
}

impl MirrorOverrides {
    pub fn apply(&self, opts: &mut MirrorOptions) {
        if let Some(v) = self.video_source {
            opts.video_source = v;
        }
        if let Some(v) = self.h265 {
            opts.h265 = v;
        }
        if let Some(v) = self.lock_on_close {
            opts.lock_on_close = v;
        }
        if let Some(v) = self.camera_facing {
            opts.camera_facing = Some(v);
        }
        if let Some(v) = self.display_size {
            opts.display_size = Some(v);
        }
    }

    /// Reads the MCP `start_mirror` arguments. `show` defaults to the phone screen, so an
    /// agent never gets a camera or second-screen window it didn't ask for; `h265` and
    /// `lock_on_close` follow Settings unless given.
    pub fn from_mcp_args(args: &serde_json::Value) -> Result<Self, String> {
        let text = |key: &str| -> Result<Option<&str>, String> {
            match args.get(key) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(v) => v.as_str().map(Some).ok_or_else(|| format!("'{key}' must be a string.")),
            }
        };
        let flag = |key: &str| -> Result<Option<bool>, String> {
            match args.get(key) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(v) => v.as_bool().map(Some).ok_or_else(|| format!("'{key}' must be true or false.")),
            }
        };
        let video_source = match text("show")? {
            Some(s) => VideoSource::parse(s)?,
            None => VideoSource::Screen,
        };
        let camera_facing = text("camera_facing")?.map(CameraFacing::parse).transpose()?;
        if camera_facing.is_some() && video_source != VideoSource::Camera {
            return Err("'camera_facing' only applies with show = \"camera\".".to_string());
        }
        let display_size = text("display_size")?.map(DisplaySize::parse).transpose()?;
        if display_size.is_some() && video_source != VideoSource::NewDisplay {
            return Err("'display_size' only applies with show = \"second_screen\".".to_string());
        }
        Ok(MirrorOverrides {
            video_source: Some(video_source),
            h265: flag("h265")?,
            lock_on_close: flag("lock_on_close")?,
            camera_facing,
            display_size,
        })
    }
}

/// Parses `scrcpy --version` output ("scrcpy 4.1 <https://...>") into (major, minor).
pub fn parse_scrcpy_version(first_line: &str) -> Option<(u32, u32)> {
    let ver = first_line.split_whitespace().nth(1)?;
    let mut parts = ver.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts
        .next()
        .map(|m| m.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    Some((major, minor))
}

/// Installed scrcpy version, asked once per scrcpy path and remembered for this process.
pub fn scrcpy_version() -> Option<(u32, u32)> {
    type Cached = Option<(PathBuf, Option<(u32, u32)>)>;
    static CACHE: Mutex<Cached> = Mutex::new(None);
    let path = find_scrcpy()?;
    if let Ok(cache) = CACHE.lock() {
        if let Some((p, v)) = cache.as_ref() {
            if *p == path {
                return *v;
            }
        }
    }
    let version = new_hidden_command(&path)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .and_then(parse_scrcpy_version)
        });
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((path, version));
    }
    version
}

impl Default for MirrorOptions {
    fn default() -> Self {
        Self {
            always_on_top: false,
            stay_awake: true,
            turn_screen_off: false,
            no_audio: false,
            borderless: false,
            max_size: None,
            max_fps: Some(60),
            bit_rate: None,
            auto_mirror_on_launch: false,
            card_previews: false,
            one_window: false,
            keyboard_uhid: false,
            wifi_optimize: true,
            auto_reconnect: true,
            device_aliases: HashMap::new(),
            device_notes: HashMap::new(),
            saved_wifi_hosts: Vec::new(),
            extra_args: Vec::new(),
            video_source: VideoSource::Screen,
            h265: false,
            lock_on_close: false,
            h264_phones: Vec::new(),
            h265_fallback: true,
            plain_keyboard_phones: Vec::new(),
            camera_facing: None,
            display_size: None,
            dismissed_set_aside: Vec::new(),
            check_updates: false,
            last_update_check: 0,
            asked_about_updates: false,
            locked_notes: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MirrorSession {
    pub serial: String,
    pub model: Option<String>,
    pub pid: u32,
    #[serde(default)]
    pub port: u16,
    pub started_at_unix: u64,
    pub window_title: String,
    pub log_path: String,
    /// The mirror shows a second screen (`--new-display`); its display number is read from
    /// the log when needed (see `display`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub second_screen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct SessionStore {
    sessions: HashMap<String, MirrorSession>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StartResult {
    pub serial: String,
    pub started: bool,
    pub already_running: bool,
    pub pid: Option<u32>,
    pub message: String,
    pub log_path: Option<String>,
    /// Why the mirror didn't start, read from the scrcpy log (only when it failed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<mirrorlog::FailureCode>,
    /// What the app can do about it (Try H.264, Show screen instead, Update scrcpy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<mirrorlog::FailureFix>,
}

impl StartResult {
    /// The reason a failed start gave, if it has one.
    pub fn failure(&self) -> Option<mirrorlog::MirrorFailure> {
        Some(mirrorlog::MirrorFailure {
            error_code: self.error_code?,
            message: self.message.clone(),
            fix: self.fix,
            detail: None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StopResult {
    pub serial: String,
    pub stopped: bool,
    pub pid: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BroadcastResult {
    pub serial: String,
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusReport {
    pub adb_path: Option<String>,
    pub scrcpy_path: Option<String>,
    pub screenshots_dir: String,
    pub devices: Vec<DeviceInfo>,
    pub sessions: Vec<MirrorSession>,
}

pub fn app_data_dir() -> PathBuf {
    // `%LOCALAPPDATA%\adb-mirror`; an empty or relative LOCALAPPDATA is ignored.
    let dir = brand::local_app_data_root().join(brand::DATA_DIR_NAME);
    create_dir_once(&dir);
    dir
}

/// `create_dir_all` once per process per folder (retried until it succeeds).
fn create_dir_once(dir: &Path) {
    static CREATED: OnceLock<Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    let created = CREATED.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    if created.lock().is_ok_and(|set| set.contains(dir)) {
        return;
    }
    if fs::create_dir_all(dir).is_ok() {
        if let Ok(mut set) = created.lock() {
            set.insert(dir.to_path_buf());
        }
    }
}

pub fn logs_dir() -> PathBuf {
    let dir = app_data_dir().join("logs");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn screenshots_dir() -> PathBuf {
    let base = env::var("USERPROFILE")
        .map(|u| PathBuf::from(u).join("Pictures").join(brand::SCREENSHOTS_DIR_NAME))
        .unwrap_or_else(|_| app_data_dir().join("screenshots"));
    let _ = fs::create_dir_all(&base);
    base
}

pub fn open_screenshots_folder() -> Result<PathBuf, String> {
    open_folder(screenshots_dir())
}

/// Opens the data folder (settings, automations, set-aside files) in Explorer.
pub fn open_data_folder() -> Result<PathBuf, String> {
    open_folder(app_data_dir())
}

fn open_folder(dir: PathBuf) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Failed to open folder: {e}"))?;
    }
    Ok(dir)
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn agent_pause_path() -> PathBuf {
    app_data_dir().join("agent_pause.json")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct AgentPauseState {
    paused: bool,
    reason: Option<String>,
}

/// Whether AI agents may run mutating tools (Human Takeover state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentPause {
    /// Agents may tap, type, install and run automations.
    Allowed,
    /// The human paused agents. Read-only tools keep working.
    Paused { reason: Option<String> },
    /// The pause file exists but cannot be read or parsed. Fails closed: treated as paused.
    Unreadable,
}

impl AgentPause {
    pub fn is_paused(&self) -> bool {
        !matches!(self, AgentPause::Allowed)
    }
}

/// Reason recorded when a brand-new profile starts with agents paused.
pub const FRESH_PROFILE_PAUSE_REASON: &str = "New install: agents start paused";

/// Files whose presence means the profile was used before agents started paused by
/// default. Such profiles keep their old behaviour (allowed) until the user pauses.
const EXISTING_PROFILE_FILES: &[&str] = &["config.json", "automations.json", "sessions.json"];

/// Current Human Takeover state. A fresh profile is paused (and the choice is written
/// down so it sticks); an unreadable or malformed pause file counts as paused.
pub fn agent_pause_state() -> AgentPause {
    agent_pause_state_in(&app_data_dir())
}

fn agent_pause_state_in(dir: &Path) -> AgentPause {
    let path = dir.join("agent_pause.json");
    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<AgentPauseState>(&text) {
            Ok(st) if st.paused => AgentPause::Paused { reason: st.reason },
            Ok(_) => AgentPause::Allowed,
            Err(_) => AgentPause::Unreadable,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if EXISTING_PROFILE_FILES.iter().any(|f| dir.join(f).exists()) {
                AgentPause::Allowed
            } else {
                let _ = write_agent_pause(&path, true, Some(FRESH_PROFILE_PAUSE_REASON));
                AgentPause::Paused {
                    reason: Some(FRESH_PROFILE_PAUSE_REASON.to_string()),
                }
            }
        }
        Err(_) => AgentPause::Unreadable,
    }
}

/// Returns true when the human operator has paused AI agent mutating actions (Human Takeover).
/// Fails closed: a malformed or unreadable pause file also returns true.
pub fn is_agent_paused() -> bool {
    agent_pause_state().is_paused()
}

pub fn set_agent_paused(paused: bool, reason: Option<&str>) -> Result<(), String> {
    write_agent_pause(&agent_pause_path(), paused, reason)
}

fn write_agent_pause(path: &Path, paused: bool, reason: Option<&str>) -> Result<(), String> {
    let st = AgentPauseState {
        paused,
        reason: reason.map(str::to_string),
    };
    let json = serde_json::to_string_pretty(&st).map_err(|e| e.to_string())?;
    atomic_write(path, json.as_bytes())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let val = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
        out.push((val(pair[0])? << 4) | val(pair[1])?);
    }
    Some(out)
}

#[cfg(windows)]
pub(crate) fn encrypt_note_dpapi(plain: &str) -> String {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    if plain.starts_with("dpapi:") {
        return plain.to_string();
    }
    let bytes = plain.as_bytes();
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    unsafe {
        let ok = CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok != 0 && !output.pbData.is_null() {
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
            let encoded = format!("dpapi:{}", hex_encode(slice));
            LocalFree(output.pbData as _);
            return encoded;
        }
    }
    plain.to_string()
}

#[cfg(not(windows))]
pub(crate) fn encrypt_note_dpapi(plain: &str) -> String {
    plain.to_string()
}

/// Decrypts a saved note. `None` when it can't be decrypted (for example a profile copied
/// from another Windows account): the caller keeps the stored text so it isn't lost.
#[cfg(windows)]
pub(crate) fn decrypt_note_dpapi(stored: &str) -> Option<String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let Some(hex_part) = stored.strip_prefix("dpapi:") else {
        // Backward-compatible with existing plaintext notes
        return Some(stored.to_string());
    };
    let cipher = hex_decode(hex_part)?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    unsafe {
        let ok = CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok != 0 && !output.pbData.is_null() {
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
            let plain = String::from_utf8_lossy(slice).to_string();
            LocalFree(output.pbData as _);
            return Some(plain);
        }
    }
    None
}

#[cfg(not(windows))]
pub(crate) fn decrypt_note_dpapi(stored: &str) -> Option<String> {
    Some(stored.to_string())
}

pub fn sessions_path() -> PathBuf {
    app_data_dir().join("sessions.json")
}

pub fn load_config() -> MirrorOptions {
    load_config_from(&config_path())
}

/// Reads settings from `path`. A file that can't be read is moved aside (see
/// [`read_data_file`]) and defaults are used, so the next save can't overwrite it.
pub(crate) fn load_config_from(path: &Path) -> MirrorOptions {
    let mut cfg = match read_data_file::<MirrorOptions>(path, "Settings", "default settings are in use") {
        DataFile::Loaded(cfg) => cfg,
        DataFile::Missing | DataFile::SetAside { .. } => MirrorOptions::default(),
    };
    let stored = std::mem::take(&mut cfg.device_notes);
    for (serial, val) in stored {
        match decrypt_note_dpapi(&val) {
            Some(plain) => {
                cfg.device_notes.insert(serial, unescape_note(plain));
            }
            None => {
                cfg.locked_notes.insert(serial, val);
            }
        }
    }
    cfg
}

pub fn save_config(opts: &MirrorOptions) -> Result<(), String> {
    save_config_to(&config_path(), opts)
}

pub(crate) fn save_config_to(path: &Path, opts: &MirrorOptions) -> Result<(), String> {
    let mut disk = opts.clone();
    for val in disk.device_notes.values_mut() {
        if !val.trim().is_empty() {
            *val = note_for_disk(val)?;
        }
    }
    // Notes this Windows account can't decrypt are written back as they were.
    for (serial, val) in &opts.locked_notes {
        disk.device_notes
            .entry(serial.clone())
            .or_insert_with(|| val.clone());
    }
    let json = serde_json::to_string_pretty(&disk).map_err(|e| e.to_string())?;
    check_before_overwrite::<MirrorOptions>(path, "Settings")?;
    atomic_write(path, json.as_bytes())
}

/// Put in front of a note that itself starts with `dpapi:` (or with this marker) before it
/// is encrypted, so it isn't mistaken for already-encrypted text. Removed after decrypting.
const NOTE_ESCAPE: char = '\u{1}';

fn escape_note(plain: &str) -> String {
    if plain.starts_with("dpapi:") || plain.starts_with(NOTE_ESCAPE) {
        format!("{NOTE_ESCAPE}{plain}")
    } else {
        plain.to_string()
    }
}

fn unescape_note(plain: String) -> String {
    match plain.strip_prefix(NOTE_ESCAPE) {
        Some(rest) => rest.to_string(),
        None => plain,
    }
}

/// The text saved in `config.json` for a note: encrypted with DPAPI on Windows. An error
/// when it couldn't be encrypted, so a PIN is never written in plain text.
fn note_for_disk(plain: &str) -> Result<String, String> {
    check_note_encrypted(encrypt_note_dpapi(&escape_note(plain)))
}

/// `stored` is what `encrypt_note_dpapi` returned for an escaped note, which never starts
/// with `dpapi:` itself, so the prefix means it really was encrypted.
fn check_note_encrypted(stored: String) -> Result<String, String> {
    if cfg!(windows) && !stored.starts_with("dpapi:") {
        return Err("Couldn't encrypt the PIN/note with Windows DPAPI, so it wasn't saved.".to_string());
    }
    Ok(stored)
}

// ── Data files that can't be read ─────────────────────────────────────────────────────
//
// A settings or automations file that fails to load is never overwritten: it is renamed to
// `<name>.unreadable-<UTC time>` in the same folder, the app carries on with defaults, and
// a warning says where the old file went (GUI banner, CLI stderr and `--json` "warnings").

/// Marker in the name of a data file that MirrorPilot couldn't read and kept aside.
pub const UNREADABLE_MARK: &str = ".unreadable-";

/// A data file this process couldn't read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DataWarning {
    pub message: String,
    /// File name it was kept under, or `None` when it couldn't be moved (it is then left
    /// alone and saves to it are refused).
    pub kept_as: Option<String>,
}

static DATA_WARNINGS: Mutex<Vec<DataWarning>> = Mutex::new(Vec::new());

/// Takes the data-file warnings this process has collected so far.
pub fn take_data_warnings() -> Vec<DataWarning> {
    DATA_WARNINGS
        .lock()
        .map(|mut w| std::mem::take(&mut *w))
        .unwrap_or_default()
}

/// The warnings collected so far, without taking them (tests run in parallel).
#[cfg(test)]
pub(crate) fn data_warnings_snapshot() -> Vec<DataWarning> {
    DATA_WARNINGS.lock().map(|w| w.clone()).unwrap_or_default()
}

fn push_data_warning(w: DataWarning) {
    if let Ok(mut list) = DATA_WARNINGS.lock() {
        if !list.contains(&w) {
            applog::warn(&w.message);
            list.push(w);
        }
    }
}

/// Names of set-aside (unreadable) files in the data folder, oldest first.
pub fn set_aside_data_files() -> Vec<String> {
    set_aside_files_in(&app_data_dir())
}

#[cfg(test)]
pub(crate) fn set_aside_data_files_in_for_tests(dir: &Path) -> Vec<String> {
    set_aside_files_in(dir)
}

fn set_aside_files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.contains(UNREADABLE_MARK))
                .collect()
        })
        .unwrap_or_default();
    names.sort_by(|a, b| {
        let stamp = |n: &str| n.split(UNREADABLE_MARK).nth(1).unwrap_or("").to_string();
        stamp(a).cmp(&stamp(b)).then(a.cmp(b))
    });
    names
}

/// UTC time as `YYYYMMDD-HHMMSS`, for file names.
fn file_stamp(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let secs = unix % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

/// Renames `path` to `<name>.unreadable-<UTC time>` (with `-2`, `-3`... if taken).
fn set_aside_unreadable(path: &Path) -> Result<PathBuf, String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad file name")?
        .to_string();
    let base = format!("{name}{UNREADABLE_MARK}{}", file_stamp(now_unix()));
    let mut dest = path.with_file_name(&base);
    let mut n = 2;
    while dest.exists() {
        dest = path.with_file_name(format!("{base}-{n}"));
        n += 1;
    }
    fs::rename(path, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// What [`read_data_file`] found.
pub(crate) enum DataFile<T> {
    /// No file yet (fresh profile).
    Missing,
    Loaded(T),
    /// The file couldn't be read or parsed. It was moved to `kept` (or left where it was
    /// if even that failed) and a [`DataWarning`] was recorded.
    SetAside {
        #[allow(dead_code)]
        kept: Option<PathBuf>,
    },
}

/// Reads a JSON data file, retrying briefly on I/O errors (another process may be
/// replacing it). A file that still can't be read or parsed is moved aside, never deleted.
pub(crate) fn read_data_file<T: serde::de::DeserializeOwned>(
    path: &Path,
    what: &str,
    fallback: &str,
) -> DataFile<T> {
    let mut error = String::new();
    for attempt in 0..3 {
        match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<T>(&bytes) {
                Ok(v) => return DataFile::Loaded(v),
                Err(e) => {
                    error = e.to_string();
                    break;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return DataFile::Missing,
            Err(e) => {
                error = e.to_string();
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(40));
                }
            }
        }
    }
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kept = set_aside_unreadable(path).ok();
    let kept_as = kept
        .as_ref()
        .and_then(|k| k.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    let message = match &kept_as {
        Some(k) => format!(
            "{what} file {file} couldn't be read ({error}). It was kept as {k} in the data folder, and {fallback}."
        ),
        None => format!(
            "{what} file {file} couldn't be read ({error}) and couldn't be moved aside. It was left as it is, {fallback}, and changes won't be saved until it is fixed or removed."
        ),
    };
    push_data_warning(DataWarning { message, kept_as });
    DataFile::SetAside { kept }
}

/// Before replacing a data file: returns its current bytes when it is valid, `None` when
/// there is none, and moves it aside first when it isn't valid. Refuses (Err) when an
/// unreadable file can't be moved, so it is never overwritten.
pub(crate) fn check_before_overwrite<T: serde::de::DeserializeOwned>(
    path: &Path,
    what: &str,
) -> Result<Option<Vec<u8>>, String> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "{what} not saved: the current file couldn't be read ({e}), so it was left untouched."
            ))
        }
    };
    if serde_json::from_slice::<T>(&bytes).is_ok() {
        return Ok(Some(bytes));
    }
    match read_data_file::<T>(path, what, "the new version is saved in its place") {
        DataFile::SetAside { kept: Some(_) } | DataFile::Missing => Ok(None),
        DataFile::Loaded(_) => Ok(Some(bytes)),
        DataFile::SetAside { kept: None } => Err(format!(
            "{what} not saved: the current file can't be read or moved aside, so it was left untouched."
        )),
    }
}

pub fn set_device_alias(serial: &str, alias: Option<&str>) -> Result<Option<String>, String> {
    let mut cfg = load_config();
    let cleaned = alias
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match &cleaned {
        Some(name) => {
            cfg.device_aliases.insert(serial.to_string(), name.clone());
        }
        None => {
            cfg.device_aliases.remove(serial);
        }
    }
    save_config(&cfg)?;
    Ok(cleaned)
}

pub fn set_device_note(serial: &str, note: Option<&str>) -> Result<Option<String>, String> {
    let mut cfg = load_config();
    let cleaned = note
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match &cleaned {
        Some(text) => {
            cfg.device_notes.insert(serial.to_string(), text.clone());
        }
        None => {
            cfg.device_notes.remove(serial);
        }
    }
    cfg.locked_notes.remove(serial);
    save_config(&cfg)?;
    Ok(cleaned)
}

pub fn get_device_note(serial: &str) -> Option<String> {
    load_config().device_notes.get(serial).cloned()
}

pub fn remember_wifi_host(addr: &str) {
    let trimmed = addr.trim();
    if trimmed.is_empty() {
        return;
    }
    let normalized = if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:5555")
    };
    let mut cfg = load_config();
    if !cfg.saved_wifi_hosts.iter().any(|h| h == &normalized) {
        cfg.saved_wifi_hosts.insert(0, normalized);
        cfg.saved_wifi_hosts.truncate(12);
        let _ = save_config(&cfg);
    }
}

pub fn forget_wifi_host(addr: &str) {
    let mut cfg = load_config();
    cfg.saved_wifi_hosts.retain(|h| h != addr);
    let _ = save_config(&cfg);
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    Ok(())
}

/// Temporarily disables handle inheritance on the current process's stdin/stdout/stderr
/// while spawning detached long-lived children (`scrcpy`, `adb-mirror-gui`), so redirected
/// caller pipes (PowerShell `| ConvertFrom-Json`, Python `subprocess`, MCP stdio) never hang
/// waiting for EOF after `adb-mirror.exe` exits.
#[cfg(windows)]
struct NoInheritStdHandlesGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    saved: Vec<(*mut std::ffi::c_void, u32)>,
}

#[cfg(windows)]
impl NoInheritStdHandlesGuard {
    fn acquire() -> Self {
        use windows_sys::Win32::Foundation::{
            GetHandleInformation, SetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };

        static SPAWN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        let lock = SPAWN_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let mut saved = Vec::with_capacity(3);
        unsafe {
            for std_id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                let h = GetStdHandle(std_id);
                if h.is_null() || h == INVALID_HANDLE_VALUE {
                    continue;
                }
                let mut flags: u32 = 0;
                if GetHandleInformation(h, &mut flags) != 0
                    && (flags & HANDLE_FLAG_INHERIT) != 0
                    && SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) != 0
                {
                    saved.push((h, HANDLE_FLAG_INHERIT));
                }
            }
        }
        Self { _lock: lock, saved }
    }
}

#[cfg(windows)]
impl Drop for NoInheritStdHandlesGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
        unsafe {
            for &(h, mask) in &self.saved {
                let _ = SetHandleInformation(h, HANDLE_FLAG_INHERIT, mask);
            }
        }
    }
}

#[cfg(not(windows))]
struct NoInheritStdHandlesGuard;

#[cfg(not(windows))]
impl NoInheritStdHandlesGuard {
    fn acquire() -> Self {
        Self
    }
}

pub(crate) fn new_hidden_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn search_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in path_search_dirs(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The folders in a PATH value worth searching. Empty and relative entries (a trailing `;`,
/// `.`) are skipped: they would find a program in the current folder.
fn path_search_dirs(path_var: &std::ffi::OsStr) -> Vec<PathBuf> {
    env::split_paths(path_var)
        .filter(|dir| dir.is_absolute())
        .collect()
}

fn search_winget_packages(prefix: &str, exe_name: &str) -> Option<PathBuf> {
    let local = env::var("LOCALAPPDATA")
        .ok()
        .filter(|l| Path::new(l).is_absolute())?;
    let pkg_root = PathBuf::from(local)
        .join("Microsoft")
        .join("WinGet")
        .join("Packages");
    let entries = fs::read_dir(pkg_root).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name
            .to_ascii_lowercase()
            .starts_with(&prefix.to_ascii_lowercase())
        {
            continue;
        }
        let path = entry.path();
        let direct = path.join(exe_name);
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(sub_entries) = fs::read_dir(&path) {
            let found: Vec<PathBuf> = sub_entries
                .flatten()
                .map(|sub| sub.path().join(exe_name))
                .filter(|candidate| candidate.is_file())
                .collect();
            if let Some(best) = newest_versioned_folder(found) {
                return Some(best);
            }
        }
    }
    None
}

/// Returns the path `search` found earlier if it is still a file; otherwise searches again
/// and remembers the result (also when nothing was found, so the next call searches again).
fn cached_tool_path(
    cache: &'static OnceLock<Mutex<Option<PathBuf>>>,
    search: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    let slot = cache.get_or_init(|| Mutex::new(None));
    if let Some(p) = slot.lock().ok().and_then(|g| g.clone()) {
        if p.is_file() {
            return Some(p);
        }
    }
    let found = search();
    if let Ok(mut g) = slot.lock() {
        *g = found.clone();
    }
    found
}

/// Version in a folder name such as `scrcpy-win64-v3.3.1` → `[3, 3, 1]`.
fn folder_version(name: &str) -> Option<Vec<u32>> {
    name.rsplit(['-', '_', ' ']).find_map(|seg| {
        let seg = seg.strip_prefix(['v', 'V']).unwrap_or(seg);
        if !seg.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let parts: Vec<u32> = seg
            .split('.')
            .map_while(|p| {
                let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().ok()
            })
            .collect();
        (!parts.is_empty()).then_some(parts)
    })
}

/// Of several copies of a program (`<folder>\<exe>`), the one whose folder name has the highest
/// version; the first one when no folder name has a version.
fn newest_versioned_folder(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    let version = |p: &PathBuf| {
        p.parent()
            .and_then(|d| d.file_name())
            .and_then(|n| folder_version(&n.to_string_lossy()))
    };
    let newest = candidates
        .iter()
        .filter_map(|p| version(p).map(|v| (v, p)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, p)| p.clone());
    newest.or_else(|| candidates.into_iter().next())
}

pub fn find_scrcpy() -> Option<PathBuf> {
    if let Ok(custom) = env::var("SCRCPY_PATH") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    static FOUND: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    cached_tool_path(&FOUND, search_scrcpy)
}

fn search_scrcpy() -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "scrcpy.exe"
    } else {
        "scrcpy"
    };
    if let Some(p) = search_in_path(exe) {
        return Some(p);
    }
    if cfg!(windows) {
        if let Some(p) = search_winget_packages("Genymobile.scrcpy", exe) {
            return Some(p);
        }
    }
    None
}

pub fn find_adb() -> Option<PathBuf> {
    if let Ok(custom) = env::var("ADB_PATH") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    static FOUND: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    cached_tool_path(&FOUND, search_adb)
}

fn search_adb() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
    if let Some(p) = search_in_path(exe) {
        return Some(p);
    }
    if cfg!(windows) {
        if let Some(p) = search_winget_packages("Google.PlatformTools", exe) {
            return Some(p);
        }
        if let Some(scrcpy) = find_scrcpy() {
            if let Some(parent) = scrcpy.parent() {
                let bundled = parent.join(exe);
                if bundled.is_file() {
                    return Some(bundled);
                }
            }
        }
    }
    None
}

pub fn is_scrcpy_pid_alive(pid: u32) -> bool {
    is_pid_alive_with_image(pid, "scrcpy")
}

/// True when `pid` is a running `adb-mirror` / `mirrorpilot` CLI (MCP server) process.
pub fn is_mirror_cli_pid_alive(pid: u32) -> bool {
    is_pid_alive_with_image(pid, "mirror")
}

/// True when `pid` is a running MirrorPilot (or ADB Mirror) desktop app.
pub fn is_mirror_gui_pid_alive(pid: u32) -> bool {
    is_pid_alive_with_image(pid, "mirror") && is_pid_alive_with_image(pid, "-gui")
}

/// Process is running and its image path contains `needle`, which guards against PID reuse.
/// False when the path can't be read.
#[cfg(windows)]
fn is_pid_alive_with_image(pid: u32, needle: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const STILL_ACTIVE: u32 = 259;

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        if ok == 0 || exit_code != STILL_ACTIVE {
            CloseHandle(handle);
            return false;
        }
        // Room for the longest Windows path (32767 characters).
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let name_ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if name_ok == 0 {
            // Can't tell what it is: don't treat a stranger that reused the PID as ours.
            return false;
        }
        let len = (len as usize).min(buf.len());
        let image = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
        image.contains(needle)
    }
}

#[cfg(not(windows))]
fn is_pid_alive_with_image(pid: u32, _needle: &str) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(windows)]
fn terminate_scrcpy_pid(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    if !is_scrcpy_pid_alive(pid) {
        return Ok(());
    }

    // Send WM_CLOSE first so scrcpy cleanly disconnects scrcpy-server, restores stay-awake,
    // and flushes/finalizes any active --record MP4/MKV file before exiting.
    struct CloseCtx {
        pid: u32,
        posted: bool,
    }
    unsafe extern "system" fn close_enum(hwnd: HWND, lparam: LPARAM) -> i32 {
        let ctx = &mut *(lparam as *mut CloseCtx);
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if wpid == ctx.pid && PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0 {
            ctx.posted = true;
        }
        1
    }

    unsafe {
        let handle = OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if handle.is_null() {
            return Err(format!("Could not open process {pid}"));
        }

        let mut ctx = CloseCtx { pid, posted: false };
        EnumWindows(Some(close_enum), (&mut ctx as *mut CloseCtx) as LPARAM);
        // A window shown in the all-phones window isn't a top-level window.
        if let Some(docked) = gridview::docked_window(pid) {
            ctx.posted |= PostMessageW(docked as HWND, WM_CLOSE, 0, 0) != 0;
        }
        if ctx.posted {
            // WAIT_OBJECT_0 == 0
            if WaitForSingleObject(handle, 1500) == 0 {
                CloseHandle(handle);
                return Ok(());
            }
        }

        let res = TerminateProcess(handle, 0);
        CloseHandle(handle);
        if res == 0 && is_scrcpy_pid_alive(pid) {
            return Err(format!("Failed to terminate process {pid}"));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn terminate_scrcpy_pid(pid: u32) -> Result<(), String> {
    let _ = Command::new("kill").arg(pid.to_string()).status();
    Ok(())
}

fn load_sessions_pruned() -> SessionStore {
    let mut store: SessionStore = fs::read_to_string(sessions_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let before = store.sessions.len();
    store
        .sessions
        .retain(|_, session| is_scrcpy_pid_alive(session.pid));
    if store.sessions.len() != before {
        let _ = save_sessions(&store);
    }
    store
}

fn save_sessions(store: &SessionStore) -> Result<(), String> {
    let json = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    atomic_write(&sessions_path(), json.as_bytes())
}

pub fn active_sessions() -> Vec<MirrorSession> {
    let mut list: Vec<MirrorSession> = load_sessions_pruned().sessions.into_values().collect();
    list.sort_by_key(|s| s.started_at_unix);
    list
}

#[derive(Clone, Default)]
struct CachedDeviceProps {
    android_version: Option<String>,
    screen_size: Option<(u32, u32)>,
    battery_level: Option<u8>,
    battery_charging: bool,
    battery_checked_at: Option<std::time::Instant>,
}

fn device_props_cache() -> &'static Mutex<HashMap<String, CachedDeviceProps>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedDeviceProps>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn parse_battery_info(output: &str) -> (Option<u8>, bool) {
    let mut level = None;
    let mut charging = false;
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("level:") {
            if let Ok(v) = rest.trim().parse::<u8>() {
                level = Some(v.min(100));
            }
        } else if trimmed == "AC powered: true"
            || trimmed == "USB powered: true"
            || trimmed == "Wireless powered: true"
            || trimmed == "status: 2"
        {
            charging = true;
        }
    }
    (level, charging)
}

fn parse_wm_size(output: &str) -> Option<(u32, u32)> {
    // Prefer "Override size:" if present, otherwise "Physical size:"
    let mut physical = None;
    for line in output.lines() {
        let trimmed = line.trim();
        // A line without "WxH" is skipped, not the end of the parse.
        let dims = trimmed.rsplit(':').next().unwrap_or("").trim();
        let mut parts = dims.split('x');
        let w = parts.next().and_then(|v| v.trim().parse::<u32>().ok());
        let h = parts.next().and_then(|v| v.trim().parse::<u32>().ok());
        if let (Some(w), Some(h)) = (w, h) {
            if w > 0 && h > 0 {
                if trimmed.to_ascii_lowercase().starts_with("override") {
                    return Some((w, h));
                }
                physical = Some((w, h));
            }
        }
    }
    physical
}

fn cached_device_props(serial: &str) -> CachedDeviceProps {
    device_props_cache()
        .lock()
        .ok()
        .and_then(|g| g.get(serial).cloned())
        .unwrap_or_default()
}

fn battery_is_fresh(props: &CachedDeviceProps) -> bool {
    props
        .battery_checked_at
        .map(|t| t.elapsed() < Duration::from_secs(15))
        .unwrap_or(false)
}

/// True when `query_device_props` would return these cached values without running adb.
fn device_props_are_fresh(props: &CachedDeviceProps) -> bool {
    props.android_version.is_some() && props.screen_size.is_some() && battery_is_fresh(props)
}

fn query_wm_size(adb: &Path, serial: &str) -> Option<(u32, u32)> {
    new_hidden_command(adb)
        .args(["-s", serial, "shell", "wm", "size"])
        .output()
        .ok()
        .and_then(|out| {
            if out.status.success() {
                parse_wm_size(&String::from_utf8_lossy(&out.stdout))
            } else {
                None
            }
        })
}

fn query_device_props(adb: &Path, serial: &str) -> CachedDeviceProps {
    let existing = cached_device_props(serial);

    let battery_fresh = battery_is_fresh(&existing);

    if device_props_are_fresh(&existing) {
        return existing;
    }

    let android_version = if existing.android_version.is_some() {
        existing.android_version
    } else {
        new_hidden_command(adb)
            .args(["-s", serial, "shell", "getprop", "ro.build.version.release"])
            .output()
            .ok()
            .and_then(|out| {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
                None
            })
    };

    let screen_size = if existing.screen_size.is_some() {
        existing.screen_size
    } else {
        query_wm_size(adb, serial)
    };

    let (battery_level, battery_charging, battery_checked_at) = if battery_fresh {
        (
            existing.battery_level,
            existing.battery_charging,
            existing.battery_checked_at,
        )
    } else {
        let (lvl, chg) = new_hidden_command(adb)
            .args(["-s", serial, "shell", "dumpsys", "battery"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| parse_battery_info(&String::from_utf8_lossy(&out.stdout)))
            .unwrap_or((existing.battery_level, existing.battery_charging));
        (lvl, chg, Some(std::time::Instant::now()))
    };

    let props = CachedDeviceProps {
        android_version,
        screen_size,
        battery_level,
        battery_charging,
        battery_checked_at,
    };

    if let Ok(mut guard) = device_props_cache().lock() {
        guard.insert(serial.to_string(), props.clone());
    }
    props
}

/// The phone's screen size: the cached one, or else only `wm size` (cached for next time).
pub fn query_screen_size(serial: &str) -> Option<(u32, u32)> {
    let adb = find_adb()?;
    if let Some(size) = cached_device_props(serial).screen_size {
        return Some(size);
    }
    let size = query_wm_size(&adb, serial)?;
    if let Ok(mut guard) = device_props_cache().lock() {
        guard.entry(serial.to_string()).or_default().screen_size = Some(size);
    }
    Some(size)
}

/// Screen size per serial (1080x2340 when unknown), looked up for all phones at once.
fn screen_sizes(serials: &[String]) -> HashMap<String, (u32, u32)> {
    let size_of = |s: &String| (s.clone(), query_screen_size(s).unwrap_or((1080, 2340)));
    if serials.len() <= 1 {
        return serials.iter().map(size_of).collect();
    }
    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|s| scope.spawn(move || size_of(s)))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

fn infer_transport(serial: &str) -> Transport {
    if serial.starts_with("emulator-") {
        Transport::Emulator
    } else if serial.contains(':') || serial.contains("_adb-tls-connect") {
        Transport::Wifi
    } else {
        Transport::Usb
    }
}

pub fn list_devices() -> Result<Vec<DeviceInfo>, String> {
    let adb = find_adb().ok_or_else(|| {
        "adb executable not found in PATH or WinGet packages. Please install Android Platform Tools."
            .to_string()
    })?;

    let output = new_hidden_command(&adb)
        .args(["devices", "-l"])
        .output()
        .map_err(|e| format!("Failed to run adb: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "adb devices failed".to_string()
        } else {
            stderr
        });
    }

    let sessions = load_sessions_pruned().sessions;
    let cfg = load_config();
    let aliases = cfg.device_aliases;
    let notes = cfg.device_notes;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut devices = Vec::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let serial = match parts.next() {
            Some(s) => s.to_string(),
            None => continue,
        };
        let state = match parts.next() {
            Some(s) => s.to_string(),
            None => continue,
        };

        let mut model = None;
        let mut product = None;
        let mut device_name = None;
        let mut transport_id = None;

        for token in parts {
            if let Some(val) = token.strip_prefix("model:") {
                model = Some(val.replace('_', " "));
            } else if let Some(val) = token.strip_prefix("product:") {
                product = Some(val.to_string());
            } else if let Some(val) = token.strip_prefix("device:") {
                device_name = Some(val.to_string());
            } else if let Some(val) = token.strip_prefix("transport_id:") {
                transport_id = Some(val.to_string());
            }
        }

        let online = state == "device";
        let mirror_pid = sessions.get(&serial).map(|s| s.pid);
        // Read from the mirror's log once, then kept: nothing for a plain mirror.
        let second_screen = sessions
            .get(&serial)
            .and_then(|s| display::of_session(s, false));
        let transport = infer_transport(&serial);
        let alias = aliases.get(&serial).cloned();
        let has_note = notes
            .get(&serial)
            .map(|n| !n.trim().is_empty())
            .unwrap_or(false);

        devices.push(DeviceInfo {
            serial,
            state,
            online,
            alias,
            has_note,
            model,
            product,
            device_name,
            transport_id,
            transport,
            android_version: None,
            screen_size: None,
            battery_level: None,
            battery_charging: false,
            mirroring: mirror_pid.is_some(),
            mirror_pid,
            second_screen,
        });
    }

    // Fetch Android version & screen resolution in parallel for online devices
    // (a thread only for phones whose cached values are not fresh).
    let mut ready = Vec::new();
    let mut handles = Vec::new();
    for (idx, d) in devices.iter().enumerate().filter(|(_, d)| d.online) {
        let cached = cached_device_props(&d.serial);
        if device_props_are_fresh(&cached) {
            ready.push((idx, cached));
            continue;
        }
        let adb_clone = adb.clone();
        let serial_clone = d.serial.clone();
        handles.push(thread::spawn(move || {
            (idx, query_device_props(&adb_clone, &serial_clone))
        }));
    }
    ready.extend(handles.into_iter().filter_map(|h| h.join().ok()));

    for (idx, props) in ready {
        if let Some(dev) = devices.get_mut(idx) {
            dev.android_version = props.android_version;
            dev.screen_size = props.screen_size;
            dev.battery_level = props.battery_level;
            dev.battery_charging = props.battery_charging;
        }
    }

    Ok(devices)
}

/// Serials of the online phones (state `device`), in `adb devices` order: the same phones
/// and order as `list_devices()` with `online`, without the per-phone queries and files.
pub fn online_serials() -> Result<Vec<String>, String> {
    let adb = find_adb().ok_or_else(|| {
        "adb executable not found in PATH or WinGet packages. Please install Android Platform Tools."
            .to_string()
    })?;
    let output = new_hidden_command(&adb)
        .args(["devices", "-l"])
        .output()
        .map_err(|e| format!("Failed to run adb: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "adb devices failed".to_string()
        } else {
            stderr
        });
    }
    Ok(parse_online_serials(&String::from_utf8_lossy(&output.stdout)))
}

/// The line rules of `list_devices`, keeping only serials whose state is `device`.
fn parse_online_serials(stdout: &str) -> Vec<String> {
    let mut serials = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }
        let mut parts = line.split_whitespace();
        if let (Some(serial), Some("device")) = (parts.next(), parts.next()) {
            serials.push(serial.to_string());
        }
    }
    serials
}

pub fn get_status() -> Result<StatusReport, String> {
    let devices = list_devices()?;
    let sessions = active_sessions();
    Ok(StatusReport {
        adb_path: find_adb().map(|p| p.display().to_string()),
        scrcpy_path: find_scrcpy().map(|p| p.display().to_string()),
        screenshots_dir: screenshots_dir().display().to_string(),
        devices,
        sessions,
    })
}

pub(crate) fn sanitize_filename(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn log_path_for_serial(serial: &str) -> PathBuf {
    logs_dir().join(format!("{}.log", sanitize_filename(serial)))
}

/// Returns true if the device's latest scrcpy log ended with an unexpected device disconnect
/// (e.g. Xiaomi HyperOS lockscreen unlock reset or brief Wi-Fi drop) rather than the user
/// manually closing the scrcpy window, or a failure that starting again won't fix.
pub fn last_session_disconnected_unexpectedly(serial: &str) -> bool {
    last_mirror_failure(serial).is_some_and(|f| f.retry_helps())
}

/// Why the phone's last mirror failed or stopped, read from its scrcpy log. `None` when
/// the log shows no error (closed by the user, or stopped by MirrorPilot).
pub fn last_mirror_failure(serial: &str) -> Option<mirrorlog::MirrorFailure> {
    mirrorlog::classify_file(&log_path_for_serial(serial))
}

/// The scrcpy logs of the phone's last two starts (newest first) that exist.
pub fn mirror_log_paths(serial: &str) -> Vec<PathBuf> {
    let now = log_path_for_serial(serial);
    let prev = mirrorlog::previous_log_path(&now);
    [now, prev].into_iter().filter(|p| p.is_file()).collect()
}

/// Opens the phone's latest scrcpy log (or the previous one) in the default text editor.
pub fn open_mirror_log(serial: &str) -> Result<PathBuf, String> {
    let path = mirror_log_paths(serial)
        .into_iter()
        .next()
        .ok_or_else(|| "This phone has no mirror log yet.".to_string())?;
    open_file(&path)?;
    Ok(path)
}

/// Opens a file with the app Windows uses for its type (Notepad for `.log`).
pub fn open_file(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("notepad.exe");
        c.arg(path);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't open {}: {e}", path.display()))
}

/// Opens a PowerShell window that updates scrcpy with WinGet (the user sees it run).
#[cfg(windows)]
pub fn launch_scrcpy_update() -> Result<(), String> {
    Command::new("powershell.exe")
        .args([
            "-NoExit",
            "-Command",
            "winget upgrade -e --id Genymobile.scrcpy --accept-package-agreements --accept-source-agreements; if ($LASTEXITCODE -ne 0) { winget install -e --id Genymobile.scrcpy --accept-package-agreements --accept-source-agreements }; Write-Host 'Done. Start the mirror again.' -ForegroundColor Green",
        ])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't start WinGet: {e}"))
}

#[cfg(not(windows))]
pub fn launch_scrcpy_update() -> Result<(), String> {
    Err("Updating scrcpy from the app needs WinGet (Windows).".to_string())
}

/// Remembers that `serial` can't do H.265 (saved in Settings), so its next mirror uses H.264.
pub fn remember_h264_phone(serial: &str) -> Result<(), String> {
    let mut cfg = load_config();
    if cfg.h264_phones.iter().any(|s| s == serial) {
        return Ok(());
    }
    cfg.h264_phones.push(serial.to_string());
    cfg.h264_phones.sort();
    save_config(&cfg)
}

/// Whether `serial`'s mirror asks for the virtual keyboard: "Type with your PC keyboard" is
/// on and the device isn't on the list of those that couldn't make one.
fn uhid_keyboard_for(opts: &MirrorOptions, serial: &str) -> bool {
    opts.keyboard_uhid && !opts.plain_keyboard_phones.iter().any(|s| s == serial)
}

/// Remembers that `serial` can't make the virtual keyboard (saved in Settings), so its next
/// mirror types the normal way.
pub fn remember_plain_keyboard_phone(serial: &str) -> Result<(), String> {
    let mut cfg = load_config();
    if cfg.plain_keyboard_phones.iter().any(|s| s == serial) {
        return Ok(());
    }
    cfg.plain_keyboard_phones.push(serial.to_string());
    cfg.plain_keyboard_phones.sort();
    save_config(&cfg)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn allocate_port_range(store: &SessionStore, serial: &str) -> (u16, u16) {
    let used_ports: std::collections::HashSet<u16> =
        store.sessions.values().map(|s| s.port).collect();

    // Deterministic starting slot from serial so each device prefers its own port range
    let hash: usize = serial
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    let start_slot = hash % 120;

    for offset in 0..120 {
        let slot = (start_slot + offset) % 120;
        let base = 27200u16 + (slot as u16) * 10;
        if used_ports.contains(&base) {
            continue;
        }
        // Verify the base port is actually free on localhost right now
        if std::net::TcpListener::bind(("127.0.0.1", base)).is_ok() {
            return (base, base + 9);
        }
    }
    (28500, 28509)
}

pub fn start_mirror(
    serial: &str,
    display_label: Option<&str>,
    opts: &MirrorOptions,
    force: bool,
) -> Result<StartResult, String> {
    start_mirror_inner(serial, display_label, opts, force).map_err(|(message, _)| message)
}

/// A failed start: the message, and the reason read from the scrcpy log when scrcpy ran.
type StartError = (String, Option<mirrorlog::MirrorFailure>);

fn start_mirror_inner(
    serial: &str,
    display_label: Option<&str>,
    opts: &MirrorOptions,
    force: bool,
) -> Result<StartResult, StartError> {
    let plain = |message: String| (message, None);
    let scrcpy = find_scrcpy().ok_or_else(|| {
        plain("scrcpy executable not found in PATH or WinGet packages. Install via: winget install Genymobile.scrcpy"
            .to_string())
    })?;

    let mut store = load_sessions_pruned();
    if let Some(existing) = store.sessions.get(serial) {
        if !force {
            return Ok(StartResult {
                serial: serial.to_string(),
                started: false,
                already_running: true,
                pid: Some(existing.pid),
                message: format!("Already mirroring {serial} (PID {})", existing.pid),
                log_path: Some(existing.log_path.clone()),
                ..Default::default()
            });
        } else {
            let _ = terminate_scrcpy_pid(existing.pid);
            store.sessions.remove(serial);
        }
    }

    let slot = store.sessions.len() as u32;
    let window_x = 40 + (slot % 4) * 350;
    let window_y = 40 + (slot / 4) * 60;
    let (port_start, port_end) = allocate_port_range(&store, serial);

    let alias = opts.device_aliases.get(serial).map(|s| s.as_str());
    let chosen_name = alias
        .filter(|s| !s.trim().is_empty())
        .or(display_label.filter(|s| !s.trim().is_empty()));

    let title = match chosen_name {
        Some(m) => format!("{m} [{serial}]"),
        None => format!("Android [{serial}]"),
    };

    let transport = infer_transport(serial);
    let is_wifi = transport == Transport::Wifi;
    // Leave out features this phone's Android version can't do, instead of failing.
    let audio_wanted = !(opts.no_audio || (is_wifi && opts.wifi_optimize));
    let (mut adjusted, android_notes) = if opts.video_source != VideoSource::Screen || audio_wanted
    {
        options_for_android(opts, android_major(serial), audio_wanted)
    } else {
        (opts.clone(), Vec::new())
    };
    // H.265 failed on this phone before: it uses H.264.
    if adjusted.h265 && adjusted.h264_phones.iter().any(|s| s == serial) {
        adjusted.h265 = false;
    }
    let opts = &adjusted;
    let version = if opts.video_source != VideoSource::Screen || opts.h265 || opts.lock_on_close {
        scrcpy_version()
    } else {
        None
    };
    // A camera view has no phone screen to keep awake, turn off or type into.
    let camera = shows_camera(opts, version);

    let mut args: Vec<String> = vec![
        "-s".to_string(),
        serial.to_string(),
        "--port".to_string(),
        format!("{port_start}:{port_end}"),
        "--window-title".to_string(),
        title.clone(),
    ];

    let has_custom_pos = opts
        .extra_args
        .iter()
        .any(|a| a.starts_with("--window-x") || a.starts_with("--window-y"));
    if !has_custom_pos {
        args.push("--window-x".to_string());
        args.push(window_x.to_string());
        args.push("--window-y".to_string());
        args.push(window_y.to_string());
    }

    if opts.always_on_top {
        args.push("--always-on-top".to_string());
    }
    if opts.stay_awake && transport == Transport::Usb && !camera {
        args.push("--stay-awake".to_string());
    }
    if opts.turn_screen_off && !camera {
        args.push("--turn-screen-off".to_string());
    }
    // Flags scrcpy 1.x (or before 2.4) doesn't know; its version is asked only if one is wanted.
    let flag_version = std::cell::OnceCell::new();
    let accepts = |flag: &str| {
        scrcpy_accepts(flag, *flag_version.get_or_init(|| version.or_else(scrcpy_version)))
    };
    if (opts.no_audio || (is_wifi && opts.wifi_optimize)) && accepts("--no-audio") {
        args.push("--no-audio".to_string());
    }
    if opts.borderless {
        args.push("--window-borderless".to_string());
    }
    if uhid_keyboard_for(opts, serial) && !camera && accepts("--keyboard=uhid") {
        args.push("--keyboard=uhid".to_string());
    }
    args.extend(optional_feature_args(opts, version));

    // Apply Wi-Fi auto-optimization defaults if user hasn't picked a stricter cap
    let effective_max_size = if is_wifi && opts.wifi_optimize {
        match opts.max_size {
            Some(sz) if sz > 0 && sz <= 1024 => Some(sz),
            _ => Some(1024),
        }
    } else {
        opts.max_size.filter(|&sz| sz > 0)
    };
    if let Some(max_size) = effective_max_size {
        args.push("--max-size".to_string());
        args.push(max_size.to_string());
    }

    let effective_fps = opts.max_fps.filter(|&f| f > 0);
    if let Some(max_fps) = effective_fps {
        args.push("--max-fps".to_string());
        args.push(max_fps.to_string());
    }

    let effective_bit_rate = opts
        .bit_rate
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            if is_wifi && opts.wifi_optimize {
                Some("4M".to_string())
            } else {
                None
            }
        });
    if let Some(br) = effective_bit_rate {
        // scrcpy 1.x names it --bit-rate.
        let flag = if accepts("--video-bit-rate") { "--video-bit-rate" } else { "--bit-rate" };
        args.push(flag.to_string());
        args.push(br);
    }

    for extra in &opts.extra_args {
        if !extra.trim().is_empty() {
            args.push(extra.clone());
        }
    }

    let log_file_path = log_path_for_serial(serial);
    // The last two starts' logs are kept; the first line lists the options used.
    let stdout_file = mirrorlog::create_log(&log_file_path, &args)
        .map_err(|e| plain(format!("Failed to create log file: {e}")))?;
    let stderr_file = stdout_file
        .try_clone()
        .map_err(|e| plain(format!("Failed to clone log handle: {e}")))?;

    let mut cmd = new_hidden_command(&scrcpy);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));

    if let Some(adb_path) = find_adb() {
        cmd.env("ADB", adb_path);
    }

    let mut child = {
        let _guard = NoInheritStdHandlesGuard::acquire();
        cmd.spawn()
            .map_err(|e| plain(format!("Failed to launch scrcpy: {e}")))?
    };
    let pid = child.id();

    thread::sleep(Duration::from_millis(180));
    if let Ok(Some(exit_status)) = child.try_wait() {
        let log_content = fs::read_to_string(&log_file_path).unwrap_or_default();
        if let Some(failure) = mirrorlog::classify(&log_content) {
            return Err((failure.message.clone(), Some(failure)));
        }
        let last_err = log_content
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty() && !l.starts_with(mirrorlog::LOG_HEADER))
            .unwrap_or("scrcpy exited immediately")
            .to_string();
        return Err(plain(format!("scrcpy exited ({exit_status}): {last_err}")));
    }

    let session = MirrorSession {
        serial: serial.to_string(),
        model: chosen_name.map(|s| s.to_string()),
        pid,
        port: port_start,
        started_at_unix: now_unix(),
        window_title: title,
        log_path: log_file_path.display().to_string(),
        second_screen: args.iter().any(|a| a.starts_with("--new-display")),
    };

    store.sessions.insert(serial.to_string(), session);
    let _ = save_sessions(&store);

    Ok(StartResult {
        serial: serial.to_string(),
        started: true,
        already_running: false,
        pid: Some(pid),
        message: if android_notes.is_empty() {
            format!("Started mirroring {serial} (PID {pid})")
        } else {
            format!("Started mirroring {serial} (PID {pid}). {}", android_notes.join(" "))
        },
        log_path: Some(log_file_path.display().to_string()),
        ..Default::default()
    })
}

/// How long a checked start waits at most for the mirror to show it is running.
pub const START_CHECK_LIMIT: Duration = Duration::from_secs(8);

/// A failed start as a result, with the reason's code and fix.
fn failed_start(
    serial: &str,
    message: String,
    failure: Option<mirrorlog::MirrorFailure>,
) -> StartResult {
    StartResult {
        serial: serial.to_string(),
        message,
        log_path: Some(log_path_for_serial(serial).display().to_string()),
        error_code: failure.as_ref().map(|f| f.error_code),
        fix: failure.and_then(|f| f.fix),
        ..Default::default()
    }
}

/// Starts without waiting (like `start_mirror`); a failure becomes a result with its
/// reason (`error_code`, `fix`) when scrcpy stopped at once.
pub fn start_mirror_result(
    serial: &str,
    label: Option<&str>,
    opts: &MirrorOptions,
    force: bool,
) -> StartResult {
    match start_mirror_inner(serial, label, opts, force) {
        Ok(r) => r,
        Err((message, failure)) => failed_start(serial, message, failure),
    }
}

/// After a start: waits (up to `limit`) until the mirror runs or stops, and turns a stop
/// into a failed result with the reason from the scrcpy log.
fn confirm_start(res: StartResult, limit: Duration) -> StartResult {
    confirm_starts(vec![res], limit).remove(0)
}

/// `confirm_start` for several starts, with one shared wait.
fn confirm_starts(results: Vec<StartResult>, limit: Duration) -> Vec<StartResult> {
    let waiting: Vec<(usize, (u32, PathBuf))> = results
        .iter()
        .enumerate()
        .filter_map(|(i, r)| match (r.started, r.pid) {
            (true, Some(pid)) => Some((i, (pid, log_path_for_serial(&r.serial)))),
            _ => None,
        })
        .collect();
    if waiting.is_empty() {
        return results;
    }
    let starts: Vec<(u32, PathBuf)> = waiting.iter().map(|(_, s)| s.clone()).collect();
    let outcomes = mirrorlog::wait_for_starts(&starts, limit);
    let mut results = results;
    for ((i, _), outcome) in waiting.into_iter().zip(outcomes) {
        if let Err(failure) = outcome {
            results[i] = stopped_start(&results[i].serial, failure);
        }
    }
    results
}

/// A start whose scrcpy stopped during the check, with the reason when the log shows one.
fn stopped_start(serial: &str, failure: Option<mirrorlog::MirrorFailure>) -> StartResult {
    let failure = failure.unwrap_or_else(|| mirrorlog::MirrorFailure {
        error_code: mirrorlog::FailureCode::ScrcpyError,
        message: "scrcpy stopped right after it started. Open the phone's mirror log to see why."
            .to_string(),
        fix: None,
        detail: None,
    });
    failed_start(serial, failure.message.clone(), Some(failure))
}

/// How long a second try waits: the failed scrcpy's server on the phone needs a moment to
/// let go of its connection, or the next start fails with "Server connection failed"
/// (seen on the Android 11 emulator right after an H.265 failure).
const SECOND_TRY_PAUSE: Duration = Duration::from_millis(800);

/// What to do after a checked start failed: try once more (a real drop, a busy port),
/// switch the phone to H.264 (when Settings allow it), or type the normal way when it
/// can't make the virtual keyboard, with the note for the message.
fn second_try(res: &StartResult, opts: &MirrorOptions) -> Option<(MirrorOptions, &'static str)> {
    use mirrorlog::FailureCode::*;
    match res.error_code? {
        H265Unsupported if opts.h265_fallback && !opts.h264_phones.contains(&res.serial) => {
            let _ = remember_h264_phone(&res.serial);
            let mut o = opts.clone();
            o.h264_phones.push(res.serial.clone());
            Some((o, "This phone can't do H.265, so it now uses H.264 (Settings › Mirroring can reset this). "))
        }
        KeyboardUnsupported
            if res.fix == Some(mirrorlog::FailureFix::PlainKeyboard)
                && !opts.plain_keyboard_phones.contains(&res.serial) =>
        {
            let _ = remember_plain_keyboard_phone(&res.serial);
            let mut o = opts.clone();
            o.plain_keyboard_phones.push(res.serial.clone());
            Some((o, "This device can't use the PC-keyboard typing mode, so it now types the normal way (Settings › Mirroring can reset this). "))
        }
        Disconnected | PhoneOffline | PhoneNotFound | PortInUse => Some((opts.clone(), "")),
        _ => None,
    }
}

/// Starts a mirror and waits briefly to see it running, as the command line and agents
/// need: a failure comes back with its reason (`error_code`, plain message, `fix`). A real
/// drop or busy port is tried once more; a phone that can't do H.265 is switched to H.264
/// when `h265_fallback` is on; a device that can't make the virtual keyboard is switched to
/// normal typing.
pub fn start_mirror_checked(
    serial: &str,
    label: Option<&str>,
    opts: &MirrorOptions,
    force: bool,
) -> StartResult {
    let res = confirm_start(
        start_mirror_result(serial, label, opts, force),
        START_CHECK_LIMIT,
    );
    if res.started || res.already_running {
        return res;
    }
    let Some((opts2, note)) = second_try(&res, opts) else {
        return res;
    };
    std::thread::sleep(SECOND_TRY_PAUSE);
    let mut again = confirm_start(
        start_mirror_result(serial, label, &opts2, true),
        START_CHECK_LIMIT,
    );
    again.message = format!("{note}{}", again.message);
    again
}

pub fn start_all(opts: &MirrorOptions, force: bool) -> Result<Vec<StartResult>, String> {
    let devices = list_devices()?;
    let online: Vec<DeviceInfo> = devices.into_iter().filter(|d| d.online).collect();
    if online.is_empty() {
        return Ok(Vec::new());
    }

    // Start every phone first, then check them together, so the wait isn't per phone.
    let started: Vec<StartResult> = online
        .iter()
        .map(|dev| start_mirror_result(&dev.serial, Some(&dev.display_name()), opts, force))
        .collect();
    let mut results = confirm_starts(started, START_CHECK_LIMIT);

    // A phone that stopped at once: try again only when that can help (a real drop, a busy
    // port), or with H.264 when its H.265 failed; otherwise keep the reason.
    for res in &mut results {
        if res.started || res.already_running {
            continue;
        }
        let Some((opts2, note)) = second_try(res, opts) else {
            continue;
        };
        std::thread::sleep(SECOND_TRY_PAUSE);
        let label = online
            .iter()
            .find(|d| d.serial == res.serial)
            .map(|d| d.display_name());
        let mut again = confirm_start(
            start_mirror_result(&res.serial, label.as_deref(), &opts2, true),
            START_CHECK_LIMIT,
        );
        again.message = format!("{note}{}", again.message);
        *res = again;
    }

    Ok(results)
}

pub fn stop_mirror(serial: &str) -> Result<StopResult, String> {
    let mut store = load_sessions_pruned();
    match store.sessions.remove(serial) {
        Some(session) => {
            terminate_scrcpy_pid(session.pid)?;
            let _ = save_sessions(&store);
            Ok(StopResult {
                serial: serial.to_string(),
                stopped: true,
                pid: Some(session.pid),
                message: format!("Stopped mirroring {serial} (PID {})", session.pid),
            })
        }
        None => Ok(StopResult {
            serial: serial.to_string(),
            stopped: false,
            pid: None,
            message: format!("No active mirror session for {serial}"),
        }),
    }
}

pub fn stop_all() -> Result<Vec<StopResult>, String> {
    let mut store = load_sessions_pruned();
    let mut results = Vec::new();
    let entries: Vec<(String, MirrorSession)> = store.sessions.drain().collect();
    for (serial, session) in entries {
        match terminate_scrcpy_pid(session.pid) {
            Ok(()) => results.push(StopResult {
                serial: serial.clone(),
                stopped: true,
                pid: Some(session.pid),
                message: format!("Stopped mirroring {serial} (PID {})", session.pid),
            }),
            Err(err) => results.push(StopResult {
                serial,
                stopped: false,
                pid: Some(session.pid),
                message: err,
            }),
        }
    }
    let _ = save_sessions(&store);
    Ok(results)
}

pub fn adb_connect(address: &str) -> Result<String, String> {
    let addr = address.trim();
    if addr.is_empty() {
        return Err("Address cannot be empty (e.g. 192.168.1.50:5555)".to_string());
    }
    let normalized = if addr.contains(':') {
        addr.to_string()
    } else {
        format!("{addr}:5555")
    };
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = new_hidden_command(&adb)
        .args(["connect", &normalized])
        .output()
        .map_err(|e| format!("Failed to run adb connect: {e}"))?;
    let text = format!(
        "{} {}",
        String::from_utf8_lossy(&out.stdout).trim(),
        String::from_utf8_lossy(&out.stderr).trim()
    )
    .trim()
    .to_string();
    let lower = text.to_ascii_lowercase();
    if out.status.success() && (lower.contains("connected") || lower.contains("already connected")) {
        remember_wifi_host(&normalized);
        Ok(text)
    } else {
        Err(if text.is_empty() {
            format!("Failed to connect to {normalized}")
        } else {
            text
        })
    }
}

pub fn adb_pair(address: &str, code: &str) -> Result<String, String> {
    let addr = address.trim();
    let pin = code.trim();
    if addr.is_empty() || pin.is_empty() {
        return Err("Both ip:port and pairing code are required.".to_string());
    }
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = new_hidden_command(&adb)
        .args(["pair", addr, pin])
        .output()
        .map_err(|e| format!("Failed to run adb pair: {e}"))?;
    let text = format!(
        "{} {}",
        String::from_utf8_lossy(&out.stdout).trim(),
        String::from_utf8_lossy(&out.stderr).trim()
    )
    .trim()
    .to_string();
    if out.status.success() && text.to_ascii_lowercase().contains("successfully paired") {
        Ok(text)
    } else {
        Err(if text.is_empty() {
            format!("Failed to pair with {addr}")
        } else {
            text
        })
    }
}

pub fn adb_disconnect(address: Option<&str>) -> Result<String, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let mut cmd = new_hidden_command(&adb);
    cmd.arg("disconnect");
    if let Some(addr) = address {
        if !addr.trim().is_empty() {
            cmd.arg(addr.trim());
        }
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run adb disconnect: {e}"))?;
    let text = format!(
        "{} {}",
        String::from_utf8_lossy(&out.stdout).trim(),
        String::from_utf8_lossy(&out.stderr).trim()
    )
    .trim()
    .to_string();
    if out.status.success() {
        Ok(if text.is_empty() {
            "Disconnected".to_string()
        } else {
            text
        })
    } else {
        Err(text)
    }
}

/// The phone's own address from its `ip route` output (the word after `src`). Only a
/// usable IPv4 address is accepted, so odd output can't point the connection elsewhere.
fn wifi_ip_from_route(route_text: &str) -> Option<std::net::Ipv4Addr> {
    route_text.lines().find_map(|line| {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        tokens
            .windows(2)
            .find(|w| w[0] == "src")
            .and_then(|w| w[1].parse::<std::net::Ipv4Addr>().ok())
            .filter(|ip| {
                !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast())
            })
    })
}

pub fn enable_wireless_adb(serial: &str, port: u16) -> Result<String, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;

    let route_out = new_hidden_command(&adb)
        .args(["-s", serial, "shell", "ip", "route"])
        .output()
        .map_err(|e| format!("Failed to query device IP: {e}"))?;
    let route_text = String::from_utf8_lossy(&route_out.stdout);
    let ip = wifi_ip_from_route(&route_text)
        .ok_or_else(|| {
            "Could not detect device Wi-Fi IP. Make sure Wi-Fi is connected on the device."
                .to_string()
        })?;

    let tcpip_out = new_hidden_command(&adb)
        .args(["-s", serial, "tcpip", &port.to_string()])
        .output()
        .map_err(|e| format!("Failed to enable tcpip mode: {e}"))?;
    if !tcpip_out.status.success() {
        let err = String::from_utf8_lossy(&tcpip_out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "adb tcpip failed".to_string()
        } else {
            err
        });
    }

    thread::sleep(Duration::from_millis(900));
    let target = format!("{ip}:{port}");
    adb_connect(&target)?;

    // Copy any custom alias & note from the USB serial to the new Wi-Fi target if not already set.
    // The note (PIN) is copied too: Unlock looks PINs up by serial, and the setup guide has
    // users save the PIN over USB and then switch to Wi-Fi.
    let mut cfg = load_config();
    let mut cfg_changed = false;
    if let Some(usb_alias) = cfg.device_aliases.get(serial).cloned() {
        cfg.device_aliases
            .entry(target.clone())
            .or_insert(usb_alias);
        cfg_changed = true;
    }
    if let Some(usb_note) = cfg.device_notes.get(serial).cloned() {
        cfg.device_notes.entry(target.clone()).or_insert(usb_note);
        cfg_changed = true;
    }
    if cfg_changed {
        let _ = save_config(&cfg);
    }

    Ok(target)
}

pub fn default_screenshot_path(serial: &str) -> PathBuf {
    screenshots_dir().join(format!("{}_{}.png", sanitize_filename(serial), now_unix()))
}

pub fn capture_screenshot(serial: &str, out_path: Option<&Path>) -> Result<PathBuf, String> {
    let target = match out_path {
        Some(p) => p.to_path_buf(),
        None => default_screenshot_path(serial),
    };
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let png = screenshot_png(serial)?;
    fs::write(&target, &png).map_err(|e| format!("Failed to save screenshot: {e}"))?;
    Ok(target)
}

/// The phone's screen as PNG bytes: its second screen when that is where its actions go
/// (see `display`).
pub fn screenshot_png(serial: &str) -> Result<Vec<u8>, String> {
    if let Some(screen) = display::target(serial)?.second {
        return display::second_screen_png(serial, screen);
    }
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = new_hidden_command(&adb)
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|e| format!("Failed to capture screenshot: {e}"))?;

    if !out.status.success() || !is_valid_png(&out.stdout) {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Screenshot failed or returned invalid PNG for {serial}")
        } else {
            stderr
        });
    }
    Ok(out.stdout)
}

/// How a screenshot comes off the phone. Both give the same pixels. Over USB the raw pixels
/// arrive sooner than the phone can make a PNG of them (measured 0.62 s raw against 0.89 s
/// PNG on a 720×1612 phone); over Wi-Fi the raw pixels (10 MB at 1080×2400) take seconds, so
/// a PNG (1.4 s against 6.4 s); on the emulator the two are about even, so a PNG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotFormat {
    Png,
    Raw,
}

/// Phones whose raw screenshots couldn't be read: they get PNGs from then on.
static RAW_UNREADABLE: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl ShotFormat {
    /// Raw over USB, a PNG otherwise (and for a phone whose raw screenshot couldn't be read).
    pub fn for_serial(serial: &str) -> Self {
        let raw_failed = RAW_UNREADABLE.lock().is_ok_and(|l| l.iter().any(|s| s == serial));
        Self::for_transport(infer_transport(serial), raw_failed)
    }

    fn for_transport(transport: Transport, raw_failed: bool) -> Self {
        if transport == Transport::Usb && !raw_failed {
            Self::Raw
        } else {
            Self::Png
        }
    }

    /// `screencap` and its arguments, for after `adb -s <serial> exec-out`.
    pub fn screencap_args(self) -> &'static [&'static str] {
        match self {
            Self::Png => &["screencap", "-p"],
            Self::Raw => &["screencap"],
        }
    }
}

/// A screenshot as it came off the phone; turn it into pixels with [`Screenshot::gray`],
/// [`Screenshot::rgb`] or [`Screenshot::rgba`].
pub struct Screenshot {
    pub format: ShotFormat,
    pub bytes: Vec<u8>,
}

impl Screenshot {
    /// Checks what `adb exec-out screencap` in `format` printed. A raw screenshot that came
    /// through but can't be read marks the phone for PNGs from then on.
    pub fn from_output(format: ShotFormat, out: Output, serial: &str) -> Result<Self, String> {
        Self::check(format, out, serial, true)
    }

    /// [`Screenshot::from_output`] for a raw `screencap -d` of a second screen. One that can't
    /// be read says nothing about the phone's own screen, so its screenshots stay as they are.
    pub fn from_second_screen_output(out: Output, serial: &str) -> Result<Self, String> {
        Self::check(ShotFormat::Raw, out, serial, false)
    }

    fn check(format: ShotFormat, out: Output, serial: &str, main_screen: bool) -> Result<Self, String> {
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() { format!("Screenshot failed for {serial}") } else { stderr });
        }
        match format {
            ShotFormat::Png if !is_valid_png(&out.stdout) => {
                return Err(format!("Screenshot failed or returned invalid PNG for {serial}"));
            }
            ShotFormat::Raw => {
                if let Err(e) = fastwatch::raw_screencap_header(&out.stdout) {
                    if !main_screen {
                        return Err(format!("Couldn't read the second screen's screenshot from {serial} ({e})"));
                    }
                    if let Ok(mut l) = RAW_UNREADABLE.lock() {
                        if !l.iter().any(|s| s == serial) {
                            l.push(serial.to_string());
                        }
                    }
                    return Err(format!("Couldn't read the raw screenshot from {serial} ({e}); trying a PNG next"));
                }
            }
            ShotFormat::Png => {}
        }
        Ok(Self { format, bytes: out.stdout })
    }

    pub fn gray(&self) -> Result<imagematch::Gray, String> {
        match self.format {
            ShotFormat::Raw => fastwatch::parse_raw_screencap(&self.bytes),
            ShotFormat::Png => imagematch::decode_png_gray(&self.bytes).map(|(g, _)| g),
        }
    }

    pub fn rgb(&self) -> Result<imagematch::Rgb, String> {
        match self.format {
            ShotFormat::Raw => fastwatch::parse_raw_screencap_rgb(&self.bytes),
            ShotFormat::Png => {
                let (w, h, rgba) = imagematch::decode_png_rgba(&self.bytes)?;
                Ok(imagematch::Rgb::from_rgba(w, h, &rgba))
            }
        }
    }

    /// (width, height, 4 bytes per pixel), for showing it.
    pub fn rgba(&self) -> Result<(u32, u32, Vec<u8>), String> {
        match self.format {
            ShotFormat::Raw => {
                let rgb = self.rgb()?;
                Ok((rgb.w, rgb.h, rgb.to_rgba()))
            }
            ShotFormat::Png => imagematch::decode_png_rgba(&self.bytes),
        }
    }
}

/// A screenshot taken the fastest way for the phone's connection (see [`ShotFormat`]).
pub fn screenshot(serial: &str) -> Result<Screenshot, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    screenshot_with(&adb, serial)
}

/// [`screenshot`] with adb already found. When a raw screenshot can't be read, asks once
/// more for a PNG.
pub fn screenshot_with(adb: &Path, serial: &str) -> Result<Screenshot, String> {
    let take = |format: ShotFormat| {
        let out = new_hidden_command(adb)
            .args(["-s", serial, "exec-out"])
            .args(format.screencap_args())
            .output()
            .map_err(|e| format!("Failed to capture screenshot: {e}"))?;
        Screenshot::from_output(format, out, serial)
    };
    let format = ShotFormat::for_serial(serial);
    match take(format) {
        Err(_) if format == ShotFormat::Raw && ShotFormat::for_serial(serial) == ShotFormat::Png => take(ShotFormat::Png),
        other => other,
    }
}

/// The phone's screen as (width, height, RGBA pixels), for showing it.
pub fn screenshot_rgba(serial: &str) -> Result<(u32, u32, Vec<u8>), String> {
    screenshot(serial)?.rgba()
}

pub fn is_valid_png(bytes: &[u8]) -> bool {
    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    bytes.len() > 8 && bytes.starts_with(PNG_MAGIC)
}

pub fn validate_package_name(pkg: &str) -> Result<&str, String> {
    let trimmed = pkg.trim();
    if trimmed.is_empty() {
        return Err("Package name cannot be empty.".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        // A leading `-` would be read as an option by `am`, `pm` or `monkey`.
        || trimmed.split('/').any(|part| part.starts_with('-'))
    {
        return Err(format!(
            "Invalid Android package/component name '{trimmed}'."
        ));
    }
    Ok(trimmed)
}

pub fn validate_keycode(keycode: &str) -> Result<String, String> {
    let trimmed = keycode.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!("Invalid Android keycode '{keycode}'."));
    }
    if trimmed.starts_with("KEYCODE_") || trimmed.chars().all(|c| c.is_ascii_digit()) {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("KEYCODE_{}", trimmed.to_ascii_uppercase()))
    }
}

pub fn escape_adb_input_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            ' ' | '\t' => out.push_str("%s"),
            // Other control characters (newlines included) would split or garble `input text`.
            c if c.is_ascii_control() => continue,
            '\\' | '"' | '\'' | '&' | ';' | '(' | ')' | '<' | '>' | '|' | '$' | '`' | '*'
            | '?' | '[' | ']' | '{' | '}' | '#' | '~' | '!' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

pub fn broadcast_shell_input(
    serials: &[String],
    command_per_device: impl Fn(&str) -> String + Sync,
) -> Result<Vec<BroadcastResult>, String> {
    broadcast_shell(serials, |serial| Ok(command_per_device(serial)))
}

/// Runs one shell command per phone, made for the display its actions go to (its second
/// screen or its own; see `display`). A phone asked for a second screen it doesn't have
/// gets that as its result.
fn broadcast_on_display(
    serials: &[String],
    command: impl Fn(&str, display::Target) -> String + Sync,
) -> Result<Vec<BroadcastResult>, String> {
    broadcast_shell(serials, |serial| {
        display::target(serial).map(|t| command(serial, t))
    })
}

fn broadcast_shell(
    serials: &[String],
    command_per_device: impl Fn(&str) -> Result<String, String> + Sync,
) -> Result<Vec<BroadcastResult>, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let mut results = Vec::with_capacity(serials.len());

    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let adb_ref = &adb;
                let cmd_str = command_per_device(serial);
                scope.spawn(move || {
                    let cmd_str = match cmd_str {
                        Ok(c) => c,
                        Err(message) => {
                            return BroadcastResult {
                                serial: serial.clone(),
                                ok: false,
                                message,
                            }
                        }
                    };
                    let out = new_hidden_command(adb_ref)
                        .args(["-s", serial, "shell", &cmd_str])
                        .output();
                    match out {
                        Ok(o) if o.status.success() => BroadcastResult {
                            serial: serial.clone(),
                            ok: true,
                            message: format!("Sent '{cmd_str}' to {serial}"),
                        },
                        Ok(o) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: String::from_utf8_lossy(&o.stderr).trim().to_string(),
                        },
                        Err(e) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: e.to_string(),
                        },
                    }
                })
            })
            .collect();

        for h in handles {
            if let Ok(r) = h.join() {
                results.push(r);
            }
        }
    });

    Ok(results)
}

pub fn map_normalized_coords(
    width: u32,
    height: u32,
    nx: f32,
    ny: f32,
    landscape: bool,
) -> (u32, u32) {
    let (w, h) = if landscape {
        (width.max(height), width.min(height))
    } else {
        (width.min(height), width.max(height))
    };
    let x = (nx.clamp(0.0, 1.0) * w as f32).round() as u32;
    let y = (ny.clamp(0.0, 1.0) * h as f32).round() as u32;
    (x.min(w.saturating_sub(1)), y.min(h.saturating_sub(1)))
}

pub fn broadcast_tap_normalized(
    serials: &[String],
    nx: f32,
    ny: f32,
    landscape: bool,
) -> Result<Vec<BroadcastResult>, String> {
    let sizes = screen_sizes(serials);
    broadcast_on_display(serials, |serial, t| {
        let (w, h) = t.size_or(sizes.get(serial).copied().unwrap_or((1080, 2340)));
        let (x, y) = map_normalized_coords(w, h, nx, ny, t.landscape_or(landscape));
        t.input(&format!("tap {x} {y}"))
    })
}

pub fn broadcast_swipe_normalized(
    serials: &[String],
    nx1: f32,
    ny1: f32,
    nx2: f32,
    ny2: f32,
    duration_ms: u32,
    landscape: bool,
) -> Result<Vec<BroadcastResult>, String> {
    let sizes = screen_sizes(serials);
    broadcast_on_display(serials, |serial, t| {
        let (w, h) = t.size_or(sizes.get(serial).copied().unwrap_or((1080, 2340)));
        let landscape = t.landscape_or(landscape);
        let (x1, y1) = map_normalized_coords(w, h, nx1, ny1, landscape);
        let (x2, y2) = map_normalized_coords(w, h, nx2, ny2, landscape);
        t.input(&format!("swipe {x1} {y1} {x2} {y2} {duration_ms}"))
    })
}

pub fn broadcast_keyevent(
    serials: &[String],
    keycode: &str,
) -> Result<Vec<BroadcastResult>, String> {
    let normalized = validate_keycode(keycode)?;
    broadcast_on_display(serials, |_, t| t.input(&format!("keyevent {normalized}")))
}

pub fn broadcast_text(serials: &[String], text: &str) -> Result<Vec<BroadcastResult>, String> {
    let escaped = escape_adb_input_text(text);
    broadcast_on_display(serials, |_, t| t.input(&format!("text {escaped}")))
}

/// Safe, snappy directional scroll / page-flip across all target devices regardless of screen size.
/// Directions: "up" (scroll feed down), "down" (scroll feed up), "left" (next page), "right" (prev page).
pub fn broadcast_scroll(
    serials: &[String],
    direction: &str,
    landscape: bool,
) -> Result<Vec<BroadcastResult>, String> {
    let (nx1, ny1, nx2, ny2) = match direction.to_ascii_lowercase().as_str() {
        "up" | "down-page" => (0.50, 0.72, 0.50, 0.28),
        "down" | "up-page" => (0.50, 0.28, 0.50, 0.72),
        "left" | "next" => (0.82, 0.50, 0.18, 0.50),
        "right" | "prev" => (0.18, 0.50, 0.82, 0.50),
        other => {
            return Err(format!(
                "Invalid scroll direction '{other}'. Use: up, down, left, or right."
            ))
        }
    };
    broadcast_swipe_normalized(serials, nx1, ny1, nx2, ny2, 260, landscape)
}

/// Opens a URL in a browser across all target devices concurrently.
/// Uses `--user 0` to bypass Xiaomi Dual Apps / Work Profile chooser popups.
pub fn broadcast_open_url(
    serials: &[String],
    url: &str,
    package: Option<&str>,
) -> Result<Vec<BroadcastResult>, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("URL cannot be empty.".to_string());
    }
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let escaped = normalized.replace('\'', "'\\''");
    let target_flag = match package.map(str::trim).filter(|p| !p.is_empty()) {
        Some("chrome") | Some("com.android.chrome") => {
            " -n com.android.chrome/com.google.android.apps.chrome.Main".to_string()
        }
        Some(p) => {
            let safe = validate_package_name(p)?;
            if safe.contains('/') {
                format!(" -n {safe}")
            } else {
                format!(" -p {safe}")
            }
        }
        None => String::new(),
    };
    broadcast_on_display(serials, |_, t| {
        format!(
            "am start --user 0{} -a android.intent.action.VIEW{target_flag} -d '{escaped}'",
            t.am_display_flag()
        )
    })
}

/// Launches an installed app or game by package name across all target devices concurrently.
pub fn broadcast_launch_app(
    serials: &[String],
    package: &str,
) -> Result<Vec<BroadcastResult>, String> {
    let pkg = validate_package_name(package)?;
    let results = broadcast_on_display(serials, |_, t| launch_app_command(pkg, t))?;
    Ok(results
        .into_iter()
        .map(|r| BroadcastResult {
            message: if r.ok {
                format!("Opened {pkg} on {}", r.serial)
            } else {
                explain_launch_error(pkg, &r.message)
            },
            ..r
        })
        .collect())
}

/// The shell command that opens `pkg` (a package, or `package/activity`).
///
/// A package opens with `monkey`, which picks the app's launcher screen. Some devices'
/// `monkey` won't run at all (redroid's stops with "SYS_KEYS has no physical keys"), so when
/// it fails `am start` is tried. `monkey` can't pick a display or open a named activity, so
/// those go to `am start` straight away. `am start` exits with 0 even when it opened
/// nothing, so its output is checked: with an "Error" in it, the command prints that output
/// to stderr and fails.
fn launch_app_command(pkg: &str, t: display::Target) -> String {
    let display = t
        .display_id()
        .map(|id| format!("--display {id} "))
        .unwrap_or_default();
    let am_args = if pkg.contains('/') {
        format!("{display}-n {pkg}")
    } else {
        format!("{display}-a android.intent.action.MAIN -c android.intent.category.LAUNCHER -p {pkg}")
    };
    let am = format!(
        r#"out=$(am start {am_args} 2>&1); case "$out" in *Error*) echo "$out" >&2; exit 1;; esac"#
    );
    if t.display_id().is_none() && !pkg.contains('/') {
        format!("monkey -p {pkg} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || {{ {am}; }}")
    } else {
        am
    }
}

/// Plain words for an app that didn't open, from what `am start` printed. Messages that
/// aren't `am` output (no phone, no second screen) are kept as they are.
fn explain_launch_error(pkg: &str, raw: &str) -> String {
    let raw = raw.trim();
    if raw.contains("unable to resolve Intent") || raw.contains("No activities found") {
        return format!(
            "Couldn't open {pkg}: no app with that name is installed, or it has no screen to open."
        );
    }
    if raw.contains("does not exist") {
        return format!("Couldn't open {pkg}: that app or screen isn't on this phone.");
    }
    match raw.lines().find_map(|l| l.trim().strip_prefix("Error: ")) {
        Some(why) => format!("Couldn't open {pkg}: {why}"),
        None if raw.contains("Error") => format!("Couldn't open {pkg}."),
        None if raw.is_empty() => format!("Couldn't open {pkg}."),
        None => raw.to_string(),
    }
}

/// Waits until `query` appears in the UI tree on all target devices (up to `timeout_secs`).
pub fn broadcast_wait_text(
    serials: &[String],
    query: &str,
    exact: bool,
    timeout_secs: u64,
    ocr: ocr::OcrMode,
) -> Result<Vec<BroadcastResult>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Search text cannot be empty.".to_string());
    }
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs.max(1));
    let mut results = Vec::with_capacity(serials.len());

    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let adb_ref = &adb;
                scope.spawn(move || {
                    let t = match display::target(serial) {
                        Ok(t) => t,
                        Err(message) => {
                            return BroadcastResult {
                                serial: serial.clone(),
                                ok: false,
                                message,
                            }
                        }
                    };
                    let mut last_err = None;
                    for look in 0u32.. {
                        // A screenshot only every other look, so a long wait doesn't keep a
                        // CPU core busy reading text that isn't there yet.
                        let mode = if look % 2 == 0 { ocr } else { ocr::OcrMode::Never };
                        match find_text_on_phone(adb_ref, serial, &t, q, exact, mode) {
                            Ok(Some(hit)) => {
                                return BroadcastResult {
                                    serial: serial.clone(),
                                    ok: true,
                                    message: format!("Found '{}' at ({}, {}){}", hit.label, hit.x, hit.y, hit.how()),
                                };
                            }
                            Ok(None) => {}
                            Err(e) => last_err = Some(e),
                        }
                        if std::time::Instant::now() >= deadline {
                            break;
                        }
                        thread::sleep(Duration::from_millis(600));
                    }
                    BroadcastResult {
                        serial: serial.clone(),
                        ok: false,
                        message: match last_err.filter(|_| t.second_open || !ocr.is_never()) {
                            Some(e) => format!("Timed out waiting for '{q}': {e}"),
                            None => format!("Timed out waiting for '{q}'"),
                        },
                    }
                })
            })
            .collect();

        for h in handles {
            if let Ok(r) = h.join() {
                results.push(r);
            }
        }
    });

    Ok(results)
}

fn unescape_xml_attr(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Shell command for a UI dump of the display `t` names (see `display`).
pub(crate) fn ui_dump_command_for(t: &display::Target) -> String {
    format!("{}{}", t.ui_dump_prefix(), ui_dump_shell_command())
}

/// The XML in the output of [`ui_dump_command_for`]; `Err` when it's empty or Android
/// dumped the other screen.
pub(crate) fn ui_xml_from(t: &display::Target, stdout: &[u8]) -> Result<String, String> {
    let text = String::from_utf8_lossy(stdout);
    let xml = t.ui_xml(&text)?;
    if xml.trim().is_empty() {
        Err("uiautomator dump returned empty XML (is the phone unlocked?)".to_string())
    } else {
        Ok(xml.to_string())
    }
}

/// Shell command that dumps the UI tree to a file only this call uses, prints it and
/// deletes it, so the screen's text isn't left on the phone and parallel dumps don't mix.
fn ui_dump_shell_command() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let file = format!("/data/local/tmp/adb_mirror_ui_{}_{n}.xml", std::process::id());
    format!("uiautomator dump {file} >/dev/null 2>&1 && cat {file}; rm -f {file}")
}

/// Midpoint of `a..b` that can't overflow (and stays at `a` if the bounds are inverted).
fn midpoint(a: u32, b: u32) -> u32 {
    a + b.saturating_sub(a) / 2
}

fn parse_bounds(bounds: &str) -> Option<(u32, u32, u32, u32)> {
    // Format: "[x1,y1][x2,y2]"
    let inner = bounds.strip_prefix('[')?.strip_suffix(']')?;
    let (p1, p2) = inner.split_once("][")?;
    let (x1, y1) = p1.split_once(',')?;
    let (x2, y2) = p2.split_once(',')?;
    let x1 = x1.parse::<u32>().ok()?;
    let y1 = y1.parse::<u32>().ok()?;
    let x2 = x2.parse::<u32>().ok()?;
    let y2 = y2.parse::<u32>().ok()?;
    if x2 > x1 && y2 > y1 {
        Some((x1, y1, x2, y2))
    } else {
        None
    }
}

/// Finds the best matching UI element by `text` or `content-desc` inside a `uiautomator` XML dump,
/// returning `(center_x, center_y, matched_label)`. Prefers exact case-insensitive matches and
/// smaller bounding boxes (specific buttons/icons rather than full-screen container views).
pub fn find_ui_node_center(xml: &str, query: &str, exact: bool) -> Option<(u32, u32, String)> {
    let q_lower = query.trim().to_ascii_lowercase();
    if q_lower.is_empty() {
        return None;
    }

    // (priority: 0 = exact, 1 = substring; area; cx; cy; label)
    let mut best: Option<(u8, u64, u32, u32, String)> = None;

    for chunk in xml.split("<node ").skip(1) {
        let tag_end = chunk.find('>').unwrap_or(chunk.len());
        let tag = &chunk[..tag_end];

        let bounds_str = match extract_xml_attr(tag, "bounds") {
            Some(b) => b,
            None => continue,
        };
        let (x1, y1, x2, y2) = match parse_bounds(bounds_str) {
            Some(b) => b,
            None => continue,
        };

        let text = extract_xml_attr(tag, "text")
            .map(unescape_xml_attr)
            .unwrap_or_default();
        let desc = extract_xml_attr(tag, "content-desc")
            .map(unescape_xml_attr)
            .unwrap_or_default();

        let mut matched: Option<(u8, String)> = None;
        for candidate in [&text, &desc] {
            let trimmed = candidate.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower == q_lower {
                matched = Some((0, trimmed.to_string()));
                break;
            } else if !exact && lower.contains(&q_lower) {
                matched = Some((1, trimmed.to_string()));
            }
        }

        if let Some((priority, label)) = matched {
            let area = (x2 - x1) as u64 * (y2 - y1) as u64;
            let cx = midpoint(x1, x2);
            let cy = midpoint(y1, y2);
            let is_better = match &best {
                None => true,
                Some((bp, ba, _, _, _)) => (priority, area) < (*bp, *ba),
            };
            if is_better {
                best = Some((priority, area, cx, cy, label));
            }
        }
    }

    best.map(|(_, _, cx, cy, label)| (cx, cy, label))
}

/// How many elements in a `uiautomator` XML dump have a `text` or `content-desc`: almost none
/// on games and on Canvas or Flutter screens, which is when `OcrMode::Auto` reads a screenshot.
pub fn ui_label_count(xml: &str) -> usize {
    xml.split("<node ")
        .skip(1)
        .filter(|chunk| {
            let tag = &chunk[..chunk.find('>').unwrap_or(chunk.len())];
            ["text", "content-desc"]
                .iter()
                .any(|a| extract_xml_attr(tag, a).is_some_and(|v| !v.trim().is_empty()))
        })
        .count()
}

/// Text found on a phone's screen, and whether it was read from a screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHit {
    pub x: u32,
    pub y: u32,
    pub label: String,
    pub from_screenshot: bool,
}

impl TextHit {
    fn from_tree((x, y, label): (u32, u32, String)) -> Self {
        Self { x, y, label, from_screenshot: false }
    }

    /// Said after "Tapped 'OK' at (x, y)" so people (and AI agents) can tell how it was found.
    pub fn how(&self) -> &'static str {
        if self.from_screenshot {
            " (read from a screenshot)"
        } else {
            ""
        }
    }
}

/// After the UI tree didn't have `query`: reads it from a screenshot of the screen the phone's
/// actions go to, when `mode` says to. `tree` is the dump's XML, or why it couldn't be read.
/// `None` when it didn't read the screenshot.
pub fn text_from_screenshot(
    adb: &Path,
    serial: &str,
    t: &display::Target,
    query: &str,
    exact: bool,
    mode: ocr::OcrMode,
    tree: Result<&str, &str>,
) -> Option<Result<Option<TextHit>, String>> {
    if !mode.should_read(tree.ok().map(ui_label_count)) {
        return None;
    }
    let read = || -> Result<Option<TextHit>, String> {
        let screen = match t.second {
            Some(s) => display::second_screen_png(serial, s)
                .and_then(|png| imagematch::decode_png_gray(&png))
                .map(|(g, _)| g)?,
            None => screenshot_with(adb, serial)?.gray()?,
        };
        let lines = ocr::read_lines(&screen, query)?;
        Ok(ocr::find_text(&lines, query, exact).map(|(x, y, label)| TextHit { x, y, label, from_screenshot: true }))
    };
    Some(read().map_err(|e| match tree {
        Err(tree_err) => format!("{tree_err}; reading a screenshot didn't work either: {e}"),
        Ok(_) => format!("not in the screen's text, and reading a screenshot didn't work: {e}"),
    }))
}

/// Looks for `query` on one phone: its UI tree first, then (when `mode` says to) a screenshot.
/// `Ok(None)` when it isn't there; `Err` when the screen couldn't be checked.
pub fn find_text_on_phone(
    adb: &Path,
    serial: &str,
    t: &display::Target,
    query: &str,
    exact: bool,
    mode: ocr::OcrMode,
) -> Result<Option<TextHit>, String> {
    let dump = new_hidden_command(adb)
        .args(["-s", serial, "shell", &ui_dump_command_for(t)])
        .output();
    let tree = match &dump {
        Ok(out) => ui_xml_from(t, &out.stdout).map_err(|e| {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if err.is_empty() { e } else { err }
        }),
        Err(e) => Err(e.to_string()),
    };
    found_or_screenshot(adb, serial, t, query, exact, mode, tree)
}

/// [`find_text_on_phone`] once the UI tree has been read (or failed to be).
pub fn found_or_screenshot(
    adb: &Path,
    serial: &str,
    t: &display::Target,
    query: &str,
    exact: bool,
    mode: ocr::OcrMode,
    tree: Result<String, String>,
) -> Result<Option<TextHit>, String> {
    if let Ok(xml) = &tree {
        if let Some(hit) = find_ui_node_center(xml, query, exact) {
            return Ok(Some(TextHit::from_tree(hit)));
        }
    }
    match text_from_screenshot(adb, serial, t, query, exact, mode, tree.as_deref().map_err(String::as_str)) {
        Some(r) => r,
        None => tree.map(|_| None),
    }
}

/// Size-independent semantic tap: dumps the live UI tree (`uiautomator`) on every target phone in
/// parallel, locates the button/app/label matching `query` on THAT phone's layout, and taps its center.
/// When the tree doesn't have it, `ocr` says whether to read it from a screenshot instead.
pub fn broadcast_click_text(
    serials: &[String],
    query: &str,
    exact: bool,
    ocr: ocr::OcrMode,
) -> Result<Vec<BroadcastResult>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Search text cannot be empty.".to_string());
    }
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let mut results = Vec::with_capacity(serials.len());

    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let adb_ref = &adb;
                scope.spawn(move || {
                    let fail = |message: String| BroadcastResult { serial: serial.clone(), ok: false, message };
                    let t = match display::target(serial) {
                        Ok(t) => t,
                        Err(message) => return fail(message),
                    };
                    let hit = match find_text_on_phone(adb_ref, serial, &t, q, exact, ocr) {
                        Ok(Some(hit)) => hit,
                        Ok(None) => return fail(format!("'{q}' not found on screen")),
                        Err(e) => return fail(e),
                    };
                    let (cx, cy) = (hit.x, hit.y);
                    let tap = new_hidden_command(adb_ref)
                        .args(["-s", serial, "shell", &t.input(&format!("tap {cx} {cy}"))])
                        .output();
                    match tap {
                        Ok(o) if o.status.success() => BroadcastResult {
                            serial: serial.clone(),
                            ok: true,
                            message: format!("Tapped '{}' at ({cx}, {cy}){}", hit.label, hit.how()),
                        },
                        Ok(o) => fail(String::from_utf8_lossy(&o.stderr).trim().to_string()),
                        Err(e) => fail(e.to_string()),
                    }
                })
            })
            .collect();

        for h in handles {
            if let Ok(r) = h.join() {
                results.push(r);
            }
        }
    });

    Ok(results)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceLockState {
    pub awake: bool,
    pub locked: bool,
}

pub fn parse_lock_state(dumpsys: &str) -> DeviceLockState {
    let asleep = dumpsys.contains("mWakefulness=Asleep")
        || dumpsys.contains("mWakefulness=Dozing")
        || dumpsys.contains("Display Power: state=OFF");
    let locked = dumpsys.contains("mDreamingLockscreen=true")
        || dumpsys.contains("isStatusBarKeyguard=true")
        || dumpsys.contains("mShowingLockscreen=true")
        || dumpsys.contains("mInputRestricted=true");
    DeviceLockState {
        awake: !asleep,
        locked,
    }
}

/// Extracts a PIN/password from a device's saved Note.
/// Supports plain `"050111"` as well as `"PIN: 050111"` or `"pass=050111"`.
pub fn extract_pin_from_note(note: &str) -> Option<String> {
    let trimmed = note.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["pin:", "pin=", "pass:", "pass=", "password:", "password=", "pw:", "pw="] {
        if let Some(pos) = lower.find(prefix) {
            let rest = trimmed[pos + prefix.len()..].trim();
            if let Some(tok) = rest.split_whitespace().next() {
                if !tok.is_empty() {
                    return Some(tok.to_string());
                }
            }
        }
    }
    Some(trimmed.to_string())
}

pub fn query_lock_state(adb: &Path, serial: &str) -> Result<DeviceLockState, String> {
    let out = new_hidden_command(adb)
        .args([
            "-s",
            serial,
            "shell",
            "dumpsys window | grep -E 'mDreamingLockscreen|isStatusBarKeyguard|mShowingLockscreen|mInputRestricted'; dumpsys power | grep -E 'mWakefulness=|Display Power:'",
        ])
        .output()
        .map_err(|e| format!("Failed to check lock state: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_lock_state(&text))
}

/// Smart multi-device unlock:
/// 1. Checks if each device is awake and unlocked first (skips safely so it never types into apps).
/// 2. Wakes the screen (`KEYCODE_WAKEUP`) and swipes up to dismiss swipe-lock or open PIN prompt.
/// 3. If still locked, enters either `override_pin` or that specific device's saved Note/PIN + Enter.
pub fn broadcast_unlock(
    serials: &[String],
    override_pin: Option<&str>,
) -> Result<Vec<BroadcastResult>, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let notes = load_config().device_notes;
    let sizes = screen_sizes(serials);
    let custom_pin = override_pin
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut results = Vec::with_capacity(serials.len());

    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let adb_ref = &adb;
                let device_pin = custom_pin.clone().or_else(|| {
                    notes
                        .get(serial)
                        .and_then(|n| extract_pin_from_note(n))
                });
                let (w, h) = sizes.get(serial).copied().unwrap_or((1080, 2340));

                scope.spawn(move || {
                    // The lock screen is on the phone's own screen: keys and text go there
                    // even when a second screen has Android's focus.
                    let main = display::main_target(serial);
                    let initial = match query_lock_state(adb_ref, serial) {
                        Ok(st) => st,
                        Err(e) => {
                            return BroadcastResult {
                                serial: serial.clone(),
                                ok: false,
                                message: e,
                            };
                        }
                    };

                    if initial.awake && !initial.locked {
                        return BroadcastResult {
                            serial: serial.clone(),
                            ok: true,
                            message: "Already awake & unlocked".to_string(),
                        };
                    }

                    // Step 1: Wake display if asleep/dozing
                    if !initial.awake {
                        let _ = new_hidden_command(adb_ref)
                            .args(["-s", serial, "shell", &main.input("keyevent KEYCODE_WAKEUP")])
                            .output();
                        thread::sleep(Duration::from_millis(600));
                    }

                    // Step 2: Swipe up to dismiss swipe-lock or reveal PIN/password prompt
                    let (x1, y1) = map_normalized_coords(w, h, 0.50, 0.82, false);
                    let (x2, y2) = map_normalized_coords(w, h, 0.50, 0.25, false);
                    let _ = new_hidden_command(adb_ref)
                        .args(["-s", serial, "shell", &main.input(&format!("swipe {x1} {y1} {x2} {y2} 260"))])
                        .output();
                    thread::sleep(Duration::from_millis(650));

                    // Re-check if swipe alone unlocked the phone
                    if let Ok(mid) = query_lock_state(adb_ref, serial) {
                        if !mid.locked {
                            return BroadcastResult {
                                serial: serial.clone(),
                                ok: true,
                                message: "Unlocked (swipe)".to_string(),
                            };
                        }
                    }

                    // Step 3: Enter device PIN/password if available
                    let Some(pin) = device_pin else {
                        return BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: "Still locked — save PIN in device Note (Devices tab) or set PIN on Unlock step".to_string(),
                        };
                    };

                    let escaped = escape_adb_input_text(&pin);
                    let _ = new_hidden_command(adb_ref)
                        .args([
                            "-s",
                            serial,
                            "shell",
                            &format!(
                                "{} && {}",
                                main.input(&format!("text {escaped}")),
                                main.input("keyevent KEYCODE_ENTER")
                            ),
                        ])
                        .output();
                    thread::sleep(Duration::from_millis(950));

                    match query_lock_state(adb_ref, serial) {
                        Ok(after) if !after.locked => BroadcastResult {
                            serial: serial.clone(),
                            ok: true,
                            message: "Unlocked with saved PIN".to_string(),
                        },
                        Ok(_) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: "PIN entered, but device still reports locked (check PIN or Xiaomi USB debugging Security settings)".to_string(),
                        },
                        Err(e) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: e,
                        },
                    }
                })
            })
            .collect();

        for h in handles {
            if let Ok(r) = h.join() {
                results.push(r);
            }
        }
    });

    Ok(results)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElement {
    pub text: String,
    pub content_desc: String,
    pub resource_id: String,
    pub class_name: String,
    pub clickable: bool,
    pub bounds: [u32; 4],
    pub center: [u32; 2],
}

pub fn parse_ui_tree(xml: &str) -> Vec<UiElement> {
    let mut elements = Vec::new();
    for chunk in xml.split("<node ").skip(1) {
        let tag_end = chunk.find('>').unwrap_or(chunk.len());
        let tag = &chunk[..tag_end];
        let Some(bounds_str) = extract_xml_attr(tag, "bounds") else {
            continue;
        };
        let Some((x1, y1, x2, y2)) = parse_bounds(bounds_str) else {
            continue;
        };
        let text = extract_xml_attr(tag, "text")
            .map(unescape_xml_attr)
            .unwrap_or_default();
        let content_desc = extract_xml_attr(tag, "content-desc")
            .map(unescape_xml_attr)
            .unwrap_or_default();
        let resource_id = extract_xml_attr(tag, "resource-id")
            .map(unescape_xml_attr)
            .unwrap_or_default();
        let class_name = extract_xml_attr(tag, "class")
            .map(unescape_xml_attr)
            .unwrap_or_default();
        let clickable = extract_xml_attr(tag, "clickable") == Some("true");

        if !clickable && text.trim().is_empty() && content_desc.trim().is_empty() {
            continue;
        }
        elements.push(UiElement {
            text,
            content_desc,
            resource_id,
            class_name,
            clickable,
            bounds: [x1, y1, x2, y2],
            center: [midpoint(x1, x2), midpoint(y1, y2)],
        });
    }
    elements
}

/// The screen's UI elements (of its second screen when that is where its actions go).
pub fn inspect_ui_tree(serial: &str) -> Result<Vec<UiElement>, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let t = display::target(serial)?;
    let dump = new_hidden_command(&adb)
        .args(["-s", serial, "shell", &ui_dump_command_for(&t)])
        .output()
        .map_err(|e| format!("Failed to dump UI tree: {e}"))?;
    if !dump.status.success() {
        return Err("uiautomator dump returned empty XML (is the phone unlocked?)".to_string());
    }
    let xml = ui_xml_from(&t, &dump.stdout)?;
    Ok(parse_ui_tree(&xml))
}

pub fn broadcast_install_apk(
    serials: &[String],
    apk_path: &Path,
) -> Result<Vec<BroadcastResult>, String> {
    if !apk_path.is_file() {
        return Err(format!("APK file not found: {}", apk_path.display()));
    }
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let mut results = Vec::with_capacity(serials.len());
    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let adb_ref = &adb;
                scope.spawn(move || {
                    let out = new_hidden_command(adb_ref)
                        .args(["-s", serial, "install", "-r", &apk_path.display().to_string()])
                        .output();
                    match out {
                        Ok(o) if o.status.success() => BroadcastResult {
                            serial: serial.clone(),
                            ok: true,
                            message: format!(
                                "Installed {}",
                                apk_path
                                    .file_name()
                                    .map(|f| f.to_string_lossy().to_string())
                                    .unwrap_or_default()
                            ),
                        },
                        Ok(o) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: format!(
                                "{} {}",
                                String::from_utf8_lossy(&o.stdout).trim(),
                                String::from_utf8_lossy(&o.stderr).trim()
                            )
                            .trim()
                            .to_string(),
                        },
                        Err(e) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: e.to_string(),
                        },
                    }
                })
            })
            .collect();
        for h in handles {
            if let Ok(r) = h.join() {
                results.push(r);
            }
        }
    });
    Ok(results)
}

pub fn broadcast_push_file(
    serials: &[String],
    local_path: &Path,
    remote_dir: &str,
) -> Result<Vec<BroadcastResult>, String> {
    if !local_path.is_file() {
        return Err(format!("Local file not found: {}", local_path.display()));
    }
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let mut results = Vec::with_capacity(serials.len());
    thread::scope(|scope| {
        let handles: Vec<_> = serials
            .iter()
            .map(|serial| {
                let adb_ref = &adb;
                scope.spawn(move || {
                    let out = new_hidden_command(adb_ref)
                        .args([
                            "-s",
                            serial,
                            "push",
                            &local_path.display().to_string(),
                            remote_dir,
                        ])
                        .output();
                    match out {
                        Ok(o) if o.status.success() => BroadcastResult {
                            serial: serial.clone(),
                            ok: true,
                            message: format!("Pushed to {remote_dir}"),
                        },
                        Ok(o) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: String::from_utf8_lossy(&o.stderr).trim().to_string(),
                        },
                        Err(e) => BroadcastResult {
                            serial: serial.clone(),
                            ok: false,
                            message: e.to_string(),
                        },
                    }
                })
            })
            .collect();
        for h in handles {
            if let Ok(r) = h.join() {
                results.push(r);
            }
        }
    });
    Ok(results)
}

/// Says in plain words why `adb install` failed, from its output (`Failure [INSTALL_FAILED_…]`
/// and the like). Unknown failures come back as adb's own short reason.
pub fn explain_install_error(raw: &str) -> String {
    let up = raw.to_ascii_uppercase();
    const REASONS: &[(&str, &str)] = &[
        ("VERSION_DOWNGRADE", "A newer version of this app is already on the phone. Uninstall it first to put this older one on."),
        ("UPDATE_INCOMPATIBLE", "The app on the phone was signed by someone else (another store or build). Uninstall it first; that deletes its data."),
        ("INSUFFICIENT_STORAGE", "Not enough free space on the phone."),
        ("OLDER_SDK", "The app needs a newer Android version than this phone has."),
        ("NO_MATCHING_ABIS", "The app isn't made for this phone's processor type."),
        ("ALREADY_EXISTS", "The app is already installed and couldn't be replaced."),
        ("USER_RESTRICTED", "The phone blocked the install. Turn on Install via USB in Developer options, or allow the prompt on the phone."),
        ("TEST_ONLY", "This is a developer test build, which Android won't install this way. Use a release build."),
        ("MISSING_SPLIT", "The app comes in several parts (split APKs) and this file is only one of them."),
        ("NO_CERTIFICATES", "The APK isn't signed, so Android won't install it."),
        ("INVALID_APK", "The file isn't a valid APK, or it's damaged. Download it again."),
        ("INSTALL_PARSE_FAILED", "The file isn't a valid APK, or it's damaged. Download it again."),
        ("INSTALL_FAILED_ABORTED", "The install was cancelled on the phone."),
    ];
    if let Some((_, reason)) = REASONS.iter().find(|(code, _)| up.contains(code)) {
        return reason.to_string();
    }
    explain_adb_error(raw)
}

/// Says in plain words why `adb push` failed, from adb's error text.
pub fn explain_push_error(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("no space left") {
        "Not enough free space on the phone.".to_string()
    } else if low.contains("permission denied") || low.contains("read-only file system") {
        "The phone didn't allow saving to its Download folder.".to_string()
    } else {
        explain_adb_error(raw)
    }
}

/// Plain words for adb's own connection errors; otherwise adb's last line, shortened.
fn explain_adb_error(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("unauthorized") {
        return "The phone hasn't allowed this PC yet. Tap Allow on the phone.".to_string();
    }
    if low.contains("device offline") || (low.contains("not found") && low.contains("device")) {
        return "The phone stopped answering. Unlock it, or plug it back in.".to_string();
    }
    let line = raw
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("");
    // `… Failure [INSTALL_FAILED_X: details]` → `INSTALL_FAILED_X: details`.
    let line = match line.find("Failure [") {
        Some(i) => line[i + 9..].split(']').next().unwrap_or(""),
        None => line.strip_prefix("adb: error: ").unwrap_or(line),
    }
    .trim();
    if line.is_empty() {
        return "adb gave no reason.".to_string();
    }
    let mut short: String = line.chars().take(140).collect();
    if short.len() < line.len() {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod install_error_tests {
    use super::{explain_install_error, explain_push_error};

    #[test]
    fn known_install_codes_get_plain_words() {
        let cases = [
            ("Performing Streamed Install\nadb: failed to install a.apk: Failure [INSTALL_FAILED_VERSION_DOWNGRADE]", "newer version"),
            ("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Package com.x signatures do not match previously installed version; ignoring!]", "signed by someone else"),
            ("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]", "free space"),
            ("Failure [INSTALL_FAILED_OLDER_SDK: Failed parse during installPackageLI]", "newer Android"),
            ("Failure [INSTALL_FAILED_NO_MATCHING_ABIS: Failed to extract native libraries, res=-113]", "processor"),
            ("Failure [INSTALL_FAILED_ALREADY_EXISTS]", "already installed"),
            ("Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]", "Install via USB"),
            ("Failure [INSTALL_FAILED_INVALID_APK: Split null was defined multiple times]", "valid APK"),
            ("Failure [INSTALL_FAILED_TEST_ONLY: installPackageLI]", "test build"),
            ("Failure [INSTALL_PARSE_FAILED_NOT_APK: Failed to parse /data/app/vmdl.tmp/base.apk]", "valid APK"),
            ("Failure [INSTALL_PARSE_FAILED_NO_CERTIFICATES: No signature found]", "isn't signed"),
            ("Failure [INSTALL_FAILED_MISSING_SPLIT: Missing split for com.x]", "split APKs"),
        ];
        for (raw, want) in cases {
            let got = explain_install_error(raw);
            assert!(got.contains(want), "{raw} -> {got}");
        }
    }

    #[test]
    fn unknown_failures_keep_adbs_reason() {
        assert_eq!(
            explain_install_error("adb: failed to install a.apk: Failure [INSTALL_FAILED_SOMETHING_NEW: odd]"),
            "INSTALL_FAILED_SOMETHING_NEW: odd"
        );
        assert_eq!(explain_install_error("Failure [INSTALL_FAILED_SOMETHING_NEW]"), "INSTALL_FAILED_SOMETHING_NEW");
        assert_eq!(explain_install_error("  \n "), "adb gave no reason.");
        assert!(explain_install_error("adb: device unauthorized.").contains("Tap Allow"));
        assert!(explain_install_error("adb: device 'abc' not found").contains("stopped answering"));
        assert!(explain_install_error(&"x".repeat(400)).ends_with('…'));
    }

    #[test]
    fn push_errors_get_plain_words() {
        assert!(explain_push_error("adb: error: failed to copy 'a' to '/sdcard/Download/a': remote No space left on device").contains("free space"));
        assert!(explain_push_error("adb: error: failed to copy: remote couldn't create file: Permission denied").contains("Download folder"));
        assert_eq!(explain_push_error("adb: error: cannot stat 'a': No such file"), "cannot stat 'a': No such file");
    }
}

pub fn broadcast_stop_app(
    serials: &[String],
    package: &str,
) -> Result<Vec<BroadcastResult>, String> {
    let pkg = validate_package_name(package)?;
    broadcast_shell_input(serials, |_| format!("am force-stop {pkg}"))
}

pub fn broadcast_clear_app(
    serials: &[String],
    package: &str,
) -> Result<Vec<BroadcastResult>, String> {
    let pkg = validate_package_name(package)?;
    broadcast_shell_input(serials, |_| format!("pm clear {pkg}"))
}

pub fn read_logcat(serial: &str, lines: usize) -> Result<String, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = new_hidden_command(&adb)
        .args(["-s", serial, "logcat", "-d", "-t", &lines.max(1).to_string()])
        .output()
        .map_err(|e| format!("Failed to read logcat: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub version: String,
    pub adb_found: bool,
    pub adb_path: Option<String>,
    pub adb_version: Option<String>,
    pub scrcpy_found: bool,
    pub scrcpy_path: Option<String>,
    pub scrcpy_version: Option<String>,
    pub online_devices: usize,
    pub unauthorized_devices: usize,
    pub active_mirrors: usize,
    pub agent_paused: bool,
    pub recommendations: Vec<String>,
    /// scrcpy is older than [`SCRCPY_RECOMMENDED`]: sound and several settings are left out.
    #[serde(default)]
    pub scrcpy_outdated: bool,
    /// The data folder (settings, automations, logs).
    #[serde(default)]
    pub data_folder: String,
    /// A file could be created and deleted in the data folder.
    #[serde(default)]
    pub data_folder_writable: bool,
    /// Files in the data folder that couldn't be read and were set aside (`*.unreadable-*`).
    #[serde(default)]
    pub set_aside_files: Vec<String>,
}

/// Oldest scrcpy that mirrors with every setting; `doctor` suggests an update below it.
pub const SCRCPY_RECOMMENDED: (u32, u32) = (2, 0);

/// True when a file can be created and deleted in `dir`.
fn folder_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".write-check-{}", std::process::id()));
    let created = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    created && fs::remove_file(&probe).is_ok()
}

/// Platform-tools version from `adb version` output ("Version 35.0.2-12147458" → "35.0.2"),
/// else the protocol version on the first line ("... version 1.0.41" → "1.0.41").
pub fn parse_adb_version(output: &str) -> Option<String> {
    let tools = output.lines().find_map(|l| {
        let v = l.trim().strip_prefix("Version ")?;
        let v = v.split(['-', ' ']).next()?.trim();
        (!v.is_empty()).then(|| v.to_string())
    });
    tools.or_else(|| {
        let first = output.lines().next()?;
        first
            .split_whitespace()
            .last()
            .filter(|w| w.starts_with(|c: char| c.is_ascii_digit()))
            .map(str::to_string)
    })
}

/// Installed adb version (see [`parse_adb_version`]), asked once per adb path and remembered
/// for this process.
pub fn adb_version() -> Option<String> {
    type Cached = Option<(PathBuf, Option<String>)>;
    static CACHE: Mutex<Cached> = Mutex::new(None);
    let path = find_adb()?;
    if let Ok(cache) = CACHE.lock() {
        if let Some((p, v)) = cache.as_ref() {
            if *p == path {
                return v.clone();
            }
        }
    }
    let version = new_hidden_command(&path)
        .arg("version")
        .output()
        .ok()
        .and_then(|o| parse_adb_version(&String::from_utf8_lossy(&o.stdout)));
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((path, version.clone()));
    }
    version
}

pub fn run_doctor() -> DoctorReport {
    let adb = find_adb();
    let scrcpy = find_scrcpy();
    let adb_version = adb.as_ref().and_then(|p| {
        new_hidden_command(p)
            .arg("version")
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .map(|s| s.trim().to_string())
            })
    });
    let scrcpy_version = scrcpy.as_ref().and_then(|p| {
        new_hidden_command(p)
            .arg("--version")
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .map(|s| s.trim().to_string())
            })
    });
    let devices = list_devices().unwrap_or_default();
    let online_devices = devices.iter().filter(|d| d.online).count();
    let unauthorized_devices = devices.iter().filter(|d| d.state == "unauthorized").count();
    let active_mirrors = active_sessions().len();
    let agent_paused = is_agent_paused();

    let mut recommendations = Vec::new();
    if adb.is_none() {
        recommendations.push("Install Android Platform Tools: winget install Google.PlatformTools".to_string());
    }
    if scrcpy.is_none() {
        recommendations.push("Install scrcpy: winget install Genymobile.scrcpy".to_string());
    }
    let scrcpy_outdated = scrcpy_version
        .as_deref()
        .and_then(parse_scrcpy_version)
        .is_some_and(|v| v < SCRCPY_RECOMMENDED);
    if scrcpy_outdated {
        recommendations.push(format!(
            "Update scrcpy: winget upgrade Genymobile.scrcpy (this one is older than {}.{}, so sound and several settings are left out of mirrors).",
            SCRCPY_RECOMMENDED.0, SCRCPY_RECOMMENDED.1
        ));
    }
    let data_dir = app_data_dir();
    let data_folder_writable = folder_is_writable(&data_dir);
    if !data_folder_writable {
        recommendations.push(format!(
            "MirrorPilot can't save files in its data folder ({}), so settings and automations won't be kept. Check that the disk isn't full and that you can write to that folder.",
            data_dir.display()
        ));
    }
    let set_aside_files = set_aside_files_in(&data_dir);
    if !set_aside_files.is_empty() {
        recommendations.push(format!(
            "Some saved files couldn't be read and were set aside in the data folder: {}. MirrorPilot started fresh for them; open the data folder to look at or delete them.",
            set_aside_files.join(", ")
        ));
    }
    if unauthorized_devices > 0 {
        recommendations.push("Unlock your phone and accept the 'Allow USB debugging' prompt.".to_string());
    }
    if online_devices == 0 && adb.is_some() {
        recommendations.push("Connect an Android device via USB (with USB Debugging enabled) or Wi-Fi ADB.".to_string());
    }

    DoctorReport {
        version: env!("CARGO_PKG_VERSION").to_string(),
        adb_found: adb.is_some(),
        adb_path: adb.map(|p| p.display().to_string()),
        adb_version,
        scrcpy_found: scrcpy.is_some(),
        scrcpy_path: scrcpy.map(|p| p.display().to_string()),
        scrcpy_version,
        online_devices,
        unauthorized_devices,
        active_mirrors,
        agent_paused,
        recommendations,
        scrcpy_outdated,
        data_folder: data_dir.display().to_string(),
        data_folder_writable,
        set_aside_files,
    }
}

/// Opens a PowerShell window to install missing `scrcpy` + `adb` prerequisites via WinGet.
#[cfg(windows)]
pub fn launch_winget_prereq_install() -> Result<(), String> {
    Command::new("powershell.exe")
        .args([
            "-NoExit",
            "-Command",
            "winget install -e --id Genymobile.scrcpy --accept-package-agreements --accept-source-agreements; winget install -e --id Google.PlatformTools --accept-package-agreements --accept-source-agreements; Write-Host 'Done! Restart MirrorPilot.' -ForegroundColor Green",
        ])
        .spawn()
        .map_err(|e| format!("Failed to open WinGet installer: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_winget_prereq_install() -> Result<(), String> {
    Err("WinGet installer is Windows-only.".to_string())
}

/// Single-instance guard for the GUI: returns `true` if this process is the primary instance.
/// If another `ADB Mirror` GUI is already open, brings that existing window to the foreground
/// and returns `false` so the duplicate launch can exit cleanly.
#[cfg(windows)]
pub fn acquire_single_instance_or_focus() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    // One mutex for both launchers (`mirrorpilot-gui` and `adb-mirror-gui`).
    let mutex_name = wide(brand::GUI_MUTEX_NAME);

    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        if !handle.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            // The running cockpit may be a new (MirrorPilot) or an old (ADB Mirror) build.
            for title in [brand::PRODUCT_NAME, brand::legacy::PRODUCT_NAME] {
                let title = wide(title);
                let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
                if !hwnd.is_null() {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                    break;
                }
            }
            return false;
        }
        // Intentionally leak mutex handle for the lifetime of the primary GUI process
        let _ = handle;
    }
    true
}

#[cfg(not(windows))]
pub fn acquire_single_instance_or_focus() -> bool {
    true
}

pub fn launch_gui_detached() -> Result<(), String> {
    let current = env::current_exe().map_err(|e| e.to_string())?;
    let dir = current.parent().map(Path::to_path_buf).unwrap_or_default();
    // Prefer the MirrorPilot GUI; fall back to an older side-by-side `adb-mirror-gui`.
    let candidates = [brand::GUI_NAME, brand::legacy::GUI_NAME]
        .map(|name| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)));
    let gui_exe = candidates
        .iter()
        .find(|p| p.is_file())
        .cloned()
        .unwrap_or_else(|| candidates[0].clone());

    if !gui_exe.is_file() {
        return Err(format!("GUI binary not found at {}", gui_exe.display()));
    }

    let mut cmd = Command::new(&gui_exe);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    {
        let _guard = NoInheritStdHandlesGuard::acquire();
        cmd.spawn()
            .map_err(|e| format!("Failed to launch GUI: {e}"))?;
    }
    Ok(())
}

/// Brings the mirror window of the scrcpy process `pid` to the front, restoring it when
/// minimised. False when that process shows no window.
#[cfg(windows)]
pub fn focus_mirror_window(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
        ShowWindow, SW_RESTORE,
    };

    struct Ctx {
        pid: u32,
        found: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.pid && IsWindowVisible(hwnd) != 0 {
            ctx.found = hwnd;
            return 0;
        }
        1
    }

    // Shown in the all-phones window: bring that forward, with this phone ready for typing.
    if gridview::focus_phone(pid) {
        return true;
    }
    let mut ctx = Ctx {
        pid,
        found: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_proc), (&mut ctx as *mut Ctx) as LPARAM);
        if ctx.found.is_null() {
            return false;
        }
        if IsIconic(ctx.found) != 0 {
            ShowWindow(ctx.found, SW_RESTORE);
        }
        SetForegroundWindow(ctx.found);
    }
    true
}

#[cfg(not(windows))]
pub fn focus_mirror_window(_pid: u32) -> bool {
    false
}

/// Neatly tiles all active mirrored `scrcpy` windows side-by-side inside the primary
/// monitor work area, automatically wrapping into additional rows when needed.
#[cfg(windows)]
pub fn tile_mirror_windows() -> Result<usize, String> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SetWindowPos,
        SystemParametersInfoW, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };

    let sessions = active_sessions();
    if sessions.is_empty() {
        return Ok(0);
    }

    let pids: Vec<u32> = sessions.iter().map(|s| s.pid).collect();
    let mut found: Vec<(u32, HWND, i32, i32)> = Vec::new();

    struct Ctx<'a> {
        pids: &'a [u32],
        found: &'a mut Vec<(u32, HWND, i32, i32)>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx<'_>);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if ctx.pids.contains(&pid) && !ctx.found.iter().any(|(p, _, _, _)| *p == pid) {
            let mut rect: RECT = std::mem::zeroed();
            let (width, height) = if GetWindowRect(hwnd, &mut rect) != 0 {
                (
                    (rect.right - rect.left).max(260),
                    (rect.bottom - rect.top).max(360),
                )
            } else {
                (340, 680)
            };
            ctx.found.push((pid, hwnd, width, height));
        }
        1
    }

    let mut ctx = Ctx {
        pids: &pids,
        found: &mut found,
    };
    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    unsafe {
        EnumWindows(Some(enum_proc), (&mut ctx as *mut Ctx<'_>) as LPARAM);
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            (&mut work as *mut RECT) as *mut std::ffi::c_void,
            0,
        );
    }

    // Preserve session start order so tiling is deterministic
    found.sort_by_key(|(pid, _, _, _)| pids.iter().position(|p| p == pid).unwrap_or(usize::MAX));

    let margin = 24i32;
    let gap = 14i32;
    let start_x = work.left + margin;
    let max_right = work.right - margin;
    let mut x = start_x;
    let mut y = work.top + margin;
    let mut row_height = 0i32;
    let count = found.len();

    for (_, hwnd, width, height) in found {
        if x > start_x && x + width > max_right {
            x = start_x;
            y += (row_height / 2).max(120);
            row_height = 0;
        }
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        x += width + gap;
        row_height = row_height.max(height);
    }

    Ok(count)
}

#[cfg(not(windows))]
pub fn tile_mirror_windows() -> Result<usize, String> {
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own_screen() -> display::Target {
        display::Target { second: None, second_open: false }
    }

    fn second_screen(id: u32) -> display::Target {
        display::Target {
            second: Some(display::SecondScreen { id, width: 1920, height: 1080 }),
            second_open: true,
        }
    }

    #[test]
    fn a_package_opens_with_monkey_then_am_start() {
        let cmd = launch_app_command("com.example.app", own_screen());
        assert!(cmd.starts_with(
            "monkey -p com.example.app -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || {"
        ));
        assert!(cmd.contains(
            "am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -p com.example.app"
        ));
        // `am start` exits 0 when it opens nothing: its output decides.
        assert!(cmd.contains(r#"case "$out" in *Error*) echo "$out" >&2; exit 1;; esac"#));
        assert!(cmd.ends_with("; }"));
    }

    #[test]
    fn an_activity_or_a_second_screen_uses_am_start_only() {
        let cmd = launch_app_command("com.example.app/.Main", own_screen());
        assert!(cmd.starts_with("out=$(am start -n com.example.app/.Main 2>&1);"));
        assert!(!cmd.contains("monkey"));

        let cmd = launch_app_command("com.example.app", second_screen(2));
        assert!(cmd.starts_with(
            "out=$(am start --display 2 -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -p com.example.app 2>&1);"
        ));
        assert!(!cmd.contains("monkey"));

        let cmd = launch_app_command("com.example.app/.Main", second_screen(3));
        assert!(cmd.starts_with("out=$(am start --display 3 -n com.example.app/.Main 2>&1);"));

        // A second screen is open but this action is for the phone's own screen.
        let main = display::Target { second: None, second_open: true };
        assert!(launch_app_command("com.example.app", main).starts_with("out=$(am start --display 0 "));
    }

    #[test]
    fn launch_errors_in_plain_words() {
        let not_installed = "Starting: Intent { act=android.intent.action.MAIN pkg=com.nope }\n\
            Error: Activity not started, unable to resolve Intent { act=android.intent.action.MAIN pkg=com.nope }";
        assert_eq!(
            explain_launch_error("com.nope", not_installed),
            "Couldn't open com.nope: no app with that name is installed, or it has no screen to open."
        );
        let no_activity = "Starting: Intent { cmp=com.nope/.X }\nError type 3\n\
            Error: Activity class {com.nope/com.nope.X} does not exist.";
        assert_eq!(
            explain_launch_error("com.nope/.X", no_activity),
            "Couldn't open com.nope/.X: that app or screen isn't on this phone."
        );
        assert_eq!(
            explain_launch_error("com.a", "Error: Permission Denial: starting Intent"),
            "Couldn't open com.a: Permission Denial: starting Intent"
        );
        assert_eq!(explain_launch_error("com.a", ""), "Couldn't open com.a.");
        // Not `am` output (no phone, no second screen): kept as it is.
        assert_eq!(
            explain_launch_error("com.a", "error: device 'X' not found"),
            "error: device 'X' not found"
        );
    }

    fn pause_test_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "mirrorpilot-pause-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_profile_starts_paused_and_remembers_it() {
        let dir = pause_test_dir("fresh");
        let st = agent_pause_state_in(&dir);
        assert!(st.is_paused());
        // The default is written down, so later state files don't lift the pause.
        fs::write(dir.join("config.json"), "{}").unwrap();
        assert!(agent_pause_state_in(&dir).is_paused());
        let saved = fs::read_to_string(dir.join("agent_pause.json")).unwrap();
        assert!(saved.contains("\"paused\": true"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn data_test_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "mirrorpilot-data-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Set-aside files in `dir` (there must be exactly one) and its contents.
    fn only_set_aside(dir: &Path) -> (String, Vec<u8>) {
        let names = set_aside_data_files_in_for_tests(dir);
        assert_eq!(names.len(), 1, "{names:?}");
        let bytes = fs::read(dir.join(&names[0])).unwrap();
        (names[0].clone(), bytes)
    }

    /// A config.json written by v0.7.0 itself (`adb-mirror rename` / `note` in an empty
    /// profile), then edited to non-default values the v0.7.0 Settings page can set.
    const V070_CONFIG: &str = include_str!("../tests/fixtures/v0.7.0/config.json");

    #[test]
    fn file_stamp_is_utc_date_and_time() {
        assert_eq!(file_stamp(0), "19700101-000000");
        assert_eq!(file_stamp(1_765_443_600), "20251211-090000");
        assert_eq!(file_stamp(951_782_400 + 86_399), "20000229-235959");
    }

    #[test]
    fn v070_config_loads_unchanged() {
        let dir = data_test_dir("v070-config");
        let path = dir.join("config.json");
        fs::write(&path, V070_CONFIG).unwrap();
        let cfg = load_config_from(&path);
        assert!(set_aside_files_in(&dir).is_empty());
        assert!(cfg.always_on_top && cfg.stay_awake && cfg.turn_screen_off && cfg.no_audio);
        assert!(!cfg.borderless);
        assert_eq!(cfg.max_size, Some(1024));
        assert_eq!(cfg.max_fps, Some(30));
        assert_eq!(cfg.bit_rate.as_deref(), Some("4M"));
        assert!(cfg.auto_mirror_on_launch && cfg.keyboard_uhid && cfg.wifi_optimize);
        assert!(!cfg.auto_reconnect);
        assert_eq!(cfg.device_aliases["FAKE0001"], "Test phone A");
        assert_eq!(cfg.device_aliases["192.168.0.50:5555"], "Test tablet");
        assert_eq!(cfg.device_notes["192.168.0.50:5555"], "legacy plain note");
        assert_eq!(cfg.saved_wifi_hosts, vec!["192.168.0.50:5555".to_string()]);
        assert_eq!(cfg.extra_args, vec!["--window-borderless".to_string()]);
        // New settings start off.
        assert_eq!(cfg.video_source, VideoSource::Screen);
        assert!(!cfg.h265 && !cfg.lock_on_close && !cfg.card_previews && !cfg.one_window);

        let original: serde_json::Value = serde_json::from_str(V070_CONFIG).unwrap();
        let stored_pin = original["device_notes"]["FAKE0001"].as_str().unwrap();
        // The encrypted PIN decrypts on the Windows account that wrote the fixture; anywhere
        // else (CI) it can't, and must be kept exactly as stored instead of dropped.
        match cfg.device_notes.get("FAKE0001") {
            Some(pin) => assert_eq!(pin, "0000"),
            None => assert_eq!(cfg.locked_notes["FAKE0001"], stored_pin),
        }

        // Saving again keeps every v0.7.0 value (and adds only new keys).
        save_config_to(&path, &cfg).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for (key, value) in original.as_object().unwrap() {
            if key == "device_notes" {
                continue;
            }
            assert_eq!(&saved[key], value, "{key}");
        }
        // Plain notes from older versions are encrypted on save (as v0.7.0 does too).
        assert_eq!(
            load_config_from(&path).device_notes["192.168.0.50:5555"],
            "legacy plain note"
        );
        let saved_pin = saved["device_notes"]["FAKE0001"].as_str().unwrap();
        if cfg.locked_notes.contains_key("FAKE0001") {
            assert_eq!(saved_pin, stored_pin);
        } else {
            assert!(saved_pin.starts_with("dpapi:"));
            assert_eq!(load_config_from(&path).device_notes["FAKE0001"], "0000");
        }
        assert!(saved.get("dismissed_set_aside").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_config_fills_in_defaults() {
        let dir = data_test_dir("partial-config");
        let path = dir.join("config.json");
        fs::write(&path, r#"{ "device_aliases": { "FAKE0001": "Desk phone" }, "no_audio": true }"#)
            .unwrap();
        let cfg = load_config_from(&path);
        assert!(set_aside_files_in(&dir).is_empty());
        assert_eq!(cfg.device_aliases["FAKE0001"], "Desk phone");
        assert!(cfg.no_audio);
        assert!(cfg.stay_awake && cfg.wifi_optimize && cfg.auto_reconnect);
        assert_eq!(cfg.max_fps, Some(60));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_config_is_set_aside_not_overwritten() {
        let dir = data_test_dir("bad-config");
        let path = dir.join("config.json");
        let bad: &[u8] = b"{ \"device_aliases\": { \"FAKE0001\": \"Desk phone\" ";
        fs::write(&path, bad).unwrap();
        let cfg = load_config_from(&path);
        assert!(cfg.device_aliases.is_empty(), "defaults are used");
        assert!(!path.exists(), "the damaged file was moved, not left to be overwritten");
        let (kept, bytes) = only_set_aside(&dir);
        assert!(kept.starts_with("config.json.unreadable-"), "{kept}");
        assert_eq!(bytes, bad);
        assert!(
            data_warnings_snapshot().iter().any(|w| w.kept_as.as_deref() == Some(kept.as_str())
                && w.message.contains("default settings are in use")),
            "a warning names the kept file"
        );

        // The next save writes a fresh file and leaves the kept one alone.
        save_config_to(&path, &cfg).unwrap();
        assert!(path.exists());
        assert_eq!(only_set_aside(&dir), (kept, bad.to_vec()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_moves_an_unreadable_config_aside_first() {
        let dir = data_test_dir("save-over-bad");
        let path = dir.join("config.json");
        for bad in ["", "not json", r#"{"stay_awake":"yes"}"#] {
            for name in set_aside_files_in(&dir) {
                fs::remove_file(dir.join(name)).unwrap();
            }
            fs::write(&path, bad).unwrap();
            save_config_to(&path, &MirrorOptions::default()).unwrap();
            let (_, bytes) = only_set_aside(&dir);
            assert_eq!(bytes, bad.as_bytes());
            assert!(serde_json::from_slice::<MirrorOptions>(&fs::read(&path).unwrap()).is_ok());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undecryptable_note_is_kept_on_save() {
        let dir = data_test_dir("locked-note");
        let path = dir.join("config.json");
        // Valid hex, but not a DPAPI blob for this account.
        let stored = "dpapi:00112233";
        fs::write(
            &path,
            format!(r#"{{ "device_notes": {{ "FAKE0001": "{stored}", "FAKE0002": "plain" }} }}"#),
        )
        .unwrap();
        let mut cfg = load_config_from(&path);
        if cfg!(windows) {
            assert!(!cfg.device_notes.contains_key("FAKE0001"), "not shown or typed");
            assert_eq!(cfg.locked_notes["FAKE0001"], stored);
        }
        cfg.device_aliases.insert("FAKE0002".into(), "Desk phone".into());
        save_config_to(&path, &cfg).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["device_notes"]["FAKE0001"], stored);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_profile_without_pause_file_keeps_agents_allowed() {
        let dir = pause_test_dir("existing");
        fs::write(dir.join("config.json"), "{}").unwrap();
        assert_eq!(agent_pause_state_in(&dir), AgentPause::Allowed);
        assert!(!dir.join("agent_pause.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_or_unreadable_pause_file_fails_closed() {
        let dir = pause_test_dir("malformed");
        fs::write(dir.join("config.json"), "{}").unwrap();
        for bad in ["", "not json", "{}", r#"{"paused":"no"}"#, r#"{"paused":null}"#] {
            fs::write(dir.join("agent_pause.json"), bad).unwrap();
            assert_eq!(agent_pause_state_in(&dir), AgentPause::Unreadable, "{bad:?}");
            assert!(agent_pause_state_in(&dir).is_paused());
        }
        // A read error other than "not found" (here: a directory) also fails closed.
        fs::remove_file(dir.join("agent_pause.json")).unwrap();
        fs::create_dir(dir.join("agent_pause.json")).unwrap();
        assert_eq!(agent_pause_state_in(&dir), AgentPause::Unreadable);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_pause_file_is_respected() {
        let dir = pause_test_dir("valid");
        let path = dir.join("agent_pause.json");
        write_agent_pause(&path, false, Some("test")).unwrap();
        assert_eq!(agent_pause_state_in(&dir), AgentPause::Allowed);
        write_agent_pause(&path, true, Some("GUI Human Takeover")).unwrap();
        assert_eq!(
            agent_pause_state_in(&dir),
            AgentPause::Paused {
                reason: Some("GUI Human Takeover".into())
            }
        );
        // Files written by older versions (no reason field) still parse.
        fs::write(&path, r#"{"paused":false}"#).unwrap();
        assert_eq!(agent_pause_state_in(&dir), AgentPause::Allowed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_parse_wm_size() {
        assert_eq!(parse_wm_size("Physical size: 1080x2340\n"), Some((1080, 2340)));
        assert_eq!(
            parse_wm_size("Physical size: 1080x2400\nOverride size: 720x1600\n"),
            Some((720, 1600))
        );
        assert_eq!(parse_wm_size("invalid output"), None);
    }

    #[test]
    fn wm_size_skips_lines_without_a_size() {
        assert_eq!(parse_wm_size("Physical size: 1080x2400"), Some((1080, 2400)));
        assert_eq!(
            parse_wm_size("Physical size: 1440x3120\r\nOverride size: 1080x2340\r\n"),
            Some((1080, 2340))
        );
        // An unrelated line before and after no longer ends the parse.
        assert_eq!(
            parse_wm_size("WARNING: linker: something\nPhysical size: 1080x2400\nDone\n"),
            Some((1080, 2400))
        );
        assert_eq!(
            parse_wm_size("Notice\nPhysical size: 1080x2400\nOverride size: 720x1600\nend\n"),
            Some((720, 1600))
        );
        assert_eq!(parse_wm_size(""), None);
        assert_eq!(parse_wm_size("\n\n"), None);
    }

    #[test]
    fn online_serials_follow_adb_devices_order() {
        let out = "* daemon not running; starting now at tcp:5037\r\n\
                   * daemon started successfully\r\n\
                   List of devices attached\r\n\
                   R58M123ABC             device usb:1-1 product:a52 model:SM_A525F device:a52q transport_id:3\r\n\
                   192.168.1.20:5555      offline transport_id:4\r\n\
                   emulator-5554          device product:sdk model:sdk device:emu transport_id:1\r\n\
                   0123456789             unauthorized usb:1-2 transport_id:5\r\n\
                   lonely\r\n\
                   adb-XYZ._adb-tls-connect._tcp device transport_id:6\r\n\
                   \r\n";
        assert_eq!(
            parse_online_serials(out),
            ["R58M123ABC", "emulator-5554", "adb-XYZ._adb-tls-connect._tcp"]
        );
        assert!(parse_online_serials("List of devices attached\n\n").is_empty());
        assert!(parse_online_serials("").is_empty());
    }

    #[test]
    fn tool_path_is_remembered_while_the_file_exists() {
        static CACHE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
        let dir = data_test_dir("tool-cache");
        let exe = dir.join("tool.exe");
        fs::write(&exe, b"x").unwrap();
        // Never found: searched again on the next call.
        assert_eq!(cached_tool_path(&CACHE, || None), None);
        assert_eq!(cached_tool_path(&CACHE, || Some(exe.clone())), Some(exe.clone()));
        // Still a file: no new search.
        assert_eq!(cached_tool_path(&CACHE, || panic!("searched again")), Some(exe.clone()));
        // Gone: searched again.
        fs::remove_file(&exe).unwrap();
        assert_eq!(cached_tool_path(&CACHE, || None), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_map_normalized_coords() {
        assert_eq!(map_normalized_coords(1080, 2400, 0.5, 0.5, false), (540, 1200));
        assert_eq!(map_normalized_coords(1080, 2400, 0.5, 0.5, true), (1200, 540));
        assert_eq!(map_normalized_coords(720, 1612, 0.0, 0.0, false), (0, 0));
        assert_eq!(map_normalized_coords(720, 1612, 1.5, 1.5, false), (719, 1611));
    }

    #[test]
    fn test_escape_adb_input_text() {
        assert_eq!(escape_adb_input_text("hello world"), "hello%sworld");
        assert_eq!(escape_adb_input_text("a&b;c"), "a\\&b\\;c");
        assert_eq!(escape_adb_input_text("line1\r\nline2"), "line1line2");
    }

    #[test]
    fn test_validators_and_png_magic() {
        assert!(validate_package_name("com.android.chrome").is_ok());
        assert!(validate_package_name("com.app/com.app.Main").is_ok());
        assert!(validate_package_name("com.app; rm -rf /").is_err());
        assert!(validate_package_name("   ").is_err());

        assert_eq!(validate_keycode("home").unwrap(), "KEYCODE_HOME");
        assert_eq!(validate_keycode("KEYCODE_BACK").unwrap(), "KEYCODE_BACK");
        assert_eq!(validate_keycode("26").unwrap(), "26");
        assert!(validate_keycode("HOME; echo pwn").is_err());

        assert!(is_valid_png(b"\x89PNG\r\n\x1a\n\x00\x00"));
        assert!(!is_valid_png(b"not a png file"));
    }

    #[test]
    fn test_infer_transport() {
        assert_eq!(infer_transport("K7ENW19708002130"), Transport::Usb);
        assert_eq!(infer_transport("192.168.68.128:5555"), Transport::Wifi);
        assert_eq!(infer_transport("emulator-5554"), Transport::Emulator);
    }

    /// What `adb exec-out screencap` printing `bytes` successfully looks like.
    #[cfg(windows)]
    fn ok_output(bytes: Vec<u8>) -> Output {
        use std::os::windows::process::ExitStatusExt;
        Output { status: std::process::ExitStatus::from_raw(0), stdout: bytes, stderr: Vec::new() }
    }

    #[test]
    fn screenshots_are_raw_over_usb_only() {
        assert_eq!(ShotFormat::for_transport(Transport::Usb, false), ShotFormat::Raw);
        assert_eq!(ShotFormat::for_transport(Transport::Wifi, false), ShotFormat::Png);
        assert_eq!(ShotFormat::for_transport(Transport::Emulator, false), ShotFormat::Png);
        assert_eq!(ShotFormat::for_transport(Transport::Usb, true), ShotFormat::Png, "raw couldn't be read");
        assert_eq!(ShotFormat::for_serial("192.168.68.128:5555"), ShotFormat::Png);
        assert_eq!(ShotFormat::for_serial("emulator-5554"), ShotFormat::Png);
        assert_eq!(ShotFormat::for_serial("USBTEST0001"), ShotFormat::Raw);
        assert_eq!(ShotFormat::Raw.screencap_args(), ["screencap"]);
        assert_eq!(ShotFormat::Png.screencap_args(), ["screencap", "-p"]);
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_raw_screenshot_switches_that_phone_to_png() {
        let serial = "USBTEST-UNREADABLE";
        assert_eq!(ShotFormat::for_serial(serial), ShotFormat::Raw);
        // Format 99 doesn't exist.
        let mut bad = Vec::new();
        for v in [1u32, 1, 99] {
            bad.extend_from_slice(&v.to_le_bytes());
        }
        bad.extend_from_slice(&[0; 4]);
        assert!(Screenshot::from_output(ShotFormat::Raw, ok_output(bad), serial).is_err());
        assert_eq!(ShotFormat::for_serial(serial), ShotFormat::Png);
        assert_eq!(ShotFormat::for_serial("USBTEST-OTHER"), ShotFormat::Raw, "only that phone");
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_second_screen_shot_keeps_raw_for_the_phone() {
        let serial = "USBTEST-SECOND-SCREEN";
        let mut bad = Vec::new();
        for v in [1u32, 1, 99] {
            bad.extend_from_slice(&v.to_le_bytes());
        }
        bad.extend_from_slice(&[0; 4]);
        assert!(Screenshot::from_second_screen_output(ok_output(bad), serial).is_err());
        assert_eq!(ShotFormat::for_serial(serial), ShotFormat::Raw, "its own screen stays raw");
        let mut good = Vec::new();
        for v in [1u32, 1, 1] {
            good.extend_from_slice(&v.to_le_bytes());
        }
        good.extend_from_slice(&[10, 20, 30, 255]);
        let shot = Screenshot::from_second_screen_output(ok_output(good), serial).unwrap();
        assert_eq!(shot.format, ShotFormat::Raw);
        assert_eq!(shot.gray().unwrap().w, 1);
    }

    #[cfg(windows)]
    #[test]
    fn raw_and_png_screenshots_give_the_same_pixels() {
        let rgb = [255u8, 0, 0, 10, 20, 30, 200, 200, 200];
        // Raw: width, height, format 1 (RGBA_8888), colour space, then the pixels.
        let mut raw = Vec::new();
        for v in [3u32, 1, 1, 0] {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        for c in rgb.chunks(3) {
            raw.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, 3, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        let raw = Screenshot::from_output(ShotFormat::Raw, ok_output(raw), "USBTEST-SAME").unwrap();
        let png = Screenshot::from_output(ShotFormat::Png, ok_output(png), "USBTEST-SAME").unwrap();
        assert_eq!(raw.gray().unwrap(), png.gray().unwrap());
        assert_eq!(raw.rgb().unwrap(), png.rgb().unwrap());
        assert_eq!(raw.rgba().unwrap(), png.rgba().unwrap());
        assert_eq!(raw.rgb().unwrap().px, rgb);
    }

    /// Needs the test emulator (never a real phone; nothing here taps):
    /// `$env:MP_TEST_SERIAL="emulator-5554"; cargo test raw_and_png_match_on_the_emulator -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn raw_and_png_match_on_the_emulator() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        assert!(serial.starts_with("emulator-"), "only on the emulator");
        let adb = find_adb().expect("adb");
        let take = |format: ShotFormat| {
            let t = std::time::Instant::now();
            let out = new_hidden_command(&adb).args(["-s", &serial, "exec-out"]).args(format.screencap_args()).output().unwrap();
            let shot = Screenshot::from_output(format, out, &serial).unwrap();
            let gray = shot.gray().unwrap();
            println!("{format:?}: {} bytes, {}x{} in {} ms", shot.bytes.len(), gray.w, gray.h, t.elapsed().as_millis());
            gray
        };
        let (raw, png) = (take(ShotFormat::Raw), take(ShotFormat::Png));
        assert_eq!((raw.w, raw.h), (png.w, png.h));
        // Taken a moment apart: the clock may tick, nothing else should differ.
        let same = raw.px.iter().zip(&png.px).filter(|(a, b)| a == b).count();
        println!("{:.2}% of pixels identical", same as f64 * 100.0 / raw.px.len() as f64);
        assert!(same * 100 >= raw.px.len() * 99);
    }

    #[test]
    fn test_allocate_port_range_avoids_used() {
        let mut store = SessionStore::default();
        let (p1, _) = allocate_port_range(&store, "192.168.68.128:5555");
        store.sessions.insert(
            "192.168.68.128:5555".to_string(),
            MirrorSession {
                serial: "192.168.68.128:5555".to_string(),
                model: None,
                pid: 99999,
                port: p1,
                started_at_unix: 0,
                window_title: String::new(),
                log_path: String::new(),
                second_screen: false,
            },
        );
        let (p2, _) = allocate_port_range(&store, "192.168.68.128:5555");
        assert_ne!(p1, p2);
    }

    #[test]
    fn ui_label_count_counts_only_elements_with_text() {
        let xml = r#"<hierarchy><node text="" content-desc="" bounds="[0,0][9,9]"><node text="Play" bounds="[0,0][5,5]" /><node text=" " content-desc="Menu" bounds="[0,0][5,5]" /><node text="" bounds="[0,0][5,5]" /></node></hierarchy>"#;
        assert_eq!(ui_label_count(xml), 2);
        assert_eq!(ui_label_count("<hierarchy><node bounds=\"[0,0][9,9]\" /></hierarchy>"), 0);
        assert!(ocr::OcrMode::Auto.should_read(Some(ui_label_count(xml))));
    }

    #[test]
    fn test_find_ui_node_center() {
        let xml = r#"<hierarchy><node text="" bounds="[0,0][1080,2400]" /><node text="Settings" content-desc="" bounds="[100,200][300,400]" /><node text="Settings shortcut" bounds="[0,0][1080,600]" /></hierarchy>"#;
        // Exact match wins over substring and larger box
        assert_eq!(
            find_ui_node_center(xml, "settings", false),
            Some((200, 300, "Settings".to_string()))
        );
        assert_eq!(
            find_ui_node_center(xml, "shortcut", false),
            Some((540, 300, "Settings shortcut".to_string()))
        );
        assert_eq!(find_ui_node_center(xml, "shortcut", true), None);
    }

    #[test]
    fn test_parse_lock_state() {
        let locked_asleep = "mInputRestricted=true mDreamingLockscreen=true mWakefulness=Asleep";
        let st = parse_lock_state(locked_asleep);
        assert!(!st.awake);
        assert!(st.locked);

        let xiaomi_dozing = "mInputRestricted=true mDreamingLockscreen=true mWakefulness=Dozing";
        let st2 = parse_lock_state(xiaomi_dozing);
        assert!(!st2.awake);
        assert!(st2.locked);

        let unlocked = "mInputRestricted=false mDreamingLockscreen=false mWakefulness=Awake";
        let st3 = parse_lock_state(unlocked);
        assert!(st3.awake);
        assert!(!st3.locked);
    }

    #[test]
    fn test_extract_pin_from_note() {
        assert_eq!(extract_pin_from_note("050111"), Some("050111".to_string()));
        assert_eq!(
            extract_pin_from_note("PIN: 050111 (Xiaomi)"),
            Some("050111".to_string())
        );
        assert_eq!(
            extract_pin_from_note("pass=abc123"),
            Some("abc123".to_string())
        );
        assert_eq!(extract_pin_from_note("   "), None);
    }

    #[test]
    fn test_parse_battery_info() {
        let sample = "  AC powered: false\n  USB powered: true\n  status: 2\n  level: 78\n";
        assert_eq!(parse_battery_info(sample), (Some(78), true));
        let discharging = "  AC powered: false\n  USB powered: false\n  status: 3\n  level: 64\n";
        assert_eq!(parse_battery_info(discharging), (Some(64), false));
    }

    #[test]
    fn test_parse_ui_tree() {
        let xml = r#"<hierarchy><node text="" clickable="false" bounds="[0,0][1080,2400]" /><node text="Submit" content-desc="" resource-id="com.app:id/btn" class="android.widget.Button" clickable="true" bounds="[100,200][300,280]" /></hierarchy>"#;
        let nodes = parse_ui_tree(xml);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].text, "Submit");
        assert_eq!(nodes[0].center, [200, 240]);
    }

    #[test]
    fn test_dpapi_note_roundtrip() {
        let enc = encrypt_note_dpapi("secret-1234");
        let dec = decrypt_note_dpapi(&enc).unwrap();
        assert_eq!(dec, "secret-1234");
        // Plaintext fallback still works for legacy configs
        assert_eq!(decrypt_note_dpapi("legacy-pin").as_deref(), Some("legacy-pin"));
    }

    #[test]
    fn notes_that_look_encrypted_are_still_encrypted_and_read_back() {
        let dir = data_test_dir("dpapi-lookalike");
        let path = dir.join("config.json");
        let mut cfg = MirrorOptions::default();
        for (serial, note) in [
            ("FAKE0001", "dpapi:1234"),
            ("FAKE0002", "dpapi:00ff"),
            ("FAKE0003", "\u{1}odd"),
            ("FAKE0004", "0000"),
        ] {
            cfg.device_notes.insert(serial.into(), note.into());
        }
        save_config_to(&path, &cfg).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for (serial, note) in &cfg.device_notes {
            let stored = saved["device_notes"][serial].as_str().unwrap();
            assert_ne!(stored, note, "{serial} not stored as typed");
            if cfg!(windows) {
                assert!(stored.starts_with("dpapi:"), "{serial} encrypted");
            }
        }
        let back = load_config_from(&path);
        assert_eq!(back.device_notes, cfg.device_notes);
        assert!(back.locked_notes.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_dpapi_did_not_encrypt_is_not_saved() {
        if cfg!(windows) {
            let err = check_note_encrypted("1234".to_string()).unwrap_err();
            assert_eq!(err, "Couldn't encrypt the PIN/note with Windows DPAPI, so it wasn't saved.");
        }
        assert_eq!(check_note_encrypted("dpapi:00ff".to_string()).unwrap(), "dpapi:00ff");
        // An escaped note never reaches `encrypt_note_dpapi` looking encrypted already.
        assert!(!escape_note("dpapi:00ff").starts_with("dpapi:"));
        assert_eq!(unescape_note(escape_note("dpapi:00ff")), "dpapi:00ff");
        assert_eq!(unescape_note(escape_note("\u{1}x")), "\u{1}x");
        assert_eq!(escape_note("0000"), "0000");
    }

    #[test]
    fn each_ui_dump_uses_its_own_file_and_removes_it() {
        let a = ui_dump_shell_command();
        let b = ui_dump_shell_command();
        assert_ne!(a, b);
        for cmd in [&a, &b] {
            let file = cmd
                .strip_prefix("uiautomator dump ")
                .and_then(|r| r.split_once(' '))
                .map(|(f, _)| f)
                .unwrap();
            assert!(file.starts_with(&format!("/data/local/tmp/adb_mirror_ui_{}_", std::process::id())));
            assert!(file.ends_with(".xml"));
            assert_eq!(
                *cmd,
                format!("uiautomator dump {file} >/dev/null 2>&1 && cat {file}; rm -f {file}")
            );
        }
    }

    #[test]
    fn path_search_skips_empty_and_relative_entries() {
        let abs = env::temp_dir().join("tools");
        let joined = env::join_paths([
            PathBuf::from(""),
            PathBuf::from("."),
            abs.clone(),
            PathBuf::from("relative"),
        ])
        .unwrap();
        let mut value = joined.into_string().unwrap();
        value.push(if cfg!(windows) { ';' } else { ':' }); // trailing separator
        assert_eq!(path_search_dirs(std::ffi::OsStr::new(&value)), vec![abs]);
        assert!(path_search_dirs(std::ffi::OsStr::new("")).is_empty());
    }

    #[test]
    fn wifi_ip_must_be_a_real_ipv4_address() {
        let ok = "192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.23 \n";
        assert_eq!(wifi_ip_from_route(ok), Some(std::net::Ipv4Addr::new(192, 168, 1, 23)));
        // A bad first line is skipped, not trusted.
        let mixed = "x dev a src evil.example.com:5555\ny dev wlan0 src 10.0.0.7\n";
        assert_eq!(wifi_ip_from_route(mixed), Some(std::net::Ipv4Addr::new(10, 0, 0, 7)));
        for bad in [
            "x src 192.168.1.300",
            "x src 192.168.1.2:5555",
            "x src fe80::1",
            "x src 127.0.0.1",
            "x src 0.0.0.0",
            "x src 255.255.255.255",
            "x src 224.0.0.1",
            "x src -s",
            "x src",
            "",
        ] {
            assert_eq!(wifi_ip_from_route(bad), None, "{bad}");
        }
    }

    #[test]
    fn input_hardening() {
        // Package and component names can't start with `-`.
        assert!(validate_package_name("com.app/.MainActivity").is_ok());
        assert!(validate_package_name("com.my-app/com.my-app.Main").is_ok());
        for bad in ["-n", "--user", "com.app/-x", "-com.app/.Main"] {
            assert!(validate_package_name(bad).is_err(), "{bad}");
        }
        // Tab becomes a space; other control characters are dropped.
        assert_eq!(escape_adb_input_text("a\tb"), "a%sb");
        assert_eq!(escape_adb_input_text("a\u{0}b\u{1b}c\u{7f}d\u{8}"), "abcd");
        assert_eq!(escape_adb_input_text("pin\r\n"), "pin");
        // Centres can't overflow, even on hostile bounds.
        assert_eq!(midpoint(100, 300), 200);
        assert_eq!(midpoint(u32::MAX - 1, u32::MAX), u32::MAX - 1);
        assert_eq!(midpoint(0, u32::MAX), u32::MAX / 2);
        assert_eq!(midpoint(300, 100), 300);
        let xml = r#"<node text="Big" clickable="true" bounds="[4294967000,4294967000][4294967294,4294967294]" />"#;
        assert_eq!(parse_ui_tree(xml)[0].center, [4294967147, 4294967147]);
        assert_eq!(find_ui_node_center(xml, "Big", true).map(|c| (c.0, c.1)), Some((4294967147, 4294967147)));
    }

    #[test]
    fn scrcpy_version_line_is_parsed() {
        assert_eq!(parse_scrcpy_version("scrcpy 4.1 <https://github.com/Genymobile/scrcpy>"), Some((4, 1)));
        assert_eq!(parse_scrcpy_version("scrcpy 5.0.1 <https://x>"), Some((5, 0)));
        assert_eq!(parse_scrcpy_version("scrcpy 3.3-rc1"), Some((3, 3)));
        assert_eq!(parse_scrcpy_version("scrcpy 2 <x>"), Some((2, 0)));
        assert_eq!(parse_scrcpy_version("garbage"), None);
    }

    #[test]
    fn a_device_on_the_normal_typing_list_gets_no_virtual_keyboard() {
        let mut o = MirrorOptions::default();
        assert!(!uhid_keyboard_for(&o, "127.0.0.1:5555"), "off by default");
        o.keyboard_uhid = true;
        assert!(uhid_keyboard_for(&o, "127.0.0.1:5555"));
        o.plain_keyboard_phones.push("127.0.0.1:5555".to_string());
        assert!(!uhid_keyboard_for(&o, "127.0.0.1:5555"));
        assert!(uhid_keyboard_for(&o, "R58M123ABC"), "other phones keep it");
    }

    #[test]
    fn a_keyboard_failure_is_tried_again_only_once_and_only_with_the_fix() {
        let failed = |fix| StartResult {
            serial: "127.0.0.1:5555".to_string(),
            error_code: Some(mirrorlog::FailureCode::KeyboardUnsupported),
            fix,
            ..Default::default()
        };
        let mut o = MirrorOptions {
            keyboard_uhid: true,
            ..Default::default()
        };
        // No fix (the error came from --mouse=uhid or similar): typing normally won't help.
        assert!(second_try(&failed(None), &o).is_none());
        // Already typing normally and still failing: don't loop.
        o.plain_keyboard_phones.push("127.0.0.1:5555".to_string());
        assert!(second_try(&failed(Some(mirrorlog::FailureFix::PlainKeyboard)), &o).is_none());
    }

    #[test]
    fn optional_switches_map_to_scrcpy_flags() {
        let mut o = MirrorOptions::default();
        assert!(optional_feature_args(&o, Some((5, 0))).is_empty(), "all off by default");
        o.video_source = VideoSource::NewDisplay;
        o.h265 = true;
        o.lock_on_close = true;
        assert_eq!(
            optional_feature_args(&o, Some((5, 0))),
            ["--new-display", "--video-codec=h265", "--power-off-on-close"]
        );
        // Too old for a second screen: left out so the mirror still opens.
        assert_eq!(
            optional_feature_args(&o, Some((2, 4))),
            ["--video-codec=h265", "--power-off-on-close"]
        );
        // Unknown version: trust the setting.
        assert_eq!(optional_feature_args(&o, None).len(), 3);
        o.video_source = VideoSource::Camera;
        assert_eq!(
            optional_feature_args(&o, Some((4, 1))),
            ["--video-source=camera", "--video-codec=h265"],
            "locking the phone makes no sense for a camera view"
        );
        assert!(shows_camera(&o, Some((4, 1))));
        assert!(!shows_camera(&o, Some((1, 25))));
    }

    #[test]
    fn features_are_left_out_on_phones_too_old_for_them() {
        assert_eq!(parse_android_major("13"), Some(13));
        assert_eq!(parse_android_major("8.1.0"), Some(8));
        assert_eq!(parse_android_major("Baklava"), None);

        let mut o = MirrorOptions {
            video_source: VideoSource::Camera,
            ..Default::default()
        };
        // Huawei on Android 10: no camera, no sound.
        let (adj, notes) = options_for_android(&o, Some(10), true);
        assert_eq!(adj.video_source, VideoSource::Screen);
        assert!(adj.no_audio);
        assert_eq!(notes.len(), 2);
        // Android 12+: unchanged.
        let (adj, notes) = options_for_android(&o, Some(12), true);
        assert_eq!(adj.video_source, VideoSource::Camera);
        assert!(!adj.no_audio && notes.is_empty());
        // Unknown version: unchanged.
        let (adj, notes) = options_for_android(&o, None, true);
        assert_eq!(adj.video_source, VideoSource::Camera);
        assert!(notes.is_empty());

        o.video_source = VideoSource::NewDisplay;
        assert_eq!(options_for_android(&o, Some(9), false).0.video_source, VideoSource::Screen);
        assert_eq!(options_for_android(&o, Some(10), false).0.video_source, VideoSource::NewDisplay);
        // Sound already off: no note about it.
        o.video_source = VideoSource::Screen;
        assert!(options_for_android(&o, Some(9), false).1.is_empty());
    }

    #[test]
    fn camera_facing_and_second_screen_size_map_to_scrcpy_flags() {
        let mut o = MirrorOptions {
            camera_facing: Some(CameraFacing::Back),
            display_size: Some(DisplaySize { width: 1920, height: 1080 }),
            ..MirrorOptions::default()
        };
        // Neither applies to the phone screen.
        assert!(optional_feature_args(&o, Some((5, 0))).is_empty());
        o.video_source = VideoSource::Camera;
        assert_eq!(
            optional_feature_args(&o, Some((5, 0))),
            ["--video-source=camera", "--camera-facing=back"]
        );
        // scrcpy 2.1 has no camera at all, so neither flag is passed.
        assert!(optional_feature_args(&o, Some((2, 1))).is_empty());
        o.video_source = VideoSource::NewDisplay;
        assert_eq!(optional_feature_args(&o, Some((3, 0))), ["--new-display=1920x1080"]);
        assert!(optional_feature_args(&o, Some((2, 7))).is_empty());
        o.display_size = None;
        assert_eq!(optional_feature_args(&o, None), ["--new-display"]);
    }

    #[test]
    fn show_facing_and_size_values_are_checked() {
        assert_eq!(VideoSource::parse("screen"), Ok(VideoSource::Screen));
        assert_eq!(VideoSource::parse("second-screen"), Ok(VideoSource::NewDisplay));
        assert_eq!(VideoSource::parse("Second_Screen"), Ok(VideoSource::NewDisplay));
        assert_eq!(VideoSource::parse("camera"), Ok(VideoSource::Camera));
        assert!(VideoSource::parse("webcam").unwrap_err().contains("webcam"));
        assert_eq!(CameraFacing::parse("FRONT"), Ok(CameraFacing::Front));
        assert!(CameraFacing::parse("side").is_err());
        assert_eq!(
            DisplaySize::parse("1080X2400"),
            Ok(DisplaySize { width: 1080, height: 2400 })
        );
        assert_eq!(DisplaySize::parse("1920x1080").unwrap().to_string(), "1920x1080");
        for bad in ["1920", "1920x", "x1080", "1920*1080", "-5x100", "100x100", "9000x1080", ""] {
            assert!(DisplaySize::parse(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn mcp_start_args_default_to_the_phone_screen() {
        let none = MirrorOverrides::from_mcp_args(&serde_json::json!({})).unwrap();
        assert_eq!(none.video_source, Some(VideoSource::Screen));
        assert_eq!((none.h265, none.lock_on_close), (None, None), "follow Settings");
        let mut o = MirrorOptions {
            video_source: VideoSource::Camera,
            h265: true,
            ..MirrorOptions::default()
        };
        none.apply(&mut o);
        assert_eq!(o.video_source, VideoSource::Screen);
        assert!(o.h265, "saved H.265 kept");

        let cam = MirrorOverrides::from_mcp_args(
            &serde_json::json!({ "show": "camera", "camera_facing": "front", "h265": false }),
        )
        .unwrap();
        cam.apply(&mut o);
        assert_eq!(o.video_source, VideoSource::Camera);
        assert_eq!(o.camera_facing, Some(CameraFacing::Front));
        assert!(!o.h265);

        let second = MirrorOverrides::from_mcp_args(
            &serde_json::json!({ "show": "second_screen", "display_size": "1280x720" }),
        )
        .unwrap();
        assert_eq!(second.display_size, Some(DisplaySize { width: 1280, height: 720 }));

        for bad in [
            serde_json::json!({ "show": "tv" }),
            serde_json::json!({ "show": 3 }),
            serde_json::json!({ "h265": "yes" }),
            serde_json::json!({ "camera_facing": "back" }),
            serde_json::json!({ "show": "camera", "camera_facing": "up" }),
            serde_json::json!({ "display_size": "1280x720" }),
            serde_json::json!({ "show": "second_screen", "display_size": "big" }),
        ] {
            assert!(MirrorOverrides::from_mcp_args(&bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn old_configs_load_with_switches_off() {
        let o: MirrorOptions = serde_json::from_str(
            r#"{"always_on_top":false,"stay_awake":true,"turn_screen_off":false,"no_audio":false,
                "borderless":false,"max_size":null,"max_fps":60,"bit_rate":null}"#,
        )
        .unwrap();
        assert_eq!(o.video_source, VideoSource::Screen);
        assert!(!o.h265 && !o.lock_on_close);
        assert_eq!((o.camera_facing, o.display_size), (None, None));
        let json = serde_json::to_string(&MirrorOptions { video_source: VideoSource::NewDisplay, ..o }).unwrap();
        assert!(json.contains(r#""video_source":"new_display""#));
        assert!(!json.contains("camera_facing") && !json.contains("display_size"));
        let o: MirrorOptions = serde_json::from_str(
            r#"{"video_source":"camera","camera_facing":"back","display_size":{"width":1280,"height":720}}"#,
        )
        .unwrap();
        assert_eq!(o.camera_facing, Some(CameraFacing::Back));
        assert_eq!(o.display_size, Some(DisplaySize { width: 1280, height: 720 }));
    }

    #[test]
    fn camera_needs_scrcpy_2_2() {
        let o = MirrorOptions { video_source: VideoSource::Camera, ..MirrorOptions::default() };
        assert!(optional_feature_args(&o, Some((2, 1))).is_empty());
        assert!(!shows_camera(&o, Some((2, 0))));
        assert_eq!(optional_feature_args(&o, Some((2, 2))), ["--video-source=camera"]);
    }

    #[test]
    fn always_passed_flags_are_left_out_for_old_scrcpy() {
        for flag in ["--no-audio", "--video-bit-rate"] {
            assert!(!scrcpy_accepts(flag, Some((1, 25))), "{flag} on 1.25");
            assert!(scrcpy_accepts(flag, Some((2, 0))), "{flag} on 2.0");
        }
        assert!(!scrcpy_accepts("--keyboard=uhid", Some((2, 3))));
        assert!(scrcpy_accepts("--keyboard=uhid", Some((2, 4))));
        assert!(scrcpy_accepts("--keyboard=uhid", Some((3, 3))));
        // Unknown version: pass the flag. Flags without a gate always pass.
        assert!(scrcpy_accepts("--no-audio", None));
        assert!(scrcpy_accepts("--keyboard=uhid", None));
        assert!(scrcpy_accepts("--max-fps", Some((1, 0))));
    }

    #[test]
    fn winget_lookup_prefers_the_newest_scrcpy_folder() {
        assert_eq!(folder_version("scrcpy-win64-v3.3.1"), Some(vec![3, 3, 1]));
        assert_eq!(folder_version("scrcpy-win64-v2.4"), Some(vec![2, 4]));
        assert_eq!(folder_version("platform-tools"), None);
        let pkg = PathBuf::from(r"C:\WinGet\Packages\Genymobile.scrcpy_x");
        let at = |dir: &str| pkg.join(dir).join("scrcpy.exe");
        let found = vec![at("scrcpy-win64-v2.4"), at("scrcpy-win64-v3.3.1"), at("scrcpy-win64-v3.10")];
        assert_eq!(newest_versioned_folder(found), Some(at("scrcpy-win64-v3.10")));
        // No versions in the names: the first one, as before.
        let plain = vec![at("platform-tools"), at("other")];
        assert_eq!(newest_versioned_folder(plain), Some(at("platform-tools")));
        assert_eq!(newest_versioned_folder(Vec::new()), None);
    }

    #[test]
    fn adb_version_output_is_parsed() {
        let out = "Android Debug Bridge version 1.0.41\r\nVersion 35.0.2-12147458\r\nInstalled as C:\\x\\adb.exe\r\n";
        assert_eq!(parse_adb_version(out).as_deref(), Some("35.0.2"));
        assert_eq!(parse_adb_version("Android Debug Bridge version 1.0.39\n").as_deref(), Some("1.0.39"));
        assert_eq!(parse_adb_version(""), None);
    }

    #[test]
    fn data_folder_write_check() {
        let dir = std::env::temp_dir().join(format!("mp-write-check-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(folder_is_writable(&dir));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "the probe file is removed");
        assert!(!folder_is_writable(&dir.join("missing")));
        let _ = fs::remove_dir_all(&dir);
    }
}

use adb_mirror::automation::{detect_foreground_app, load_automations, run_automation};
use adb_mirror::history;
use adb_mirror::mcp::run_stdio_server;
use adb_mirror::{
    adb_connect, adb_disconnect, adb_pair, broadcast_clear_app, broadcast_click_text,
    broadcast_install_apk, broadcast_keyevent, broadcast_launch_app, broadcast_open_url,
    broadcast_push_file, broadcast_scroll, broadcast_stop_app, broadcast_swipe_normalized,
    broadcast_tap_normalized, broadcast_text, broadcast_unlock, broadcast_wait_text,
    capture_screenshot, enable_wireless_adb, get_device_note, get_status, inspect_ui_tree,
    is_agent_paused, launch_gui_detached, list_devices, load_config, open_screenshots_folder,
    read_logcat, run_doctor, set_agent_paused, set_device_alias, set_device_note, start_all,
    stop_all, stop_mirror, tile_mirror_windows, MirrorOptions,
};
use adb_mirror::{CameraFacing, DisplaySize, MirrorOverrides, VideoSource};
use adb_mirror::brand;
use adb_mirror::display::DisplayTarget;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "adb-mirror",
    version,
    about = "Lightweight multi-device ADB screen mirroring GUI, Sync Control & agent-friendly CLI (powered by scrcpy)"
)]
struct Cli {
    /// Output machine-readable JSON (ideal for AI agents and scripts)
    #[arg(long, global = true)]
    json: bool,

    /// Which screen to act on when a phone's mirror shows a second screen: auto (default,
    /// whatever the mirror shows), main (the phone's own screen) or second
    #[arg(long, global = true, value_name = "auto|main|second", value_parser = DisplayTarget::parse, default_value = "auto", hide_default_value = true)]
    display: DisplayTarget,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Launch the lightweight native GUI window (default when no subcommand is given)
    Gui,

    /// List connected ADB devices and their mirroring status
    List,

    /// Show full status: tool paths, connected devices, and active mirror sessions
    Status,

    /// Start mirroring one or more devices concurrently (defaults to all online devices)
    Start(StartArgs),

    /// Stop active mirroring session(s) (defaults to all active sessions)
    Stop {
        /// Specific device serial(s) to stop
        serials: Vec<String>,
        /// Stop all active mirror sessions
        #[arg(long)]
        all: bool,
    },

    /// Set or clear a custom nickname/alias for a device serial
    Rename {
        /// Device serial
        serial: String,
        /// New custom name (omit or pass --clear to reset to model name)
        name: Option<String>,
        /// Clear the custom alias
        #[arg(long)]
        clear: bool,
    },

    /// Read, set, or clear a local private note (e.g. PIN/label) for a device
    Note {
        /// Device serial
        serial: String,
        /// New note text (omit to print the current note). Typed here, it's saved in your
        /// shell history (PowerShell keeps a plain-text file of it); use --stdin for a PIN
        #[arg(conflicts_with = "stdin")]
        text: Option<String>,
        /// Clear the saved note
        #[arg(long)]
        clear: bool,
        /// Read the new note from the first line of standard input, which keeps it out of
        /// shell history (type it when asked, or pipe it in)
        #[arg(long, conflicts_with = "clear")]
        stdin: bool,
    },

    /// Neatly tile all active mirrored scrcpy windows side-by-side
    Tile,

    /// Connect to a device over Wi-Fi ADB (e.g. 192.168.1.50:5555)
    Connect {
        /// IP or host:port (defaults to port 5555 if omitted)
        address: String,
    },

    /// Pair with an Android 11+ device via Wireless Debugging (ip:port + 6-digit code)
    Pair {
        /// Pairing IP:port shown on the Android device
        address: String,
        /// 6-digit Wi-Fi pairing code
        code: String,
    },

    /// Disconnect Wi-Fi ADB device(s)
    Disconnect {
        /// Optional host:port (disconnects all TCP devices if omitted)
        address: Option<String>,
    },

    /// Switch a USB-connected device to wireless ADB (tcpip) and connect automatically
    Wireless {
        /// USB device serial
        serial: String,
        /// TCP port (default: 5555)
        #[arg(long, default_value_t = 5555)]
        port: u16,
    },

    /// Capture a PNG screenshot from a device via ADB
    Screenshot {
        /// Device serial (optional if only one online device is connected)
        serial: Option<String>,
        /// Output PNG file path (defaults to Pictures\ADB Mirror\...)
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Open the default screenshots folder in File Explorer
    OpenShots,

    /// Broadcast an input action concurrently to multiple devices
    Broadcast {
        #[command(subcommand)]
        action: BroadcastAction,
    },

    /// Show the currently open foreground app/game package name on connected device(s)
    CurrentApp {
        /// Optional specific device serial (checks all online devices if omitted)
        serial: Option<String>,
    },

    /// List all saved no-code automations
    Automations,

    /// List the saved pictures for picture steps and which automations use each; rename or
    /// delete one
    Pictures {
        #[command(subcommand)]
        action: Option<PicturesAction>,
    },

    /// Run a saved no-code automation by name or ID across online/selected devices
    Run {
        /// Automation ID or name (any case); part of a name works when only one automation fits
        name: String,
        /// Override how many times to repeat the automation
        #[arg(long)]
        repeat: Option<u32>,
        /// Specific device serial(s) (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },

    /// Show past automation runs, newest first (from the app, its schedule, the CLI or AI agents)
    History {
        /// Only runs of this automation (its ID, or a name or part of one, any case)
        #[arg(long)]
        automation: Option<String>,
        /// Only runs on this phone
        #[arg(long = "serial")]
        serial: Option<String>,
        /// Only runs that failed or were stopped
        #[arg(long)]
        failed: bool,
        /// How many runs to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Print one run (its ID, or "latest") as a Markdown report
        #[arg(long, value_name = "RUN_ID")]
        report: Option<String>,
        /// Forget every recorded run (screenshots stay)
        #[arg(long, conflicts_with_all = ["automation", "serial", "failed", "report"])]
        clear: bool,
    },

    /// Start the built-in Model Context Protocol (MCP) stdio server for AI clients
    Mcp,

    /// Run environment and device diagnostics (adb, scrcpy, unauthorized devices, agent lock)
    Doctor {
        /// Print the shareable diagnostics report instead (versions, Windows, phone counts,
        /// recent app-log lines; serials, names and user folders replaced)
        #[arg(long)]
        report: bool,
    },

    /// Ask GitHub whether a newer MirrorPilot or scrcpy is out (sends only a version request;
    /// never downloads anything)
    UpdateCheck,

    /// Download and install the latest MirrorPilot over this install (checked against its
    /// published SHA-256). MirrorPilot and its mirrors can stay open; restart it, and any AI
    /// app using `mirrorpilot mcp`, to use the new version
    Update,

    /// Dump clickable/labeled Android UI elements with bounds & center coordinates
    UiTree {
        /// Device serial (optional if only 1 online device)
        serial: Option<String>,
    },

    /// Batch-install a local .apk file onto one or all online devices concurrently
    InstallApk {
        /// Path to the local .apk file
        apk: PathBuf,
        /// Specific device serial(s) (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },

    /// Force-stop an Android app package on one or all online devices
    StopApp {
        /// Android package name
        package: String,
        #[arg(long = "serial")]
        serials: Vec<String>,
    },

    /// Clear app data for a package on one or all online devices
    ClearApp {
        /// Android package name
        package: String,
        #[arg(long = "serial")]
        serials: Vec<String>,
    },

    /// Push a local file to /sdcard/Download/ (or custom remote dir) on all target devices
    PushFile {
        /// Local file path
        file: PathBuf,
        /// Remote destination directory on device
        #[arg(long, default_value = "/sdcard/Download/")]
        remote: String,
        #[arg(long = "serial")]
        serials: Vec<String>,
    },

    /// Read recent Android logcat lines from a device
    Logcat {
        /// Device serial (optional if only 1 online device)
        serial: Option<String>,
        /// Number of recent lines
        #[arg(short = 'n', long, default_value_t = 80)]
        lines: usize,
    },

    /// Get or set Human Takeover (pause/resume AI agent mutating actions)
    AgentPause {
        /// Pass 'on' to pause agents, 'off' to resume, or omit to query state
        state: Option<String>,
    },

    /// Save settings, automations, pictures, game keys and agent permissions to one file
    Backup {
        /// Where to save it (default: MirrorPilot-backup-<date>.mpbackup in this folder)
        file: Option<PathBuf>,
    },

    /// Restore a backup made with 'backup' (files it replaces are copied aside first)
    Restore {
        /// The .mpbackup file
        file: PathBuf,
        /// Parts to restore, comma-separated: settings, automations, pictures, keys, agents
        /// (default: everything except agents)
        #[arg(long, value_name = "PARTS")]
        only: Option<String>,
        /// Add the backup's automations to yours instead of replacing them
        #[arg(long)]
        add: bool,
    },
}

#[derive(Subcommand)]
enum PicturesAction {
    /// List saved pictures with their size and the automations that use them (the default)
    List,
    /// Rename a picture; every automation step that uses it follows the new name
    Rename {
        /// Picture name (any case)
        name: String,
        /// New name
        new_name: String,
    },
    /// Delete a picture (it goes to the Recycle Bin)
    Delete {
        /// Picture name (any case)
        name: String,
        /// Delete it even when automations use it (their steps then fail until you cut it out again)
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum BroadcastAction {
    /// Tap at normalized coordinates (0.0..1.0, 0.0..1.0) on all target devices
    Tap {
        /// Normalized X coordinate (0.0 = left, 1.0 = right)
        nx: f32,
        /// Normalized Y coordinate (0.0 = top, 1.0 = bottom)
        ny: f32,
        /// Target landscape orientation
        #[arg(long)]
        landscape: bool,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Swipe from (nx1, ny1) to (nx2, ny2) in normalized coordinates (0.0..1.0)
    Swipe {
        nx1: f32,
        ny1: f32,
        nx2: f32,
        ny2: f32,
        /// Swipe duration in milliseconds
        #[arg(long, default_value_t = 220)]
        ms: u32,
        /// Target landscape orientation
        #[arg(long)]
        landscape: bool,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Send a key event (e.g. HOME, BACK, ENTER, WAKEUP, APP_SWITCH) to all target devices
    Key {
        keycode: String,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Type text concurrently on all target devices
    Text {
        text: String,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Size-independent tap: locate a button/app by visible text on each device and tap its center
    ClickText {
        /// Visible label or content-description to tap (e.g. "Settings", "Confirm")
        query: String,
        /// Require an exact case-insensitive match instead of substring match
        #[arg(long)]
        exact: bool,
        /// Also read the text from a screenshot when the UI tree doesn't have it: auto (only
        /// when the tree has almost no text, e.g. games), always or never
        #[arg(long = "read-screenshot", default_value = "auto", value_parser = parse_ocr_mode)]
        ocr: adb_mirror::ocr::OcrMode,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Clean, safe-zone directional scroll or page-flip across all target devices (up|down|left|right)
    Scroll {
        /// Direction: up, down, left (next page), or right (prev page)
        direction: String,
        /// Target landscape orientation
        #[arg(long)]
        landscape: bool,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Open a website URL in Chrome/default browser on all target devices concurrently
    OpenUrl {
        /// URL to open (e.g. https://en.m.wikipedia.org/wiki/Rust_(programming_language))
        url: String,
        /// Optional browser package (e.g. com.android.chrome) to ensure consistent browser & skip chooser
        #[arg(short, long)]
        package: Option<String>,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Launch an installed app or game by package name on all target devices concurrently
    Launch {
        /// Android package name (e.g. com.android.chrome)
        package: String,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Wait until a visible UI label appears on all target devices (for reliable automation scripts)
    WaitText {
        /// Visible text or content-desc to wait for
        query: String,
        /// Require exact case-insensitive match
        #[arg(long)]
        exact: bool,
        /// Max wait timeout in seconds
        #[arg(long, default_value_t = 10)]
        timeout: u64,
        /// Also read the text from a screenshot when the UI tree doesn't have it: auto (only
        /// when the tree has almost no text, e.g. games), always or never
        #[arg(long = "read-screenshot", default_value = "auto", value_parser = parse_ocr_mode)]
        ocr: adb_mirror::ocr::OcrMode,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
    /// Wake & unlock locked phones (swipe + each phone's saved Note/PIN or optional --pin)
    Unlock {
        /// Optional override PIN/password (if omitted, uses each phone's own saved Note).
        /// Typed here, it's saved in your shell history (PowerShell keeps a plain-text file
        /// of it); use --pin-stdin instead
        #[arg(long, conflicts_with = "pin_stdin")]
        pin: Option<String>,
        /// Read the override PIN/password from the first line of standard input, which keeps
        /// it out of shell history (type it when asked, or pipe it in)
        #[arg(long)]
        pin_stdin: bool,
        /// Specific serials (defaults to all online devices)
        #[arg(long = "serial")]
        serials: Vec<String>,
    },
}

#[derive(Args)]
struct StartArgs {
    /// Device serial(s) to mirror (if empty, mirrors all online devices)
    serials: Vec<String>,

    /// Mirror all connected online devices concurrently
    #[arg(long)]
    all: bool,

    /// Restart mirroring if already running for the device
    #[arg(long)]
    force: bool,

    /// Keep scrcpy window(s) always on top
    #[arg(long)]
    always_on_top: bool,

    /// Keep device awake while mirroring over USB
    #[arg(long)]
    stay_awake: bool,

    /// Do not pass --stay-awake (overrides saved config)
    #[arg(long)]
    no_stay_awake: bool,

    /// Turn device physical screen off while mirroring
    #[arg(long)]
    turn_screen_off: bool,

    /// Disable audio forwarding
    #[arg(long)]
    no_audio: bool,

    /// Use borderless scrcpy window
    #[arg(long)]
    borderless: bool,

    /// Use physical HID keyboard mode (--keyboard=uhid) for lockscreens & secure fields
    #[arg(long)]
    keyboard_uhid: bool,

    /// Disable automatic Wi-Fi bandwidth optimization
    #[arg(long)]
    no_wifi_optimize: bool,

    /// Limit video max dimension (e.g. 1280, 1024; 0 = native)
    #[arg(long)]
    max_size: Option<u32>,

    /// Limit video FPS (e.g. 60, 30; 0 = default)
    #[arg(long)]
    max_fps: Option<u32>,

    /// Video bit rate (e.g. 8M, 4M)
    #[arg(long)]
    bit_rate: Option<String>,

    /// Record screen to MP4/MKV via scrcpy (auto-suffixes serial when mirroring multiple devices)
    #[arg(long)]
    record: Option<PathBuf>,

    /// Extra raw arguments passed straight through to scrcpy
    #[arg(long = "extra")]
    extra_args: Vec<String>,

    /// What the window shows, for this start only (default: what Settings says)
    #[arg(long, value_enum)]
    show: Option<ShowArg>,

    /// Ask for H.265 video for this start (sharper; not every phone encodes it)
    #[arg(long, conflicts_with = "no_h265")]
    h265: bool,

    /// Don't ask for H.265 video for this start (overrides Settings)
    #[arg(long)]
    no_h265: bool,

    /// Lock the phone when its mirror window closes (this start only)
    #[arg(long, conflicts_with = "no_lock_on_close")]
    lock_on_close: bool,

    /// Don't lock the phone when its mirror window closes (overrides Settings)
    #[arg(long)]
    no_lock_on_close: bool,

    /// Which camera a camera view uses (with --show camera; scrcpy 2.2+)
    #[arg(long, value_enum)]
    camera_facing: Option<FacingArg>,

    /// Second-screen size, WIDTHxHEIGHT like 1920x1080 (with --show second-screen; scrcpy 3.0+)
    #[arg(long, value_name = "WxH", value_parser = DisplaySize::parse)]
    display_size: Option<DisplaySize>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ShowArg {
    /// The phone's own screen
    Screen,
    /// A second, empty phone screen just for the PC
    SecondScreen,
    /// A phone camera (Android 12+)
    Camera,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum FacingArg {
    Front,
    Back,
}

/// The --show / --h265 / --lock-on-close / camera / second-screen flags, as one-off overrides.
fn start_overrides(args: &StartArgs) -> MirrorOverrides {
    let pick = |on: bool, off: bool| if on { Some(true) } else if off { Some(false) } else { None };
    MirrorOverrides {
        video_source: args.show.map(|s| match s {
            ShowArg::Screen => VideoSource::Screen,
            ShowArg::SecondScreen => VideoSource::NewDisplay,
            ShowArg::Camera => VideoSource::Camera,
        }),
        h265: pick(args.h265, args.no_h265),
        lock_on_close: pick(args.lock_on_close, args.no_lock_on_close),
        camera_facing: args.camera_facing.map(|f| match f {
            FacingArg::Front => CameraFacing::Front,
            FacingArg::Back => CameraFacing::Back,
        }),
        display_size: args.display_size,
    }
}

fn build_options(args: &StartArgs) -> MirrorOptions {
    let mut opts = load_config();
    if args.always_on_top {
        opts.always_on_top = true;
    }
    if args.stay_awake {
        opts.stay_awake = true;
    }
    if args.no_stay_awake {
        opts.stay_awake = false;
    }
    if args.turn_screen_off {
        opts.turn_screen_off = true;
    }
    if args.no_audio {
        opts.no_audio = true;
    }
    if args.borderless {
        opts.borderless = true;
    }
    if args.keyboard_uhid {
        opts.keyboard_uhid = true;
    }
    if args.no_wifi_optimize {
        opts.wifi_optimize = false;
    }
    if let Some(sz) = args.max_size {
        opts.max_size = if sz == 0 { None } else { Some(sz) };
    }
    if let Some(fps) = args.max_fps {
        opts.max_fps = if fps == 0 { None } else { Some(fps) };
    }
    if let Some(ref br) = args.bit_rate {
        opts.bit_rate = Some(br.clone());
    }
    if !args.extra_args.is_empty() {
        opts.extra_args.extend(args.extra_args.iter().cloned());
    }
    start_overrides(args).apply(&mut opts);
    opts
}

fn resolve_target_serials(explicit: &[String]) -> Result<Vec<String>, String> {
    if !explicit.is_empty() {
        return Ok(explicit.to_vec());
    }
    let online = adb_mirror::online_serials()?;
    if online.is_empty() {
        return Err("No online ADB devices found.".to_string());
    }
    Ok(online)
}

/// Adds `"warnings"` (data files that couldn't be read this run) to a JSON reply. Replies
/// without warnings are unchanged.
fn reply(mut v: serde_json::Value) -> serde_json::Value {
    let warnings = adb_mirror::take_data_warnings();
    if !warnings.is_empty() {
        if let Some(obj) = v.as_object_mut() {
            obj.insert(
                "warnings".into(),
                warnings.into_iter().map(|w| w.message).collect(),
            );
        }
    }
    v
}

fn pretty(v: serde_json::Value) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&reply(v))
}

/// `mirrorpilot history`.
fn run_history(
    json_mode: bool,
    automation: Option<String>,
    phone: Option<String>,
    failed_only: bool,
    limit: usize,
    report: Option<&str>,
    clear: bool,
) -> ExitCode {
    if clear {
        return match history::clear() {
            Ok(()) => {
                if json_mode {
                    println!("{}", reply(json!({ "ok": true })));
                } else {
                    println!("Run history cleared.");
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(json_mode, &format!("Couldn't clear the run history: {e}")),
        };
    }
    let (runs, skipped) = history::load();
    if let Some(id) = report {
        let found = if id.eq_ignore_ascii_case("latest") {
            runs.first()
        } else {
            runs.iter().find(|r| r.id == id)
        };
        let Some(run) = found else {
            return print_err(
                json_mode,
                &format!(
                    "No recorded run '{id}'. Run '{} history' to list them.",
                    brand::cli_name()
                ),
            );
        };
        let text = history::markdown_report(run, str::to_string);
        if json_mode {
            println!(
                "{}",
                pretty(json!({ "ok": true, "run": run, "markdown": text })).unwrap()
            );
        } else {
            print!("{text}");
        }
        return ExitCode::SUCCESS;
    }
    let filter = history::Filter {
        automation,
        phone,
        failed_only,
    };
    let shown: Vec<&history::RunRecord> = runs
        .iter()
        .filter(|r| filter.matches(r))
        .take(limit.max(1))
        .collect();
    if json_mode {
        let mut body = json!({ "ok": true, "runs": shown, "recorded_runs": runs.len() });
        if skipped > 0 {
            body["damaged_lines_skipped"] = json!(skipped);
        }
        println!("{}", pretty(body).unwrap());
        return ExitCode::SUCCESS;
    }
    if skipped > 0 {
        eprintln!("Note: {skipped} damaged line(s) in the history file were skipped.");
    }
    if shown.is_empty() {
        println!(
            "{}",
            if runs.is_empty() {
                "No runs recorded yet."
            } else {
                "No runs match."
            }
        );
        return ExitCode::SUCCESS;
    }
    for r in shown {
        let failed_phones = r
            .phones
            .iter()
            .filter(|p| p.outcome == history::Outcome::Failed)
            .count();
        println!(
            "{}  {:<7}  {}  ({} by {}, {} step(s), {} phone(s){})  [{}]",
            history::time_label(r.started_ms),
            r.outcome.label(),
            r.automation_name,
            history::duration_label(r.duration_ms()),
            r.started_by_label(),
            r.steps_run,
            r.phones.len(),
            if failed_phones > 0 {
                format!(", {failed_phones} failed")
            } else {
                String::new()
            },
            r.id
        );
        for p in &r.phones {
            if let Some(f) = &p.failed {
                println!(
                    "    {}: step {} ({}): {}",
                    p.serial, f.step, f.summary, f.message
                );
            }
        }
        if !r.stopped_reason.is_empty() {
            println!("    stopped: {}", r.stopped_reason);
        }
    }
    ExitCode::SUCCESS
}

fn print_err(json_mode: bool, msg: &str) -> ExitCode {
    if json_mode {
        println!("{}", reply(json!({ "ok": false, "error": msg })));
    } else {
        eprintln!("Error: {msg}");
    }
    ExitCode::FAILURE
}

/// `--help` description under the MirrorPilot name; the `adb-mirror` alias keeps the old one.
const ABOUT: &str = "MirrorPilot: mirror, control and automate Android phones from Windows, with an agent-friendly CLI and MCP server (powered by scrcpy)";

/// Parses the command line. Started through the deprecated `adb-mirror` alias (which sets
/// `MIRRORPILOT_INVOKED_AS`), everything clap prints (name, usage, `--version`, errors) is
/// exactly what `adb-mirror` printed before the rename.
fn parse_cli() -> Cli {
    let legacy_as = std::env::var_os(brand::INVOKED_AS_VAR);
    // Not passed on to adb, scrcpy or the GUI.
    std::env::remove_var(brand::INVOKED_AS_VAR);
    let mut cmd = Cli::command();
    match legacy_as {
        Some(name) => {
            brand::set_legacy_invocation(true);
            cmd = cmd.bin_name(name.to_string_lossy().into_owned());
        }
        None => cmd = cmd.name(brand::CLI_NAME).about(ABOUT),
    }
    let matches = cmd.get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit())
}

fn parse_ocr_mode(s: &str) -> Result<adb_mirror::ocr::OcrMode, String> {
    adb_mirror::ocr::OcrMode::parse(s).ok_or_else(|| "use auto, always or never".to_string())
}

fn main() -> ExitCode {
    adb_mirror::applog::install_panic_hook(brand::CLI_NAME);
    let code = run();
    // Warnings not already put in a --json reply go to stderr, so stdout stays parseable.
    for w in adb_mirror::take_data_warnings() {
        eprintln!("Warning: {}", w.message);
    }
    code
}

fn run() -> ExitCode {
    let cli = parse_cli();
    // Settle the Human Takeover default before any command writes profile state, so a
    // brand-new profile is recorded as "agents paused" (see agent_pause_state).
    let _ = adb_mirror::agent_pause_state();

    // Actions on every phone go to the chosen screen while this command runs.
    let _display = adb_mirror::display::choose(None, cli.display);

    let Some(command) = cli.command else {
        return match launch_gui_detached() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => print_err(cli.json, &e),
        };
    };

    match command {
        Commands::Gui => match launch_gui_detached() {
            Ok(()) => {
                if cli.json {
                    println!("{}", reply(json!({ "ok": true, "message": "Launched GUI" })));
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::List => match list_devices() {
            Ok(devices) => {
                if cli.json {
                    println!(
                        "{}",
                        pretty(json!({ "ok": true, "devices": devices }))
                            .unwrap()
                    );
                } else if devices.is_empty() {
                    println!("No ADB devices connected.");
                } else {
                    println!(
                        "{:<24} {:<20} {:<10} {:<12} {:<10}",
                        "SERIAL", "NAME", "TRANSPORT", "STATE", "MIRROR"
                    );
                    for d in &devices {
                        let mirror_col = match d.mirror_pid {
                            Some(pid) => format!("PID {pid}"),
                            None => "-".to_string(),
                        };
                        println!(
                            "{:<24} {:<20} {:<10} {:<12} {:<10}",
                            d.serial,
                            d.display_name(),
                            d.transport.label(),
                            d.state,
                            mirror_col
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Status => match get_status() {
            Ok(report) => {
                if cli.json {
                    println!(
                        "{}",
                        pretty(json!({ "ok": true, "status": report }))
                            .unwrap()
                    );
                } else {
                    println!(
                        "ADB:         {}",
                        report.adb_path.as_deref().unwrap_or("NOT FOUND")
                    );
                    println!(
                        "scrcpy:      {}",
                        report.scrcpy_path.as_deref().unwrap_or("NOT FOUND")
                    );
                    println!("Screenshots: {}", report.screenshots_dir);
                    println!(
                        "Devices:     {} total, {} online | Active mirrors: {}",
                        report.devices.len(),
                        report.devices.iter().filter(|d| d.online).count(),
                        report.sessions.len()
                    );
                    for s in &report.sessions {
                        println!(
                            "  - {} [PID {}] ({})",
                            s.window_title, s.pid, s.log_path
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Start(args) => {
            let base_opts = build_options(&args);
            let run_all = args.all || args.serials.is_empty();
            let with_record = |mut o: MirrorOptions, serial: &str, multi: bool| -> MirrorOptions {
                if let Some(ref rec) = args.record {
                    let target = if multi {
                        let safe: String = serial
                            .chars()
                            .map(|c| {
                                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                                    c
                                } else {
                                    '_'
                                }
                            })
                            .collect();
                        let stem = rec
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("recording");
                        let ext = rec.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
                        let mut p = rec.clone();
                        p.set_file_name(format!("{stem}_{safe}.{ext}"));
                        p
                    } else {
                        rec.clone()
                    };
                    o.extra_args.push(format!("--record={}", target.display()));
                }
                o
            };
            let results = if run_all && args.record.is_none() {
                match start_all(&base_opts, args.force) {
                    Ok(r) => r,
                    Err(e) => return print_err(cli.json, &e),
                }
            } else {
                let devices = list_devices().unwrap_or_default();
                let target_serials: Vec<String> = if run_all {
                    devices
                        .iter()
                        .filter(|d| d.online)
                        .map(|d| d.serial.clone())
                        .collect()
                } else {
                    args.serials.clone()
                };
                let multi = target_serials.len() > 1;
                let mut res = Vec::new();
                for serial in &target_serials {
                    let label = devices
                        .iter()
                        .find(|d| &d.serial == serial)
                        .map(|d| d.display_name());
                    let opts = with_record(base_opts.clone(), serial, multi);
                    // Waits a moment to see the mirror running, so a failure has its reason.
                    res.push(adb_mirror::start_mirror_checked(
                        serial,
                        label.as_deref(),
                        &opts,
                        args.force,
                    ));
                }
                res
            };

            let any_failed = results.iter().any(|r| !r.started && !r.already_running);
            for r in results.iter().filter(|r| !r.started && !r.already_running) {
                adb_mirror::applog::error(&format!(
                    "Mirror start failed (command line) for {}: {}",
                    r.serial, r.message
                ));
            }
            if cli.json {
                let mut body = json!({
                    "ok": !any_failed,
                    "results": results
                });
                // The first failure's reason at the top, for scripts that start one phone.
                if let Some(code) = results.iter().find_map(|r| r.error_code) {
                    body["error_code"] = json!(code);
                }
                println!("{}", pretty(body).unwrap());
            } else if results.is_empty() {
                println!("No online ADB devices to mirror.");
            } else {
                for r in &results {
                    if !r.started && !r.already_running {
                        let code = r.error_code.map(|c| format!(" [{}]", c.as_str()));
                        eprintln!("{}: {}{}", r.serial, r.message, code.unwrap_or_default());
                        if let Some(log) = &r.log_path {
                            eprintln!("  Log: {log}");
                        }
                    } else {
                        println!("{}", r.message);
                    }
                }
            }

            if any_failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }

        Commands::Stop { serials, all } => {
            let run_all = all || serials.is_empty();
            let results = if run_all {
                match stop_all() {
                    Ok(r) => r,
                    Err(e) => return print_err(cli.json, &e),
                }
            } else {
                let mut res = Vec::new();
                for serial in &serials {
                    match stop_mirror(serial) {
                        Ok(r) => res.push(r),
                        Err(e) => res.push(adb_mirror::StopResult {
                            serial: serial.clone(),
                            stopped: false,
                            pid: None,
                            message: e,
                        }),
                    }
                }
                res
            };

            if cli.json {
                println!(
                    "{}",
                    pretty(json!({
                        "ok": true,
                        "results": results
                    }))
                    .unwrap()
                );
            } else if results.is_empty() {
                println!("No active mirror sessions.");
            } else {
                for r in &results {
                    println!("{}", r.message);
                }
            }
            ExitCode::SUCCESS
        }

        Commands::Rename {
            serial,
            name,
            clear,
        } => {
            let new_alias = if clear { None } else { name.as_deref() };
            match set_device_alias(&serial, new_alias) {
                Ok(saved) => {
                    if cli.json {
                        println!(
                            "{}",
                            reply(json!({ "ok": true, "serial": serial, "alias": saved }))
                        );
                    } else if let Some(n) = saved {
                        println!("Renamed {serial} -> {n}");
                    } else {
                        println!("Cleared custom name for {serial}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::Note {
            serial,
            text,
            clear,
            stdin,
        } => {
            let text = if stdin {
                match read_secret_line("note") {
                    Ok(t) => Some(t),
                    Err(e) => return print_err(cli.json, &e),
                }
            } else {
                text
            };
            if !clear && text.is_none() {
                let current = get_device_note(&serial);
                if cli.json {
                    println!(
                        "{}",
                        reply(json!({ "ok": true, "serial": serial, "note": current }))
                    );
                } else if let Some(n) = current {
                    println!("{n}");
                } else {
                    println!("No note saved for {serial}");
                }
                return ExitCode::SUCCESS;
            }
            let new_note = if clear { None } else { text.as_deref() };
            match set_device_note(&serial, new_note) {
                Ok(saved) => {
                    if cli.json {
                        println!(
                            "{}",
                            reply(json!({ "ok": true, "serial": serial, "has_note": saved.is_some() }))
                        );
                    } else if saved.is_some() {
                        println!("Saved note for {serial}");
                    } else {
                        println!("Cleared note for {serial}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::Tile => match tile_mirror_windows() {
            Ok(count) => {
                if cli.json {
                    println!("{}", reply(json!({ "ok": true, "tiled": count })));
                } else {
                    println!("Tiled {count} mirrored window(s).");
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Connect { address } => match adb_connect(&address) {
            Ok(msg) => {
                if cli.json {
                    println!("{}", reply(json!({ "ok": true, "message": msg })));
                } else {
                    println!("{msg}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Pair { address, code } => match adb_pair(&address, &code) {
            Ok(msg) => {
                if cli.json {
                    println!("{}", reply(json!({ "ok": true, "message": msg })));
                } else {
                    println!("{msg}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Disconnect { address } => match adb_disconnect(address.as_deref()) {
            Ok(msg) => {
                if cli.json {
                    println!("{}", reply(json!({ "ok": true, "message": msg })));
                } else {
                    println!("{msg}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Wireless { serial, port } => match enable_wireless_adb(&serial, port) {
            Ok(target) => {
                if cli.json {
                    println!(
                        "{}",
                        reply(json!({ "ok": true, "serial": serial, "wifi_address": target }))
                    );
                } else {
                    println!("Connected wirelessly at {target}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Screenshot { serial, out } => {
            let resolved_serial = match serial {
                Some(s) => s,
                None => match list_devices() {
                    Ok(devs) => {
                        let online: Vec<_> = devs.into_iter().filter(|d| d.online).collect();
                        if online.len() == 1 {
                            online[0].serial.clone()
                        } else if online.is_empty() {
                            return print_err(cli.json, "No online ADB devices found.");
                        } else {
                            return print_err(
                                cli.json,
                                "Multiple online devices connected; please specify <serial>.",
                            );
                        }
                    }
                    Err(e) => return print_err(cli.json, &e),
                },
            };

            match capture_screenshot(&resolved_serial, out.as_deref()) {
                Ok(path) => {
                    if cli.json {
                        println!(
                            "{}",
                            reply(json!({
                                "ok": true,
                                "serial": resolved_serial,
                                "path": path.display().to_string()
                            }))
                        );
                    } else {
                        println!("Saved screenshot to {}", path.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::OpenShots => match open_screenshots_folder() {
            Ok(path) => {
                if cli.json {
                    println!(
                        "{}",
                        reply(json!({ "ok": true, "path": path.display().to_string() }))
                    );
                } else {
                    println!("Opened {}", path.display());
                }
                ExitCode::SUCCESS
            }
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Broadcast { action } => {
            let res = match action {
                BroadcastAction::Tap {
                    nx,
                    ny,
                    landscape,
                    serials,
                } => resolve_target_serials(&serials)
                    .and_then(|s| broadcast_tap_normalized(&s, nx, ny, landscape)),
                BroadcastAction::Swipe {
                    nx1,
                    ny1,
                    nx2,
                    ny2,
                    ms,
                    landscape,
                    serials,
                } => resolve_target_serials(&serials).and_then(|s| {
                    broadcast_swipe_normalized(&s, nx1, ny1, nx2, ny2, ms, landscape)
                }),
                BroadcastAction::Key { keycode, serials } => {
                    resolve_target_serials(&serials).and_then(|s| broadcast_keyevent(&s, &keycode))
                }
                BroadcastAction::Text { text, serials } => {
                    resolve_target_serials(&serials).and_then(|s| broadcast_text(&s, &text))
                }
                BroadcastAction::ClickText {
                    query,
                    exact,
                    ocr,
                    serials,
                } => resolve_target_serials(&serials)
                    .and_then(|s| broadcast_click_text(&s, &query, exact, ocr)),
                BroadcastAction::Scroll {
                    direction,
                    landscape,
                    serials,
                } => resolve_target_serials(&serials)
                    .and_then(|s| broadcast_scroll(&s, &direction, landscape)),
                BroadcastAction::OpenUrl {
                    url,
                    package,
                    serials,
                } => resolve_target_serials(&serials)
                    .and_then(|s| broadcast_open_url(&s, &url, package.as_deref())),
                BroadcastAction::Launch { package, serials } => {
                    resolve_target_serials(&serials)
                        .and_then(|s| broadcast_launch_app(&s, &package))
                }
                BroadcastAction::WaitText {
                    query,
                    exact,
                    timeout,
                    ocr,
                    serials,
                } => resolve_target_serials(&serials)
                    .and_then(|s| broadcast_wait_text(&s, &query, exact, timeout, ocr)),
                BroadcastAction::Unlock {
                    pin,
                    pin_stdin,
                    serials,
                } => {
                    let pin = if pin_stdin {
                        read_secret_line("PIN or password").map(Some)
                    } else {
                        Ok(pin)
                    };
                    pin.and_then(|pin| {
                        resolve_target_serials(&serials).and_then(|s| broadcast_unlock(&s, pin.as_deref()))
                    })
                }
            };

            match res {
                Ok(results) => {
                    let all_ok = results.iter().all(|r| r.ok);
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({
                                "ok": all_ok,
                                "results": results
                            }))
                            .unwrap()
                        );
                    } else {
                        for r in &results {
                            println!("{}: {}", r.serial, r.message);
                        }
                    }
                    if all_ok {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::CurrentApp { serial } => {
            let targets = match serial {
                Some(s) => vec![s],
                None => match resolve_target_serials(&[]) {
                    Ok(t) => t,
                    Err(e) => return print_err(cli.json, &e),
                },
            };
            let mut rows = Vec::new();
            for s in targets {
                match detect_foreground_app(&s) {
                    Ok(pkg) => rows.push(json!({ "serial": s, "package": pkg })),
                    Err(e) => rows.push(json!({ "serial": s, "package": null, "error": e })),
                }
            }
            if cli.json {
                println!(
                    "{}",
                    pretty(json!({ "ok": true, "devices": rows })).unwrap()
                );
            } else {
                for r in &rows {
                    let s = r["serial"].as_str().unwrap_or("");
                    let p = r["package"].as_str().unwrap_or("(locked / none)");
                    println!("{s:<24} {p}");
                }
            }
            ExitCode::SUCCESS
        }

        Commands::Automations => {
            // Scripts and agents see automations without their custom Unlock PINs.
            let list = adb_mirror::automation::without_pins(
                &load_automations(),
                adb_mirror::automation::HIDDEN_PIN,
            );
            if cli.json {
                println!(
                    "{}",
                    pretty(json!({ "ok": true, "automations": list }))
                        .unwrap()
                );
            } else if list.is_empty() {
                println!("No saved automations.");
            } else {
                for a in &list {
                    println!(
                        "- {} ({} steps, repeat {}x) [{}]",
                        a.name,
                        a.steps.len(),
                        a.repeat,
                        a.id
                    );
                }
            }
            ExitCode::SUCCESS
        }

        Commands::Run {
            name,
            repeat,
            serials,
        } => {
            let list = load_automations();
            let mut auto = match adb_mirror::automation::find_automation(&list, &name) {
                Ok(a) => a.clone(),
                Err(e) => {
                    return print_err(
                        cli.json,
                        &format!("{e} Run '{} automations' to list them.", brand::cli_name()),
                    )
                }
            };

            let all_targets = match resolve_target_serials(&serials) {
                Ok(t) => t,
                Err(e) => return print_err(cli.json, &e),
            };
            // Respect the routine's saved device selection when --serial isn't explicitly provided
            let targets: Vec<String> = if serials.is_empty() && !auto.excluded_serials.is_empty() {
                all_targets
                    .into_iter()
                    .filter(|s| !auto.excluded_serials.contains(s))
                    .collect()
            } else {
                all_targets
            };
            if targets.is_empty() {
                return print_err(
                    cli.json,
                    "No target devices selected for this automation (enable devices in Automations tab or pass --serial).",
                );
            }

            // --display wins over the automation's own choice.
            if !cli.display.is_auto() {
                auto.display = cli.display;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let json_mode = cli.json;
            let mut recorder =
                history::Recorder::start(&auto, &targets, repeat, history::StartedBy::Cli, "");
            let report = run_automation(&auto, &targets, repeat, &cancel, |loop_i, step_i, summary, done| {
                if done.is_some() {
                    recorder.step_done();
                }
                if !json_mode {
                    if let Some(r) = done {
                        let mark = if r.ok { "OK" } else { "WARN" };
                        println!("  [L{loop_i} S{}] [{mark}] {} -> {}", step_i + 1, summary, r.detail);
                    }
                }
            });

            recorder.finish(&report, None);

            // `completed` only means "not cancelled": a run is ok when no step failed too.
            let failed: Vec<_> = report.logs.iter().filter(|l| !l.ok).collect();
            let ok = report.completed && failed.is_empty();
            if cli.json {
                println!(
                    "{}",
                    pretty(json!({ "ok": ok, "failed_steps": failed.len(), "report": report }))
                        .unwrap()
                );
            } else if failed.is_empty() {
                println!(
                    "Finished '{}' ({} steps executed).",
                    report.automation_name, report.steps_executed
                );
            } else {
                println!(
                    "Finished '{}' with {} failed step(s).",
                    report.automation_name,
                    failed.len()
                );
                for l in &failed {
                    println!("  - {}: {}", l.step_summary, l.detail);
                }
            }
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }

        Commands::History {
            automation,
            serial,
            failed,
            limit,
            report,
            clear,
        } => run_history(cli.json, automation, serial, failed, limit, report.as_deref(), clear),

        Commands::Mcp => match run_stdio_server() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => print_err(cli.json, &e),
        },

        Commands::Doctor { report: true } => {
            let text = adb_mirror::diagnostics::build_report();
            if cli.json {
                println!("{}", reply(json!({ "ok": true, "report": text })));
            } else {
                print!("{text}");
            }
            ExitCode::SUCCESS
        }

        Commands::UpdateCheck => {
            let r = adb_mirror::updates::check_for_updates();
            if cli.json {
                println!(
                    "{}",
                    pretty(json!({
                        "ok": !matches!(r.mirrorpilot, adb_mirror::updates::UpdateStatus::Failed { .. }),
                        "update_check": r
                    }))
                    .unwrap()
                );
            } else {
                for (name, status) in [(brand::PRODUCT_NAME, &r.mirrorpilot), ("scrcpy", &r.scrcpy)] {
                    println!("{}", status.describe(name));
                    if let Some(url) = status.download_url() {
                        println!("  Download page: {url}");
                    }
                }
            }
            if matches!(r.mirrorpilot, adb_mirror::updates::UpdateStatus::Failed { .. }) {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }

        Commands::Update => {
            let mut progress = |line: &str| {
                if !cli.json {
                    println!("{line}");
                }
            };
            match adb_mirror::updates::update_now(&mut progress) {
                Ok(outcome) => {
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({ "ok": true, "update": outcome })).unwrap()
                        );
                    } else {
                        match &outcome {
                            adb_mirror::updates::UpdateOutcome::UpToDate { installed } => {
                                println!("{} {installed}: you're up to date.", brand::PRODUCT_NAME)
                            }
                            adb_mirror::updates::UpdateOutcome::Installed {
                                version, url, ..
                            } => {
                                println!("{} {version} is installed.", brand::PRODUCT_NAME);
                                println!(
                                    "Restart {0}, and any AI app using `mirrorpilot mcp`, to use it.",
                                    brand::PRODUCT_NAME
                                );
                                println!("What's new: {url}");
                            }
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => print_err(cli.json, &format!("Couldn't update: {e}")),
            }
        }

        Commands::Doctor { report: false } => {
            let report = run_doctor();
            if cli.json {
                println!(
                    "{}",
                    pretty(json!({ "ok": report.adb_found && report.scrcpy_found, "doctor": report }))
                        .unwrap()
                );
            } else {
                println!("{} v{}", brand::cli_product_name(), report.version);
                println!(
                    "  adb:    {} ({})",
                    if report.adb_found { "OK" } else { "MISSING" },
                    report.adb_version.as_deref().unwrap_or("-")
                );
                println!(
                    "  scrcpy: {} ({})",
                    if !report.scrcpy_found {
                        "MISSING"
                    } else if report.scrcpy_outdated {
                        "TOO OLD"
                    } else {
                        "OK"
                    },
                    report.scrcpy_version.as_deref().unwrap_or("-")
                );
                println!(
                    "  data:   {} ({})",
                    if report.data_folder_writable { "OK" } else { "NOT WRITABLE" },
                    report.data_folder
                );
                if !report.set_aside_files.is_empty() {
                    println!("  set aside (unreadable): {}", report.set_aside_files.join(", "));
                }
                println!(
                    "  devices: {} online, {} unauthorized | {} active mirror(s) | agent paused: {}",
                    report.online_devices,
                    report.unauthorized_devices,
                    report.active_mirrors,
                    report.agent_paused
                );
                for rec in &report.recommendations {
                    println!("  -> {rec}");
                }
            }
            // Scripts can check the exit code: 1 when a phone tool is missing.
            if report.adb_found && report.scrcpy_found {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }

        Commands::UiTree { serial } => {
            let resolved = match serial {
                Some(s) => s,
                None => match resolve_target_serials(&[]) {
                    Ok(t) if t.len() == 1 => t[0].clone(),
                    Ok(_) => return print_err(cli.json, "Multiple online devices connected; specify <serial>."),
                    Err(e) => return print_err(cli.json, &e),
                },
            };
            match inspect_ui_tree(&resolved) {
                Ok(elements) => {
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({
                                "ok": true,
                                "serial": resolved,
                                "count": elements.len(),
                                "elements": elements
                            }))
                            .unwrap()
                        );
                    } else {
                        for el in &elements {
                            let label = if !el.text.is_empty() {
                                &el.text
                            } else {
                                &el.content_desc
                            };
                            println!(
                                "[{},{}] clickable={} id={} label=\"{}\"",
                                el.center[0], el.center[1], el.clickable, el.resource_id, label
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::InstallApk { apk, serials } => {
            let targets = match resolve_target_serials(&serials) {
                Ok(t) => t,
                Err(e) => return print_err(cli.json, &e),
            };
            match broadcast_install_apk(&targets, &apk) {
                Ok(results) => {
                    let all_ok = results.iter().all(|r| r.ok);
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({ "ok": all_ok, "results": results }))
                                .unwrap()
                        );
                    } else {
                        for r in &results {
                            let msg = if r.ok { r.message.clone() } else { adb_mirror::explain_install_error(&r.message) };
                            println!("{}: {}", r.serial, msg);
                        }
                    }
                    if all_ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::StopApp { package, serials } => {
            let targets = match resolve_target_serials(&serials) {
                Ok(t) => t,
                Err(e) => return print_err(cli.json, &e),
            };
            match broadcast_stop_app(&targets, &package) {
                Ok(results) => {
                    let all_ok = results.iter().all(|r| r.ok);
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({ "ok": all_ok, "results": results }))
                                .unwrap()
                        );
                    } else {
                        for r in &results {
                            println!("{}: {}", r.serial, r.message);
                        }
                    }
                    if all_ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::ClearApp { package, serials } => {
            let targets = match resolve_target_serials(&serials) {
                Ok(t) => t,
                Err(e) => return print_err(cli.json, &e),
            };
            match broadcast_clear_app(&targets, &package) {
                Ok(results) => {
                    let all_ok = results.iter().all(|r| r.ok);
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({ "ok": all_ok, "results": results }))
                                .unwrap()
                        );
                    } else {
                        for r in &results {
                            println!("{}: {}", r.serial, r.message);
                        }
                    }
                    if all_ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::PushFile {
            file,
            remote,
            serials,
        } => {
            let targets = match resolve_target_serials(&serials) {
                Ok(t) => t,
                Err(e) => return print_err(cli.json, &e),
            };
            match broadcast_push_file(&targets, &file, &remote) {
                Ok(results) => {
                    let all_ok = results.iter().all(|r| r.ok);
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({ "ok": all_ok, "results": results }))
                                .unwrap()
                        );
                    } else {
                        for r in &results {
                            println!("{}: {}", r.serial, r.message);
                        }
                    }
                    if all_ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::Logcat { serial, lines } => {
            let resolved = match serial {
                Some(s) => s,
                None => match resolve_target_serials(&[]) {
                    Ok(t) if t.len() == 1 => t[0].clone(),
                    Ok(_) => return print_err(cli.json, "Multiple online devices connected; specify <serial>."),
                    Err(e) => return print_err(cli.json, &e),
                },
            };
            match read_logcat(&resolved, lines) {
                Ok(text) => {
                    if cli.json {
                        println!(
                            "{}",
                            pretty(json!({ "ok": true, "serial": resolved, "logcat": text }))
                                .unwrap()
                        );
                    } else {
                        print!("{text}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => print_err(cli.json, &e),
            }
        }

        Commands::AgentPause { state } => {
            if let Some(st) = state {
                let pause = match st.trim().to_ascii_lowercase().as_str() {
                    "on" | "true" | "1" | "pause" => true,
                    "off" | "false" | "0" | "resume" => false,
                    other => {
                        return print_err(
                            cli.json,
                            &format!("Invalid agent-pause state '{other}'. Use 'on' or 'off'."),
                        );
                    }
                };
                if let Err(e) = set_agent_paused(pause, Some("CLI toggle")) {
                    return print_err(cli.json, &e);
                }
            }
            let paused = is_agent_paused();
            if cli.json {
                println!("{}", reply(json!({ "ok": true, "agent_paused": paused })));
            } else {
                println!("Agent control paused: {paused}");
            }
            ExitCode::SUCCESS
        }

        Commands::Pictures { action } => run_pictures(cli.json, action.unwrap_or(PicturesAction::List)),

        Commands::Backup { file } => run_backup(cli.json, file),

        Commands::Restore { file, only, add } => run_restore(cli.json, &file, only.as_deref(), add),
    }
}

fn run_pictures(json_mode: bool, action: PicturesAction) -> ExitCode {
    use adb_mirror::pictures::{self, PictureInfo};
    let mut automations = load_automations();
    let saved = pictures::list_pictures(&automations);
    // The saved picture a typed name means, in any case.
    let find = |name: &str| -> Result<PictureInfo, String> {
        saved
            .iter()
            .find(|p| pictures::same_picture(&p.name, name))
            .cloned()
            .ok_or_else(|| format!("No saved picture called '{name}'. See 'mirrorpilot pictures'."))
    };
    const REOPEN: &str = "If MirrorPilot is open, close and reopen it so it doesn't save the old names back.";
    match action {
        PicturesAction::List => {
            let missing = pictures::missing_pictures(&automations, &saved);
            if json_mode {
                let missing: Vec<_> = missing
                    .iter()
                    .map(|(name, used_by)| json!({ "name": name, "used_by": used_by }))
                    .collect();
                let folder = adb_mirror::imagematch::pictures_dir();
                println!(
                    "{}",
                    pretty(json!({ "ok": true, "folder": folder, "pictures": saved, "missing": missing })).unwrap()
                );
                return ExitCode::SUCCESS;
            }
            if saved.is_empty() {
                println!("No saved pictures. Cut one out from a \"Tap picture\" step in the app.");
            }
            let width = saved.iter().map(|p| p.name.chars().count()).max().unwrap_or(0);
            for p in &saved {
                let used = if p.unused() {
                    "not used".to_string()
                } else {
                    format!("used by {}", pictures::users_label(&p.used_by))
                };
                println!(
                    "{:<width$}  {:>9}  {:>8}  {}",
                    p.name,
                    format!("{}x{}", p.width, p.height),
                    pictures::size_label(p.file_bytes),
                    used
                );
            }
            let unused = saved.iter().filter(|p| p.unused()).count();
            if unused > 0 {
                println!("{unused} of {} not used by any automation.", saved.len());
            }
            for (name, users) in &missing {
                println!("Missing: '{name}' isn't saved, but steps look for it in {}.", pictures::users_label(users));
            }
            ExitCode::SUCCESS
        }
        PicturesAction::Rename { name, new_name } => {
            let old = match find(&name) {
                Ok(p) => p.name,
                Err(e) => return print_err(json_mode, &e),
            };
            let new = match pictures::rename_picture(&old, &new_name) {
                Ok(n) => n,
                Err(e) => return print_err(json_mode, &e),
            };
            let users = pictures::users_of(&automations, &old);
            let steps = pictures::rename_in_steps(&mut automations, &old, &new);
            if steps > 0 {
                if let Err(e) = adb_mirror::automation::save_automations(&automations) {
                    // Put the picture back, so the steps still find it.
                    let undo = pictures::rename_picture(&new, &old);
                    let note = if undo.is_ok() { " The picture keeps its old name." } else { "" };
                    return print_err(json_mode, &format!("Couldn't save the automations ({e}).{note}"));
                }
            }
            if json_mode {
                println!(
                    "{}",
                    pretty(json!({ "ok": true, "from": old, "to": new, "steps_changed": steps, "automations": users }))
                        .unwrap()
                );
            } else {
                println!("Renamed '{old}' to '{new}'.");
                if steps > 0 {
                    println!("{steps} step(s) now use the new name: {}.", pictures::users_label(&users));
                    println!("{REOPEN}");
                }
            }
            ExitCode::SUCCESS
        }
        PicturesAction::Delete { name, force } => {
            let pic = match find(&name) {
                Ok(p) => p,
                Err(e) => return print_err(json_mode, &e),
            };
            if !pic.unused() && !force {
                return print_err(
                    json_mode,
                    &format!(
                        "'{}' is used by {}. Those steps would fail without it. Add --force to delete it anyway.",
                        pic.name,
                        pictures::users_label(&pic.used_by)
                    ),
                );
            }
            if let Err(e) = pictures::delete_picture(&pic.name) {
                return print_err(json_mode, &e);
            }
            if json_mode {
                println!("{}", pretty(json!({ "ok": true, "deleted": pic.name, "used_by": pic.used_by })).unwrap());
            } else {
                println!("Deleted '{}' (it is in the Recycle Bin).", pic.name);
                if !pic.unused() {
                    println!("These still look for it: {}.", pictures::users_label(&pic.used_by));
                }
            }
            ExitCode::SUCCESS
        }
    }
}

fn run_backup(json_mode: bool, file: Option<PathBuf>) -> ExitCode {
    use adb_mirror::backup;
    let out = match file {
        Some(f) => f,
        None => backup::default_backup_path(&std::env::current_dir().unwrap_or_default()),
    };
    match backup::create_backup(&out) {
        Ok(rep) => {
            if json_mode {
                println!("{}", pretty(json!({ "ok": true, "backup": rep })).unwrap());
            } else {
                println!("Backup saved to {}", rep.path.display());
                for line in rep.contents.lines() {
                    println!("  {line}");
                }
                for s in &rep.skipped {
                    println!("  Left out: {s}");
                }
                println!("{}", backup::PIN_NOTE);
            }
            ExitCode::SUCCESS
        }
        Err(e) => print_err(json_mode, &e),
    }
}

fn run_restore(json_mode: bool, file: &std::path::Path, only: Option<&str>, add: bool) -> ExitCode {
    use adb_mirror::backup::{self, AutomationsMode, RestoreChoice};
    let parts = match only {
        Some(list) => match backup::parse_parts(list) {
            Ok(p) => p,
            Err(e) => return print_err(json_mode, &e),
        },
        None => backup::Part::defaults(),
    };
    let choice = RestoreChoice {
        parts,
        mode: if add { AutomationsMode::Add } else { AutomationsMode::Replace },
    };
    let rep = match backup::read_backup(file).and_then(|b| backup::restore_backup(&b, &choice)) {
        Ok(rep) => rep,
        Err(e) => return print_err(json_mode, &e),
    };
    if json_mode {
        println!("{}", pretty(json!({ "ok": true, "restore": rep })).unwrap());
        return ExitCode::SUCCESS;
    }
    println!("Restored from {}:", file.display());
    for line in &rep.restored {
        println!("  {line}");
    }
    for r in &rep.renamed_pictures {
        println!("  Picture '{}' kept as '{}' (one with that name was already saved)", r.from, r.to);
    }
    for p in &rep.not_in_backup {
        println!("  Not in the backup: {}", p.label());
    }
    match &rep.before_restore {
        Some(dir) => println!("The files it replaced were copied to {}", dir.display()),
        None => println!("No files were replaced."),
    }
    for n in &rep.notes {
        println!("{n}");
    }
    println!("If MirrorPilot is open, close and reopen it to see the restored data.");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(flags: &[&str]) -> Result<StartArgs, clap::Error> {
        let argv = ["mirrorpilot", "start"].iter().chain(flags);
        match Cli::try_parse_from(argv)?.command {
            Some(Commands::Start(args)) => Ok(args),
            _ => unreachable!("parsed as start"),
        }
    }

    #[test]
    fn start_flags_become_one_off_overrides() {
        assert_eq!(start_overrides(&start(&[]).unwrap()), MirrorOverrides::default());
        let o = start_overrides(
            &start(&["--show", "camera", "--camera-facing", "back", "--no-h265", "--lock-on-close"])
                .unwrap(),
        );
        assert_eq!(o.video_source, Some(VideoSource::Camera));
        assert_eq!(o.camera_facing, Some(CameraFacing::Back));
        assert_eq!((o.h265, o.lock_on_close), (Some(false), Some(true)));
        let o = start_overrides(
            &start(&["--show", "second-screen", "--display-size", "1280x720", "--h265"]).unwrap(),
        );
        assert_eq!(o.video_source, Some(VideoSource::NewDisplay));
        assert_eq!(o.display_size, Some(DisplaySize { width: 1280, height: 720 }));
        assert_eq!((o.h265, o.lock_on_close), (Some(true), None));
    }

    #[test]
    fn doctor_report_and_update_check_parse() {
        let parse = |argv: &[&str]| Cli::try_parse_from(argv).unwrap().command;
        assert!(matches!(
            parse(&["mirrorpilot", "doctor"]),
            Some(Commands::Doctor { report: false })
        ));
        assert!(matches!(
            parse(&["mirrorpilot", "doctor", "--report"]),
            Some(Commands::Doctor { report: true })
        ));
        assert!(matches!(
            parse(&["mirrorpilot", "update-check", "--json"]),
            Some(Commands::UpdateCheck)
        ));
        assert!(matches!(
            parse(&["mirrorpilot", "update"]),
            Some(Commands::Update)
        ));
    }

    #[test]
    fn bad_start_flags_are_refused() {
        assert!(start(&["--show", "tv"]).is_err());
        assert!(start(&["--camera-facing", "side"]).is_err());
        assert!(start(&["--display-size", "big"]).is_err());
        assert!(start(&["--display-size", "50x50"]).is_err());
        assert!(start(&["--h265", "--no-h265"]).is_err());
        assert!(start(&["--lock-on-close", "--no-lock-on-close"]).is_err());
    }

    #[test]
    fn backup_and_restore_parse() {
        let cli = Cli::try_parse_from(["mirrorpilot", "backup", "--json"]).unwrap();
        assert!(cli.json && matches!(cli.command, Some(Commands::Backup { file: None })));
        let cli = Cli::try_parse_from(["mirrorpilot", "restore", "b.mpbackup", "--only", "settings,agents", "--add"]).unwrap();
        match cli.command {
            Some(Commands::Restore { file, only, add }) => {
                assert_eq!(file, PathBuf::from("b.mpbackup"));
                assert_eq!(only.as_deref(), Some("settings,agents"));
                assert!(add);
            }
            _ => unreachable!("parsed as restore"),
        }
        assert!(Cli::try_parse_from(["mirrorpilot", "restore"]).is_err());
    }
}

/// Reads a PIN or note from standard input (`--pin-stdin`, `note --stdin`), so it never
/// appears on the command line or in shell history. Asks for it when run in a console.
fn read_secret_line(what: &str) -> Result<String, String> {
    use std::io::IsTerminal;
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        eprint!("Type the {what} and press Enter: ");
    }
    first_line(&mut stdin.lock(), what)
}

/// The first line of `input`, without its line ending (or a leading byte-order mark).
fn first_line(input: &mut impl std::io::BufRead, what: &str) -> Result<String, String> {
    let mut line = String::new();
    input
        .read_line(&mut line)
        .map_err(|e| format!("Couldn't read the {what} from standard input: {e}"))?;
    let line = line.trim_end_matches(['\r', '\n']).trim_start_matches('\u{feff}');
    if line.is_empty() {
        return Err(format!("No {what} on standard input."));
    }
    Ok(line.to_string())
}

#[cfg(test)]
mod stdin_tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("mirrorpilot").chain(args.iter().copied()))
    }

    #[test]
    fn pictures_commands_parse() {
        assert!(matches!(parse(&["pictures"]).unwrap().command, Some(Commands::Pictures { action: None })));
        assert!(matches!(
            parse(&["pictures", "list", "--json"]).unwrap(),
            Cli { json: true, command: Some(Commands::Pictures { action: Some(PicturesAction::List) }), .. }
        ));
        let Some(Commands::Pictures { action: Some(PicturesAction::Rename { name, new_name }) }) =
            parse(&["pictures", "rename", "Reward", "Gift box"]).unwrap().command
        else {
            panic!("rename")
        };
        assert_eq!((name.as_str(), new_name.as_str()), ("Reward", "Gift box"));
        let Some(Commands::Pictures { action: Some(PicturesAction::Delete { name, force }) }) =
            parse(&["pictures", "delete", "Old", "--force"]).unwrap().command
        else {
            panic!("delete")
        };
        assert!(name == "Old" && force);
        assert!(parse(&["pictures", "rename", "OnlyOne"]).is_err());
    }

    #[test]
    fn first_line_drops_only_the_line_ending() {
        let read = |s: &str| first_line(&mut s.as_bytes(), "PIN");
        assert_eq!(read("1234\r\n").unwrap(), "1234");
        assert_eq!(read("1234\nsecond line\n").unwrap(), "1234");
        assert_eq!(read(" pass word \n").unwrap(), " pass word ");
        assert_eq!(read("\u{feff}0000").unwrap(), "0000");
        assert!(read("").is_err());
        assert!(read("\r\n").is_err());
    }

    #[test]
    fn unlock_takes_the_pin_from_stdin_or_the_old_flag() {
        let Some(Commands::Broadcast {
            action: BroadcastAction::Unlock { pin, pin_stdin, .. },
        }) = parse(&["broadcast", "unlock", "--pin-stdin"]).unwrap().command
        else {
            panic!("expected broadcast unlock");
        };
        assert!(pin_stdin);
        assert_eq!(pin, None);

        let Some(Commands::Broadcast {
            action: BroadcastAction::Unlock { pin, pin_stdin, .. },
        }) = parse(&["broadcast", "unlock", "--pin", "1234"]).unwrap().command
        else {
            panic!("expected broadcast unlock");
        };
        assert!(!pin_stdin);
        assert_eq!(pin.as_deref(), Some("1234"));

        assert!(parse(&["broadcast", "unlock", "--pin", "1234", "--pin-stdin"]).is_err());
    }

    #[test]
    fn note_takes_the_text_from_stdin_or_the_old_argument() {
        let Some(Commands::Note { text, stdin, .. }) = parse(&["note", "emulator-5554", "--stdin"]).unwrap().command
        else {
            panic!("expected note");
        };
        assert!(stdin);
        assert_eq!(text, None);

        let Some(Commands::Note { text, stdin, .. }) = parse(&["note", "emulator-5554", "1234"]).unwrap().command
        else {
            panic!("expected note");
        };
        assert!(!stdin);
        assert_eq!(text.as_deref(), Some("1234"));

        assert!(parse(&["note", "emulator-5554", "1234", "--stdin"]).is_err());
        assert!(parse(&["note", "emulator-5554", "--stdin", "--clear"]).is_err());
    }
}

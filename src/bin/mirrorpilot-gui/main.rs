#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use adb_mirror::automation::{
    detect_any_open_app, list_device_packages, load_automations, run_automation,
    run_automation_part, save_automations, Automation, AutomationStep, Step, StepExecutionReport,
};
use adb_mirror::gridview::{self, GridPhone};
use adb_mirror::keymap::{load_keymaps, save_keymaps, KeyMaps};
use adb_mirror::sync::{SyncController, SyncTarget};
use adb_mirror::{
    acquire_single_instance_or_focus, adb_connect, adb_disconnect, adb_pair, agent_pause_state,
    app_data_dir, brand, broadcast_click_text, broadcast_install_apk, broadcast_keyevent,
    broadcast_push_file, broadcast_scroll, broadcast_unlock, capture_screenshot,
    enable_wireless_adb, find_adb, find_scrcpy, forget_wifi_host, last_mirror_failure,
    launch_winget_prereq_install, list_devices, load_config, open_screenshots_folder, save_config,
    set_agent_paused, set_device_alias, set_device_note, start_all, start_mirror_result, stop_all,
    stop_mirror, tile_mirror_windows, AgentPause, DeviceInfo, MirrorOptions, Transport,
};
use eframe::egui;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod agents_page;
mod automations;
mod backup_ui;
mod devices;
mod diagnostics;
mod edit_history;
mod history;
mod icons;
mod keys_editor;
mod mark_raster;
mod mirror_failures;
mod onboarding;
mod pages;
mod pictures;
mod pictures_manager;
mod shell;
mod theme;
mod widgets;

use theme::ThemeChoice;

/// eframe storage key for the Light/Dark/System choice.
const THEME_KEY: &str = "mirrorpilot.theme";

/// An automation edit still in progress is saved this long after its last change.
const AUTOMATION_SAVE_DELAY: Duration = Duration::from_millis(500);

/// The five destinations of the left rail.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Page {
    Devices,
    Group,
    Automations,
    Agents,
    Settings,
}

enum WorkerCmd {
    Refresh,
    Start {
        serial: String,
        label: String,
        opts: MirrorOptions,
    },
    Reconnect {
        serial: String,
        label: String,
        opts: MirrorOptions,
    },
    StartAll {
        opts: MirrorOptions,
        force: bool,
    },
    Stop(String),
    StopAll,
    Connect(String),
    Pair {
        address: String,
        code: String,
    },
    Disconnect(String),
    EnableWireless(String),
    Screenshot(String),
    BroadcastKey {
        serials: Vec<String>,
        keycode: String,
    },
    BroadcastScroll {
        serials: Vec<String>,
        direction: String,
    },
    BroadcastClickText {
        serials: Vec<String>,
        query: String,
    },
    BroadcastUnlock(Vec<String>),
    BatchInstallApk {
        serials: Vec<String>,
        path: PathBuf,
    },
    BatchPushFile {
        serials: Vec<String>,
        path: PathBuf,
    },
    LoadPackages(String),
    DetectOpenApp {
        serials: Vec<String>,
        auto_idx: usize,
        step_idx: usize,
    },
}

enum WorkerEvent {
    Devices {
        devices: Result<Vec<DeviceInfo>, String>,
        saved_wifi_hosts: Vec<String>,
        device_aliases: HashMap<String, String>,
        device_notes: HashMap<String, String>,
        /// Phones switched to H.264 (also by the command line or an agent).
        h264_phones: Vec<String>,
        /// Devices switched to normal typing (also by the command line or an agent).
        plain_keyboard_phones: Vec<String>,
        adb_ready: bool,
        scrcpy_ready: bool,
        scrcpy_version: Option<(u32, u32)>,
        adb_version: Option<String>,
    },
    Toast {
        ok: bool,
        message: String,
    },
    /// A mirror start failed with a reason read from the scrcpy log.
    MirrorFailed {
        serial: String,
        label: String,
        failure: adb_mirror::mirrorlog::MirrorFailure,
    },
    PackagesLoaded(Vec<String>),
    OpenAppDetected {
        auto_idx: usize,
        step_idx: usize,
        package: String,
    },
    AutomationProgress {
        loop_index: u32,
        step_index: usize,
        summary: String,
        completed_report: Option<StepExecutionReport>,
    },
    AutomationFinished {
        name: String,
        cancelled: bool,
        steps_executed: usize,
        failed_steps: usize,
    },
    /// The user picked an APK in the file dialog opened from the selection bar.
    ApkChosen {
        serials: Vec<String>,
        path: PathBuf,
    },
    /// Result of the AI Agents page's "Test connection": (tool count, milliseconds).
    McpTest(Result<(usize, u64), String>),
}

struct Toast {
    ok: bool,
    message: String,
    created: Instant,
    /// Buttons for a mirror failure (its fix and Open log).
    action: Option<mirror_failures::ToastAction>,
    /// Buttons for an update (Update now, Restart now); such a toast stays until closed.
    update: Option<diagnostics::UpdateToast>,
}

struct MirrorApp {
    cmd_tx: Sender<WorkerCmd>,
    /// A Refresh is queued and not yet started; at most one waits at a time.
    refresh_pending: Arc<AtomicBool>,
    evt_tx: Sender<WorkerEvent>,
    evt_rx: Receiver<WorkerEvent>,
    page: Page,
    theme_choice: ThemeChoice,
    /// Cards ticked on the Devices screen (targets of the floating action bar).
    selected: HashSet<String>,
    search: String,
    focus_search: bool,
    show_add_device: bool,
    add_tab: devices::AddTab,
    onboarding: onboarding::Onboarding,
    agents_ui: agents_page::AgentsUi,
    /// First-run guide finished or skipped (stored in eframe storage).
    onboarded: bool,
    sync_ctrl: SyncController,
    sync_excluded: HashSet<String>,
    wanted_mirrors: HashSet<String>,
    reconnect_state: HashMap<String, (Instant, u8)>,
    /// Why each phone's last mirror failed, shown on its card until it mirrors again.
    mirror_failures: HashMap<String, adb_mirror::mirrorlog::MirrorFailure>,
    /// When a start was last asked for, per phone: a log older than that is the previous
    /// start's, so it isn't read as this start's failure.
    start_requested: HashMap<String, SystemTime>,
    /// Settings › Diagnostics' mirror logs, read when the user opens them.
    mirror_logs: Option<Vec<mirror_failures::LogEntry>>,
    devices: Vec<DeviceInfo>,
    last_error: Option<String>,
    toast: Option<Toast>,
    options: MirrorOptions,
    wifi_input: String,
    tap_text_input: String,
    pair_addr_input: String,
    pair_code_input: String,
    editing_serial: Option<String>,
    editing_name: String,
    editing_note_serial: Option<String>,
    editing_note_text: String,
    revealed_notes: HashSet<String>,
    agent_paused: bool,
    /// The pause file could not be read, so agents are held paused (fail closed).
    agent_pause_unreadable: bool,
    /// Saved files that couldn't be read: set-aside file names not yet dismissed, and
    /// messages for files that couldn't even be moved aside.
    set_aside_files: Vec<String>,
    unmovable_data_files: Vec<String>,
    // No-code Automations state
    automations: Vec<Automation>,
    /// Time of the last editor change not yet saved (see `save_automations_when_idle`).
    automations_dirty: Option<Instant>,
    selected_auto_idx: usize,
    installed_packages: Vec<String>,
    auto_running: bool,
    auto_cancel: Arc<AtomicBool>,
    auto_active_step: Option<(u32, usize, String)>,
    /// Each automation's last run, step by step, for its "Last run" panel.
    auto_run_logs: automations::RunLogs,
    schedule_last_run: HashMap<String, Instant>,
    /// The Automations page's History view.
    history_ui: history::HistoryUi,
    show_import_box: bool,
    /// Undo and Redo in the automation editor.
    auto_history: edit_history::EditHistory,
    import_json_text: String,
    last_poll: Instant,
    auto_mirrored_once: bool,
    adb_ready: bool,
    scrcpy_ready: bool,
    /// Installed scrcpy (major, minor), when known; gates the optional Settings switches.
    scrcpy_version: Option<(u32, u32)>,
    /// Installed adb version for Settings, when known (asked once by the worker, then cached).
    adb_version: Option<String>,
    /// Game key profiles (keymaps.json); whether they are on lives in `sync_ctrl`.
    keymaps: KeyMaps,
    picking_key: bool,
    renaming_profile: Option<String>,
    /// Saved pictures for "Tap picture" steps, and the cut-out window when open.
    pictures: Vec<String>,
    picture_cap: Option<pictures::PictureCapture>,
    /// Automations › Pictures, when open.
    pictures_mgr: Option<pictures_manager::PicturesManager>,
    /// An import waiting for "Pictures with the same name": the import and those names.
    picture_import: Option<(adb_mirror::pictures::Import, Vec<String>)>,
    /// Settings › Backup: file dialogs in progress and the restore window.
    backup_ui: backup_ui::BackupUi,
    /// Live previews on device cards (Settings > Appearance), refreshed one phone at a time.
    previews: HashMap<String, egui::TextureHandle>,
    preview_last: HashMap<String, Instant>,
    preview_busy: bool,
    preview_tx: Sender<(String, Option<egui::ColorImage>)>,
    preview_rx: Receiver<(String, Option<egui::ColorImage>)>,
}

impl MirrorApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (preview_tx, preview_rx) = mpsc::channel();
        let theme_choice = cc
            .storage
            .and_then(|s| s.get_string(THEME_KEY))
            .map(|k| ThemeChoice::from_key(&k))
            .unwrap_or(ThemeChoice::System);
        theme::install(&cc.egui_ctx, theme_choice);
        let onboarded = cc
            .storage
            .and_then(|s| s.get_string(onboarding::ONBOARDED_KEY))
            .is_some_and(|v| v == "1");

        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
        let evt_tx_worker = evt_tx.clone();
        let ctx = cc.egui_ctx.clone();
        // The Refresh sent at the end of `new` is pending from the start.
        let refresh_pending = Arc::new(AtomicBool::new(true));
        let refresh_pending_worker = refresh_pending.clone();

        thread::spawn(move || {
            let evt_tx = evt_tx_worker;
            // A hash of what the last refresh reported, to repaint only when that changes
            // (a hash, so no extra copy of the device notes is kept).
            let mut last_shown: Option<u64> = None;
            // Sends the refresh; true when it differs from the last one.
            let mut emit_refresh = |tx: &Sender<WorkerEvent>| {
                let devices = list_devices();
                let cfg = load_config();
                let adb_ready = find_adb().is_some();
                let scrcpy_ready = find_scrcpy().is_some();
                let scrcpy_version = adb_mirror::scrcpy_version();
                let adb_version = adb_mirror::adb_version();
                // DeviceInfo has no PartialEq, so compare the Debug text (maps sorted).
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&format!(
                    "{:?}",
                    (
                        &devices,
                        &cfg.saved_wifi_hosts,
                        &cfg.h264_phones,
                        &cfg.plain_keyboard_phones,
                        cfg.device_aliases.iter().collect::<BTreeMap<_, _>>(),
                        cfg.device_notes.iter().collect::<BTreeMap<_, _>>(),
                        adb_ready,
                        scrcpy_ready,
                        scrcpy_version,
                        &adb_version,
                    )
                ), &mut hasher);
                let shown = std::hash::Hasher::finish(&hasher);
                let changed = last_shown != Some(shown);
                last_shown = Some(shown);
                let _ = tx.send(WorkerEvent::Devices {
                    devices,
                    saved_wifi_hosts: cfg.saved_wifi_hosts,
                    h264_phones: cfg.h264_phones,
                    plain_keyboard_phones: cfg.plain_keyboard_phones,
                    device_aliases: cfg.device_aliases,
                    device_notes: cfg.device_notes,
                    adb_ready,
                    scrcpy_ready,
                    scrcpy_version,
                    adb_version,
                });
                changed
            };

            while let Ok(cmd) = cmd_rx.recv() {
                let mut repaint = true;
                let handle = || match cmd {
                    WorkerCmd::Refresh => {
                        // From here on a new Refresh may be queued again.
                        refresh_pending_worker.store(false, Ordering::Relaxed);
                        // Nothing shown changed: no repaint, the event waits for the next frame.
                        repaint = emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Start {
                        serial,
                        label,
                        opts,
                    } => {
                        let r = start_mirror_result(&serial, Some(&label), &opts, false);
                        let ev = match r.failure() {
                            _ if r.started || r.already_running => WorkerEvent::Toast {
                                ok: true,
                                message: r.message,
                            },
                            Some(failure) => WorkerEvent::MirrorFailed {
                                serial,
                                label,
                                failure,
                            },
                            None => WorkerEvent::Toast {
                                ok: false,
                                message: r.message,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Reconnect {
                        serial,
                        label,
                        opts,
                    } => {
                        // Let HyperOS/Android finish resetting ADB after lockscreen unlock
                        thread::sleep(Duration::from_millis(1200));
                        if serial.contains(':') {
                            let _ = adb_connect(&serial);
                        }
                        let r = start_mirror_result(&serial, Some(&label), &opts, true);
                        let ev = match r.failure() {
                            _ if r.started => WorkerEvent::Toast {
                                ok: true,
                                message: format!(
                                    "Reconnected {label} (PID {})",
                                    r.pid.unwrap_or(0)
                                ),
                            },
                            // A drop again: the next refresh tries once more (up to 3 times).
                            Some(f) if f.retry_helps() => WorkerEvent::Toast {
                                ok: false,
                                message: format!("Reconnect failed for {label}: {}", r.message),
                            },
                            Some(failure) => WorkerEvent::MirrorFailed {
                                serial,
                                label,
                                failure,
                            },
                            None => WorkerEvent::Toast {
                                ok: false,
                                message: format!("Reconnect failed for {label}: {}", r.message),
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::StartAll { opts, force } => {
                        let mut failures = Vec::new();
                        let ev = match start_all(&opts, force) {
                            Ok(results) => {
                                // Each phone that failed with a reason gets it on its card.
                                for r in &results {
                                    if let (false, false, Some(failure)) =
                                        (r.started, r.already_running, r.failure())
                                    {
                                        failures.push(WorkerEvent::MirrorFailed {
                                            serial: r.serial.clone(),
                                            label: opts
                                                .device_aliases
                                                .get(&r.serial)
                                                .cloned()
                                                .unwrap_or_else(|| r.serial.clone()),
                                            failure,
                                        });
                                    }
                                }
                                if results.is_empty() {
                                    WorkerEvent::Toast {
                                        ok: false,
                                        message: "No online ADB devices to mirror.".to_string(),
                                    }
                                } else {
                                    let started = results.iter().filter(|r| r.started).count();
                                    let running =
                                        results.iter().filter(|r| r.already_running).count();
                                    let failed = results
                                        .iter()
                                        .filter(|r| !r.started && !r.already_running)
                                        .count();
                                    let h264 = results
                                        .iter()
                                        .filter(|r| {
                                            r.started && r.message.contains("now uses H.264")
                                        })
                                        .count();
                                    WorkerEvent::Toast {
                                        ok: failed == 0,
                                        message: devices::mirror_start_summary(
                                            started, running, failed, h264,
                                        ),
                                    }
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        // After the summary, so a failure's message (with its buttons) stays.
                        for failure in failures {
                            let _ = evt_tx.send(failure);
                        }
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Stop(serial) => {
                        let ev = match stop_mirror(&serial) {
                            Ok(r) => WorkerEvent::Toast {
                                ok: true,
                                message: r.message,
                            },
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::StopAll => {
                        let ev = match stop_all() {
                            Ok(results) => {
                                let count = results.iter().filter(|r| r.stopped).count();
                                WorkerEvent::Toast {
                                    ok: true,
                                    message: if count == 0 {
                                        "No active mirror sessions to stop.".to_string()
                                    } else {
                                        format!("Stopped {count} mirror session(s).")
                                    },
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Connect(addr) => {
                        let ev = match adb_connect(&addr) {
                            Ok(msg) => WorkerEvent::Toast {
                                ok: true,
                                message: msg,
                            },
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Pair { address, code } => {
                        let ev = match adb_pair(&address, &code) {
                            Ok(msg) => WorkerEvent::Toast {
                                ok: true,
                                message: msg,
                            },
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Disconnect(addr) => {
                        let ev = match adb_disconnect(Some(&addr)) {
                            Ok(msg) => WorkerEvent::Toast {
                                ok: true,
                                message: msg,
                            },
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::EnableWireless(serial) => {
                        let ev = match enable_wireless_adb(&serial, 5555) {
                            Ok(target) => WorkerEvent::Toast {
                                ok: true,
                                message: format!(
                                    "Wireless ADB ready at {target} — you can unplug USB"
                                ),
                            },
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                        emit_refresh(&evt_tx);
                    }
                    WorkerCmd::Screenshot(serial) => {
                        let ev = match capture_screenshot(&serial, None) {
                            Ok(path) => {
                                let fname = path
                                    .file_name()
                                    .map(|f| f.to_string_lossy().to_string())
                                    .unwrap_or_else(|| path.display().to_string());
                                WorkerEvent::Toast {
                                    ok: true,
                                    message: format!("Screenshot saved: {fname}"),
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::BroadcastKey { serials, keycode } => {
                        let ev = match broadcast_keyevent(&serials, &keycode) {
                            Ok(results) => {
                                let ok_cnt = results.iter().filter(|r| r.ok).count();
                                WorkerEvent::Toast {
                                    ok: ok_cnt == results.len(),
                                    message: format!(
                                        "Sent {keycode} to {ok_cnt}/{} device(s)",
                                        results.len()
                                    ),
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::BroadcastScroll { serials, direction } => {
                        let ev = match broadcast_scroll(&serials, &direction, false) {
                            Ok(results) => {
                                let ok_cnt = results.iter().filter(|r| r.ok).count();
                                WorkerEvent::Toast {
                                    ok: ok_cnt == results.len(),
                                    message: format!(
                                        "Scrolled {direction} on {ok_cnt}/{} device(s)",
                                        results.len()
                                    ),
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::BroadcastClickText { serials, query } => {
                        let ev = match broadcast_click_text(&serials, &query, false, adb_mirror::ocr::OcrMode::Auto) {
                            Ok(results) => {
                                let ok_cnt = results.iter().filter(|r| r.ok).count();
                                let detail = results
                                    .iter()
                                    .filter(|r| !r.ok)
                                    .map(|r| format!("{}: {}", r.serial, r.message))
                                    .collect::<Vec<_>>()
                                    .join("; ");
                                let msg = if detail.is_empty() {
                                    format!(
                                        "Tapped '{query}' on {ok_cnt}/{} device(s)",
                                        results.len()
                                    )
                                } else {
                                    format!(
                                        "Tapped '{query}' on {ok_cnt}/{} ({detail})",
                                        results.len()
                                    )
                                };
                                WorkerEvent::Toast {
                                    ok: ok_cnt > 0,
                                    message: msg,
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::BroadcastUnlock(serials) => {
                        let ev = match broadcast_unlock(&serials, None) {
                            Ok(results) => {
                                let ok_cnt = results.iter().filter(|r| r.ok).count();
                                let detail = results
                                    .iter()
                                    .map(|r| format!("{}: {}", r.serial, r.message))
                                    .collect::<Vec<_>>()
                                    .join(" | ");
                                WorkerEvent::Toast {
                                    ok: ok_cnt == results.len(),
                                    message: format!("Unlock {ok_cnt}/{}: {detail}", results.len()),
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::BatchInstallApk { serials, path } => {
                        let ev = match broadcast_install_apk(&serials, &path) {
                            Ok(results) => {
                                let ok_cnt = results.iter().filter(|r| r.ok).count();
                                WorkerEvent::Toast {
                                    ok: ok_cnt == results.len(),
                                    message: format!(
                                        "APK installed on {ok_cnt}/{} device(s){}",
                                        results.len(),
                                        first_failure(&results, adb_mirror::explain_install_error)
                                    ),
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::BatchPushFile { serials, path } => {
                        let ev = match broadcast_push_file(&serials, &path, "/sdcard/Download/") {
                            Ok(results) => {
                                let ok_cnt = results.iter().filter(|r| r.ok).count();
                                WorkerEvent::Toast {
                                    ok: ok_cnt == results.len(),
                                    message: format!(
                                        "Pushed file to /sdcard/Download/ on {ok_cnt}/{} device(s){}",
                                        results.len(),
                                        first_failure(&results, adb_mirror::explain_push_error)
                                    ),
                                }
                            }
                            Err(e) => WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = evt_tx.send(ev);
                    }
                    WorkerCmd::LoadPackages(serial) => match list_device_packages(&serial) {
                        Ok(pkgs) => {
                            let count = pkgs.len();
                            let _ = evt_tx.send(WorkerEvent::PackagesLoaded(pkgs));
                            let _ = evt_tx.send(WorkerEvent::Toast {
                                ok: true,
                                message: format!("Loaded {count} installed app packages"),
                            });
                        }
                        Err(e) => {
                            let _ = evt_tx.send(WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            });
                        }
                    },
                    WorkerCmd::DetectOpenApp {
                        serials,
                        auto_idx,
                        step_idx,
                    } => match detect_any_open_app(&serials) {
                        Ok((serial, package)) => {
                            let _ = evt_tx.send(WorkerEvent::OpenAppDetected {
                                auto_idx,
                                step_idx,
                                package: package.clone(),
                            });
                            let _ = evt_tx.send(WorkerEvent::Toast {
                                ok: true,
                                message: format!("Detected open app '{package}' from {serial}"),
                            });
                        }
                        Err(e) => {
                            let _ = evt_tx.send(WorkerEvent::Toast {
                                ok: false,
                                message: e,
                            });
                        }
                    },
                };
                // A panic in one command is logged and shown; the worker carries on.
                let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(handle));
                if let Err(payload) = handled {
                    let msg =
                        adb_mirror::applog::caught_panic("the background worker", payload.as_ref());
                    let _ = evt_tx.send(WorkerEvent::Toast {
                        ok: false,
                        message: diagnostics::panic_toast(&msg),
                    });
                }
                if !repaint {
                    continue;
                }
                ctx.request_repaint();
            }
        });

        let options = load_config();
        let automations = load_automations();
        // Encrypt custom Unlock PINs that an older version saved in plain text.
        if adb_mirror::automation::has_plaintext_pins(&automations) {
            let _ = adb_mirror::automation::save_automations(&automations);
        }
        // Before the warnings are collected, so a set-aside keymaps.json shows on this start.
        let keymaps = load_keymaps();
        let unmovable_data_files: Vec<String> = adb_mirror::take_data_warnings()
            .into_iter()
            .filter(|w| w.kept_as.is_none())
            .map(|w| w.message)
            .collect();
        let set_aside_files: Vec<String> = adb_mirror::set_aside_data_files()
            .into_iter()
            .filter(|n| !options.dismissed_set_aside.contains(n))
            .collect();
        let mut schedule_last_run = HashMap::new();
        for a in &automations {
            if a.schedule_mins > 0 {
                schedule_last_run.insert(a.id.clone(), Instant::now());
            }
        }
        let _ = cmd_tx.send(WorkerCmd::Refresh);
        let pause = agent_pause_state();

        Self {
            cmd_tx,
            refresh_pending,
            evt_tx,
            evt_rx,
            page: Page::Devices,
            theme_choice,
            selected: HashSet::new(),
            search: String::new(),
            focus_search: false,
            show_add_device: false,
            add_tab: devices::AddTab::Usb,
            onboarding: onboarding::Onboarding::new(onboarding::should_start(onboarded, &options)),
            onboarded,
            agents_ui: agents_page::AgentsUi::new(&cc.egui_ctx),
            sync_ctrl: SyncController::new(),
            sync_excluded: HashSet::new(),
            wanted_mirrors: HashSet::new(),
            reconnect_state: HashMap::new(),
            mirror_failures: HashMap::new(),
            start_requested: HashMap::new(),
            mirror_logs: None,
            devices: Vec::new(),
            last_error: None,
            toast: None,
            options,
            wifi_input: String::new(),
            tap_text_input: String::new(),
            pair_addr_input: String::new(),
            pair_code_input: String::new(),
            editing_serial: None,
            editing_name: String::new(),
            editing_note_serial: None,
            editing_note_text: String::new(),
            revealed_notes: HashSet::new(),
            agent_paused: pause.is_paused(),
            agent_pause_unreadable: pause == AgentPause::Unreadable,
            set_aside_files,
            unmovable_data_files,
            automations,
            automations_dirty: None,
            selected_auto_idx: 0,
            installed_packages: Vec::new(),
            auto_running: false,
            auto_cancel: Arc::new(AtomicBool::new(false)),
            auto_active_step: None,
            auto_run_logs: automations::RunLogs::default(),
            schedule_last_run,
            history_ui: Default::default(),
            show_import_box: false,
            auto_history: Default::default(),
            import_json_text: String::new(),
            last_poll: Instant::now(),
            auto_mirrored_once: false,
            adb_ready: find_adb().is_some(),
            scrcpy_ready: find_scrcpy().is_some(),
            scrcpy_version: None,
            adb_version: None,
            keymaps,
            picking_key: false,
            renaming_profile: None,
            pictures: adb_mirror::imagematch::list_pictures(),
            picture_cap: None,
            pictures_mgr: None,
            picture_import: None,
            backup_ui: backup_ui::BackupUi::default(),
            previews: HashMap::new(),
            preview_last: HashMap::new(),
            preview_busy: false,
            preview_tx,
            preview_rx,
        }
    }

    fn send(&mut self, cmd: WorkerCmd) {
        match &cmd {
            WorkerCmd::Start { serial, .. } => {
                self.wanted_mirrors.insert(serial.clone());
                self.reconnect_state.remove(serial);
                self.mirror_failures.remove(serial);
                self.start_requested.insert(serial.clone(), SystemTime::now());
            }
            WorkerCmd::StartAll { .. } => {
                for d in &self.devices {
                    if d.online {
                        self.wanted_mirrors.insert(d.serial.clone());
                        self.reconnect_state.remove(&d.serial);
                        self.mirror_failures.remove(&d.serial);
                        self.start_requested.insert(d.serial.clone(), SystemTime::now());
                    }
                }
            }
            WorkerCmd::Stop(serial) => {
                self.wanted_mirrors.remove(serial);
                self.reconnect_state.remove(serial);
            }
            WorkerCmd::StopAll => {
                self.wanted_mirrors.clear();
                self.reconnect_state.clear();
            }
            // One is already waiting and will run after this point anyway.
            WorkerCmd::Refresh if self.refresh_pending.swap(true, Ordering::Relaxed) => return,
            _ => {}
        }
        let _ = self.cmd_tx.send(cmd);
    }

    fn persist_options(&mut self) {
        if let Err(e) = save_config(&self.options) {
            self.set_toast(false, format!("Couldn't save settings: {e}"));
        }
    }

    fn set_toast(&mut self, ok: bool, message: impl Into<String>) {
        let message = message.into();
        // Errors go to the app log (quoted text left out), once per message in a row.
        if !ok && self.toast.as_ref().is_none_or(|t| t.message != message) {
            adb_mirror::applog::shown_error(&message);
        }
        self.toast = Some(Toast {
            ok,
            message,
            created: Instant::now(),
            action: None,
            update: None,
        });
    }

    fn push_sync_targets(&self) {
        // What the mirror window shows: the second screen's size when it shows one.
        fn mirrored_size(d: &DeviceInfo) -> (u32, u32) {
            d.second_screen
                .map(|s| s.size())
                .or(d.screen_size)
                .unwrap_or((1080, 2340))
        }
        let targets: Vec<SyncTarget> = self
            .devices
            .iter()
            .filter(|d| d.online && d.mirroring && !self.sync_excluded.contains(&d.serial))
            .filter_map(|d| {
                let pid = d.mirror_pid?;
                let (w, h) = mirrored_size(d);
                Some(SyncTarget {
                    serial: d.serial.clone(),
                    pid,
                    width: w,
                    height: h,
                    display: d.second_screen.map(|s| s.id),
                })
            })
            .collect();
        self.sync_ctrl.update_targets(targets);
        let windows: Vec<SyncTarget> = self
            .devices
            .iter()
            .filter(|d| d.online && d.mirroring)
            .filter_map(|d| {
                let (w, h) = mirrored_size(d);
                Some(SyncTarget {
                    serial: d.serial.clone(),
                    pid: d.mirror_pid?,
                    width: w,
                    height: h,
                    display: d.second_screen.map(|s| s.id),
                })
            })
            .collect();
        self.sync_ctrl.update_windows(windows);
    }

    /// Mirrored phones as the all-phones window shows them.
    fn grid_phones(&self) -> Vec<GridPhone> {
        let group = self.sync_ctrl.is_enabled();
        self.devices
            .iter()
            .filter(|d| d.online && d.mirroring)
            .filter_map(|d| {
                Some(GridPhone {
                    serial: d.serial.clone(),
                    pid: d.mirror_pid?,
                    name: d.display_name(),
                    battery: d.battery_level,
                    charging: d.battery_charging,
                    in_group: group && !self.sync_excluded.contains(&d.serial),
                })
            })
            .collect()
    }

    /// Opens the all-phones window with every mirrored phone, or closes it (each phone back
    /// in its own window).
    pub(crate) fn toggle_one_window(&mut self) {
        if gridview::is_open() {
            gridview::close();
        } else if let Err(e) = gridview::open(self.grid_phones()) {
            self.set_toast(false, e);
        }
    }

    /// Saves the game keys and hands the selected profile to the keyboard hook.
    fn keymaps_changed(&mut self) {
        self.keymaps.ensure_profile();
        if let Err(e) = save_keymaps(&self.keymaps) {
            self.set_toast(false, format!("Couldn't save game keys: {e}"));
        }
        self.sync_ctrl.set_game_keys(
            self.sync_ctrl.game_keys_on(),
            &self.keymaps.active_profile(),
        );
    }

    fn synced_online_serials(&self) -> Vec<String> {
        self.devices
            .iter()
            .filter(|d| d.online && !self.sync_excluded.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect()
    }

    fn poll_events(&mut self) {
        for warning in self.sync_ctrl.take_warnings() {
            self.set_toast(false, warning);
        }
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::Devices {
                    devices,
                    saved_wifi_hosts,
                    device_aliases,
                    device_notes,
                    h264_phones,
                    plain_keyboard_phones,
                    adb_ready,
                    scrcpy_ready,
                    scrcpy_version,
                    adb_version,
                } => {
                    // The command line or an agent may have switched a phone to H.264, or
                    // a device to normal typing.
                    for serial in h264_phones {
                        if !self.options.h264_phones.contains(&serial) {
                            self.options.h264_phones.push(serial);
                        }
                    }
                    for serial in plain_keyboard_phones {
                        if !self.options.plain_keyboard_phones.contains(&serial) {
                            self.options.plain_keyboard_phones.push(serial);
                        }
                    }
                    self.scrcpy_version = scrcpy_version;
                    self.adb_version = adb_version;
                    self.options.saved_wifi_hosts = saved_wifi_hosts;
                    if self.editing_serial.is_none() {
                        self.options.device_aliases = device_aliases;
                    }
                    if self.editing_note_serial.is_none() {
                        self.options.device_notes = device_notes;
                    }
                    self.adb_ready = adb_ready;
                    self.scrcpy_ready = scrcpy_ready;
                    match devices {
                        Ok(list) => {
                            self.last_error = None;
                            // Track any sessions already active (e.g. started via CLI or previous run)
                            for d in &list {
                                if d.mirroring {
                                    self.wanted_mirrors.insert(d.serial.clone());
                                    // Reset retry count once stably mirrored for >6s
                                    if let Some((last_t, _)) = self.reconnect_state.get(&d.serial) {
                                        if last_t.elapsed() >= Duration::from_secs(6) {
                                            self.reconnect_state.remove(&d.serial);
                                        }
                                    }
                                }
                            }
                            // A phone started mirroring: with "All phones in one window"
                            // on, show it there.
                            let started = list.iter().any(|d| {
                                d.mirroring
                                    && !self.devices.iter().any(|o| o.serial == d.serial && o.mirroring)
                            });
                            self.devices = list;
                            self.push_sync_targets();
                            if started && self.options.one_window && !gridview::is_open() {
                                if let Err(e) = gridview::open(self.grid_phones()) {
                                    self.set_toast(false, e);
                                }
                            }

                            // A wanted mirror that is gone: read why from its scrcpy log.
                            // A real drop (e.g. Xiaomi HyperOS lockscreen unlock reset) is
                            // reopened automatically, up to 3 times; a failure that the same
                            // settings would repeat (no H.265, camera busy...) is shown with
                            // its fix instead. Manual window closes (X) stay closed.
                            let mut to_reconnect: Vec<(String, String, u8)> = Vec::new();
                            let mut drop_wanted: Vec<String> = Vec::new();
                            let mut failed: Vec<(
                                String,
                                String,
                                adb_mirror::mirrorlog::MirrorFailure,
                            )> = Vec::new();
                            for d in &self.devices {
                                if !(d.online
                                    && !d.mirroring
                                    && self.wanted_mirrors.contains(&d.serial))
                                {
                                    continue;
                                }
                                // The start asked for hasn't written its log yet.
                                let written =
                                    std::fs::metadata(adb_mirror::log_path_for_serial(&d.serial))
                                        .and_then(|m| m.modified())
                                        .ok();
                                if let (Some(asked), Some(written)) =
                                    (self.start_requested.get(&d.serial), written)
                                {
                                    if written < *asked {
                                        continue;
                                    }
                                }
                                match last_mirror_failure(&d.serial) {
                                    // User closed the scrcpy window manually with X
                                    None => drop_wanted.push(d.serial.clone()),
                                    Some(f) if f.retry_helps() && self.options.auto_reconnect => {
                                        let (cooled_down, attempts) = self
                                            .reconnect_state
                                            .get(&d.serial)
                                            .map(|(t, c)| {
                                                (t.elapsed() >= Duration::from_secs(4), *c)
                                            })
                                            .unwrap_or((true, 0));
                                        if attempts >= 3 {
                                            failed.push((d.serial.clone(), d.display_name(), f));
                                        } else if cooled_down {
                                            to_reconnect.push((
                                                d.serial.clone(),
                                                d.display_name(),
                                                attempts + 1,
                                            ));
                                        }
                                    }
                                    Some(f) => failed.push((d.serial.clone(), d.display_name(), f)),
                                }
                            }
                            for s in drop_wanted {
                                self.wanted_mirrors.remove(&s);
                                self.reconnect_state.remove(&s);
                            }
                            for (serial, label, failure) in failed {
                                self.mirror_failed(serial, label, failure);
                            }
                            for (serial, label, attempt) in to_reconnect {
                                self.reconnect_state
                                    .insert(serial.clone(), (Instant::now(), attempt));
                                self.start_requested.insert(serial.clone(), SystemTime::now());
                                self.set_toast(
                                    true,
                                    format!("Auto-reconnecting {label} (attempt {attempt}/3)..."),
                                );
                                let opts = self.options.clone();
                                let _ = self.cmd_tx.send(WorkerCmd::Reconnect {
                                    serial,
                                    label,
                                    opts,
                                });
                            }

                            if self.options.auto_mirror_on_launch && !self.auto_mirrored_once {
                                self.auto_mirrored_once = true;
                                let has_unmirrored_online =
                                    self.devices.iter().any(|d| d.online && !d.mirroring);
                                if has_unmirrored_online {
                                    let opts = self.options.clone();
                                    self.send(WorkerCmd::StartAll { opts, force: false });
                                }
                            }
                        }
                        Err(err) => {
                            self.last_error = Some(err);
                        }
                    }
                }
                WorkerEvent::Toast { ok, message } => {
                    self.set_toast(ok, message);
                }
                WorkerEvent::MirrorFailed {
                    serial,
                    label,
                    failure,
                } => {
                    self.mirror_failed(serial, label, failure);
                }
                WorkerEvent::PackagesLoaded(pkgs) => {
                    self.installed_packages = pkgs;
                }
                WorkerEvent::OpenAppDetected {
                    auto_idx,
                    step_idx,
                    package,
                } => {
                    if let Some(auto) = self.automations.get_mut(auto_idx) {
                        if let Some(AutomationStep::LaunchApp { package: slot }) =
                            auto.steps.get_mut(step_idx).map(|s| &mut s.action)
                        {
                            *slot = package;
                            self.persist_automations();
                        }
                    }
                }
                WorkerEvent::AutomationProgress {
                    loop_index,
                    step_index,
                    summary,
                    completed_report,
                } => {
                    self.auto_active_step = Some((loop_index, step_index, summary));
                    if let Some(rep) = completed_report {
                        self.auto_run_logs.push(rep);
                    }
                }
                WorkerEvent::AutomationFinished {
                    name,
                    cancelled,
                    steps_executed,
                    failed_steps,
                } => {
                    self.auto_running = false;
                    self.auto_active_step = None;
                    let msg = if cancelled {
                        format!("Stopped '{name}' after {steps_executed} step(s)")
                    } else if failed_steps > 0 {
                        format!("Finished '{name}' with {failed_steps} failed step(s). See Last run below the steps.")
                    } else {
                        format!("Completed '{name}' ({steps_executed} step(s))")
                    };
                    self.set_toast(!cancelled && failed_steps == 0, msg);
                }
                WorkerEvent::McpTest(result) => {
                    self.agents_ui.test = agents_page::TestState::Done(result);
                }
                WorkerEvent::ApkChosen { serials, path } => {
                    let name = path
                        .file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.set_toast(
                        true,
                        format!("Installing {name} on {} phone(s)…", serials.len()),
                    );
                    self.send(WorkerCmd::BatchInstallApk { serials, path });
                }
            }
        }
    }

    /// Saves every automation now (this also saves any edit still waiting).
    fn persist_automations(&mut self) {
        self.automations_dirty = None;
        if let Err(e) = save_automations(&self.automations) {
            self.set_toast(false, format!("Couldn't save automations: {e}"));
        }
    }

    /// Saves an edit still waiting, if any.
    fn flush_automations(&mut self) {
        if self.automations_dirty.is_some() {
            self.persist_automations();
        }
    }

    /// Editor changes are saved once the edit ends, not on every keystroke or drag
    /// frame: when no field has the keyboard and nothing is being dragged, or
    /// `AUTOMATION_SAVE_DELAY` after the last change, whichever comes first.
    fn save_automations_when_idle(&mut self, ctx: &egui::Context) {
        let Some(changed) = self.automations_dirty else {
            return;
        };
        let editing = ctx.wants_keyboard_input() || ctx.is_using_pointer();
        let waited = changed.elapsed();
        if !editing || waited >= AUTOMATION_SAVE_DELAY {
            self.persist_automations();
        } else {
            ctx.request_repaint_after(AUTOMATION_SAVE_DELAY - waited);
        }
    }

    fn selected_automation_targets(&self) -> Vec<String> {
        let excluded = self
            .automations
            .get(self.selected_auto_idx)
            .map(|a| a.excluded_serials.as_slice())
            .unwrap_or(&[]);
        self.devices
            .iter()
            .filter(|d| d.online && !excluded.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect()
    }

    fn start_selected_automation(&mut self, ctx: &egui::Context) {
        self.start_automation_part(ctx, None);
    }

    /// Runs the selected automation, or with `part` only those steps, once ("Run this step",
    /// "Run from here" in the editor).
    fn start_automation_part(&mut self, ctx: &egui::Context, part: Option<std::ops::Range<usize>>) {
        if self.auto_running {
            return;
        }
        self.flush_automations();
        // "Run again" and the schedule say who starts the run, and "Run again" on which phones.
        let trigger = self.history_ui.next_trigger.take().unwrap_or_default();
        let serials = self
            .history_ui
            .next_serials
            .take()
            .unwrap_or_else(|| self.selected_automation_targets());
        if serials.is_empty() {
            self.set_toast(
                false,
                "Select at least one online device in 'Run On' first.",
            );
            return;
        }
        let Some(auto) = self.automations.get(self.selected_auto_idx).cloned() else {
            return;
        };
        if auto.steps.is_empty() {
            self.set_toast(false, "Add at least one step (or Record actions) first.");
            return;
        }
        let problems = match &part {
            Some(part) => adb_mirror::automation::part_problems(&auto, part.clone()),
            None => adb_mirror::automation::problems(&auto),
        };
        if let Some(problem) = problems.into_iter().next() {
            self.set_toast(false, format!("Can't run '{}' yet. {problem}", auto.name.trim()));
            return;
        }

        self.auto_running = true;
        self.auto_run_logs.start(&auto.id);
        self.auto_active_step = None;
        self.auto_cancel = Arc::new(AtomicBool::new(false));

        let cancel = self.auto_cancel.clone();
        let evt_tx = self.evt_tx.clone();
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            // A panic during the run still ends it in the app, with an error toast.
            let _guard = diagnostics::RunPanicGuard::new(&evt_tx, &ctx_clone, &auto.name);
            // A part run ("Run this step", "Run from here") runs once.
            let mut recorder = adb_mirror::history::Recorder::start(
                &auto,
                &serials,
                part.as_ref().map(|_| 1),
                trigger,
                "",
            );
            let progress =
                |loop_i: u32, step_i: usize, summary: &str, done: Option<&StepExecutionReport>| {
                    if done.is_some() {
                        recorder.step_done();
                    }
                    let _ = evt_tx.send(WorkerEvent::AutomationProgress {
                        loop_index: loop_i,
                        step_index: step_i,
                        summary: summary.to_string(),
                        completed_report: done.cloned(),
                    });
                    ctx_clone.request_repaint();
                };
            let report = match part {
                Some(part) => run_automation_part(&auto, &serials, part, &cancel, progress),
                None => run_automation(&auto, &serials, None, &cancel, progress),
            };
            recorder.finish(&report, None);
            adb_mirror::applog::info(&format!(
                "Automation '{}' finished: {} step(s) run, {} failed{}",
                report.automation_name,
                report.steps_executed,
                report.logs.iter().filter(|l| !l.ok).count(),
                if report.cancelled {
                    ", stopped by the user"
                } else {
                    ""
                }
            ));
            let _ = evt_tx.send(WorkerEvent::AutomationFinished {
                failed_steps: report.logs.iter().filter(|l| !l.ok).count(),
                name: report.automation_name,
                cancelled: report.cancelled,
                steps_executed: report.steps_executed,
            });
            ctx_clone.request_repaint();
        });
    }
}

impl MirrorApp {
    fn refresh_agent_pause(&mut self) {
        let pause = agent_pause_state();
        self.agent_paused = pause.is_paused();
        self.agent_pause_unreadable = pause == AgentPause::Unreadable;
    }
}

impl eframe::App for MirrorApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // egui sizes its glyph atlas to the GPU's largest texture side (often
        // 16384 px), so every new glyph row costs 16384 * height * 4 bytes in
        // RAM plus the driver's copy. 2048 px is plenty for this UI.
        raw_input.max_texture_side = Some(raw_input.max_texture_side.unwrap_or(2048).min(2048));
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.agents_ui.frame_start(ctx);
        self.poll_events();
        if gridview::is_open() {
            // Names, battery and Group Control in its labels; cheap when nothing changed.
            gridview::update(self.grid_phones());
        }
        self.diagnostics_frame(ctx);
        self.picture_capture_window(ctx);
        self.pictures_manager_window(ctx);
        self.backup_window(ctx);

        // Live Macro Recorder: append newly recorded actions from mirrored phone windows in real time
        if self.sync_ctrl.is_recording() {
            let new_steps = self.sync_ctrl.drain_recorded_steps();
            if !new_steps.is_empty() {
                if let Some(auto) = self.automations.get_mut(self.selected_auto_idx) {
                    auto.steps.extend(new_steps.into_iter().map(Step::from));
                }
                self.persist_automations();
            }
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        // Choosing a new game key: the hook reports the clicked spot and pressed key.
        if self.picking_key {
            if let Some(bind) = self.sync_ctrl.take_picked_key() {
                self.picking_key = false;
                let label = bind.label.clone();
                self.keymaps.set_bind(bind);
                self.keymaps_changed();
                self.set_toast(true, format!("{label} now taps that spot."));
            } else if self.sync_ctrl.key_pick_waiting_for_click().is_none() {
                // Esc pressed while choosing.
                self.picking_key = false;
                self.sync_ctrl.cancel_key_pick();
            }
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        if self.last_poll.elapsed() >= Duration::from_secs(2) {
            self.last_poll = Instant::now();
            self.refresh_agent_pause();
            self.agents_ui.refresh();
            self.send(WorkerCmd::Refresh);
        }

        // Drag-and-drop: .apk installs, any other file goes to the phone's Downloads.
        // Targets the selected phones, or every online phone when none is selected.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            let mut targets = self.selected_online();
            if targets.is_empty() {
                targets = self
                    .devices
                    .iter()
                    .filter(|d| d.online)
                    .map(|d| d.serial.clone())
                    .collect();
            }
            if targets.is_empty() {
                self.set_toast(false, "Connect a phone before dropping files.");
            } else {
                for path in dropped {
                    let is_apk = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("apk"))
                        .unwrap_or(false);
                    if is_apk {
                        self.set_toast(
                            true,
                            format!("Installing the app on {} phone(s)…", targets.len()),
                        );
                        self.send(WorkerCmd::BatchInstallApk {
                            serials: targets.clone(),
                            path,
                        });
                    } else {
                        self.set_toast(
                            true,
                            format!("Sending the file to {} phone(s)…", targets.len()),
                        );
                        self.send(WorkerCmd::BatchPushFile {
                            serials: targets.clone(),
                            path,
                        });
                    }
                }
            }
        }

        // Interval scheduler for scheduled automations (runs while the app is open)
        if !self.auto_running && !self.sync_ctrl.is_recording() {
            let due_idx = self.automations.iter().enumerate().find_map(|(idx, a)| {
                if a.schedule_mins == 0 || a.steps.is_empty() {
                    return None;
                }
                let interval = Duration::from_secs(a.schedule_mins as u64 * 60);
                let elapsed_ok = self
                    .schedule_last_run
                    .get(&a.id)
                    .map(|t| t.elapsed() >= interval)
                    .unwrap_or(false);
                if elapsed_ok {
                    Some(idx)
                } else {
                    None
                }
            });
            if let Some(idx) = due_idx {
                let id = self.automations[idx].id.clone();
                self.schedule_last_run.insert(id, Instant::now());
                self.selected_auto_idx = idx;
                self.history_ui.next_trigger = Some(adb_mirror::history::StartedBy::Schedule);
                self.start_selected_automation(ctx);
                self.history_ui.next_trigger = None;
            }
        }

        ctx.request_repaint_after(Duration::from_millis(600));

        if let Some(ref t) = self.toast {
            if t.ok && t.update.is_none() && t.created.elapsed() >= Duration::from_secs(6) {
                self.toast = None;
            }
        }

        // Ctrl+K: jump to the device search.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
            self.page = Page::Devices;
            self.focus_search = true;
        }

        theme::begin_frame(ctx);
        theme::sync_title_bar(frame, theme::is_dark());
        let p = theme::pal(ctx);
        self.rail(ctx, &p);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg))
            .show(ctx, |ui| match self.page {
                Page::Devices if self.onboarding.active => self.first_run_page(ui, ctx),
                Page::Devices => self.devices_page(ui, ctx),
                Page::Group => self.group_page(ui),
                Page::Automations => {
                    let mut show_history = self.history_ui.open;
                    shell::top_bar(ui, &p, "Automations", |ui| {
                        history::view_switch(ui, &p, &mut show_history);
                    });
                    if show_history != self.history_ui.open {
                        if show_history {
                            self.history_ui.open = true;
                        } else {
                            self.history_ui.close();
                        }
                    }
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::NONE
                                .fill(p.bg)
                                .inner_margin(egui::Margin::symmetric(20, 16)),
                        )
                        .show_inside(ui, |ui| {
                            if self.history_ui.open {
                                self.render_run_history(ui, ctx);
                            } else {
                                self.render_automations_tab(ui, ctx);
                            }
                        });
                }
                Page::Agents => self.agents_page(ui),
                Page::Settings => self.settings_page(ui),
            });
        // Leaving the Automations page frees what the History view holds.
        if self.page != Page::Automations && self.history_ui.open {
            self.history_ui.close();
        }
        self.add_device_dialog(ctx);
        self.approvals_frame(ctx);
        self.toasts(ctx, &p);
        self.save_automations_when_idle(ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(THEME_KEY, self.theme_choice.key().to_string());
        if self.onboarded {
            storage.set_string(onboarding::ONBOARDED_KEY, "1".to_string());
        }
        self.flush_automations();
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Give docked phones their own windows back first: closing the all-phones window with
        // them inside would end their mirrors.
        gridview::close();
        self.flush_automations();
        // Close fast input (adb child, forward, monkey on the phone) so nothing can use it
        // after MirrorPilot is gone.
        adb_mirror::sync::shutdown();
    }
}

/// True while the window is in front and not minimized. Only then do the "waiting for a
/// phone" rings redraw 20 times a second; otherwise the 600 ms heartbeat redraws them.
fn animating(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.focused && i.viewport().minimized != Some(true))
}

/// `". <phone>: <why>"` for the first phone that failed, in plain words, or `""` when none did.
fn first_failure(results: &[adb_mirror::BroadcastResult], explain: fn(&str) -> String) -> String {
    let mut failed = results.iter().filter(|r| !r.ok);
    let Some(first) = failed.next() else {
        return String::new();
    };
    let more = failed.count();
    let also = if more > 0 {
        format!(" Also failed on {more} more.")
    } else {
        String::new()
    };
    format!(". {}: {}{also}", first.serial, explain(&first.message))
}

fn badge(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let bg = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(5, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(10.5)
                    .strong()
                    .color(theme::badge_text(color)),
            );
        });
}

/// Window/taskbar icon, rasterized from the brand mark at startup (same code as the
/// `.exe` icon embedded by `build.rs`).
fn make_app_icon() -> egui::IconData {
    const SIZE: u32 = 64;
    egui::IconData {
        rgba: mark_raster::rasterize(SIZE),
        width: SIZE,
        height: SIZE,
    }
}

fn main() -> eframe::Result<()> {
    adb_mirror::applog::install_panic_hook(brand::GUI_NAME);
    // Restarted by Update now: let the old window close first (only one may run).
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = adb_mirror::updates::after_update_pid(&args) {
        adb_mirror::updates::wait_for_exit(pid, 20_000);
    }
    if !acquire_single_instance_or_focus() {
        return Ok(());
    }
    // Record "agents paused" for a brand-new profile before anything else writes state.
    let _ = agent_pause_state();
    diagnostics::clean_up_after_update();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(brand::PRODUCT_NAME)
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([640.0, 480.0])
            .with_icon(make_app_icon()),
        ..Default::default()
    };

    // The app id names eframe's storage folder (%APPDATA%\ADB Mirror) that holds window
    // size and the theme choice. It keeps the legacy name so both launchers share it.
    let result = eframe::run_native(
        brand::legacy::PRODUCT_NAME,
        options,
        Box::new(|cc| Ok(Box::new(MirrorApp::new(cc)))),
    );
    // Also on paths that skip `on_exit` (for example, the window failed to start).
    gridview::close();
    adb_mirror::sync::shutdown();
    result
}

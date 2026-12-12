//! Mirror failures in the app: the reason on the phone card and in a toast, with the fix
//! (Try H.264, Show screen instead, Update scrcpy) and Open log, and the last scrcpy logs
//! in Settings › Diagnostics. Nothing here runs until a mirror fails or a button is pressed.

use super::{MirrorApp, WorkerCmd};
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn, Kind};
use adb_mirror::mirrorlog::{self, FailureCode, FailureFix, MirrorFailure};
use adb_mirror::{DeviceInfo, VideoSource};
use eframe::egui;
use std::path::{Path, PathBuf};

/// The buttons a failure toast shows.
pub(super) struct ToastAction {
    pub serial: String,
    pub label: String,
    pub fix: Option<FailureFix>,
}

/// What a click on a failure note or toast asks for.
pub(super) enum FailureClick {
    Fix(String, String, FailureFix),
    OpenLog(String),
    Dismiss(String),
}

pub(super) fn fix_label(fix: FailureFix) -> &'static str {
    match fix {
        FailureFix::UseH264 => "Try H.264",
        FailureFix::ShowScreen => "Show screen instead",
        FailureFix::UpdateScrcpy => "Update scrcpy",
        FailureFix::PlainKeyboard => "Type normally",
    }
}

fn fix_tip(fix: FailureFix) -> &'static str {
    match fix {
        FailureFix::UseH264 => "Mirror this phone with H.264 from now on (other phones keep H.265)",
        FailureFix::ShowScreen => "Mirror the phone screen this time (Settings stay as they are)",
        FailureFix::UpdateScrcpy => "Opens a window that updates scrcpy with WinGet",
        FailureFix::PlainKeyboard => {
            "Mirror this device without the virtual keyboard from now on (other phones keep it)"
        }
    }
}

/// One phone's logs for Settings › Diagnostics.
pub(super) struct LogEntry {
    name: String,
    reason: Option<String>,
    latest: PathBuf,
    latest_tail: String,
    previous: Option<PathBuf>,
}

/// The last `lines` lines of a log (at most its last 16 KB are read).
fn tail(path: &Path, lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(16 * 1024)));
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// The phones' mirror logs in the logs folder, newest first.
fn load_logs(devices: &[DeviceInfo]) -> Vec<LogEntry> {
    let dir = adb_mirror::logs_dir();
    let mut found: Vec<(std::time::SystemTime, LogEntry)> = Vec::new();
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    for entry in read.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if !name.ends_with(".log")
            || name.ends_with(".prev.log")
            || name == adb_mirror::applog::APP_LOG_NAME
            || name.starts_with("crash-")
        {
            continue;
        }
        let shown = devices
            .iter()
            .find(|d| adb_mirror::log_path_for_serial(&d.serial) == path)
            .map(|d| d.display_name())
            .unwrap_or_else(|| name.trim_end_matches(".log").to_string());
        let previous = Some(mirrorlog::previous_log_path(&path)).filter(|p| p.is_file());
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        found.push((
            modified,
            LogEntry {
                name: shown,
                reason: mirrorlog::classify_file(&path).map(|f| f.message),
                latest_tail: tail(&path, 40),
                latest: path,
                previous,
            },
        ));
    }
    found.sort_by_key(|e| std::cmp::Reverse(e.0));
    found.into_iter().map(|(_, e)| e).collect()
}

impl MirrorApp {
    /// A mirror failed with a reason: switch the phone to H.264 by itself when that's the
    /// fix and Settings allow it, otherwise show the reason with its buttons.
    pub(super) fn mirror_failed(&mut self, serial: String, label: String, failure: MirrorFailure) {
        self.wanted_mirrors.remove(&serial);
        self.reconnect_state.remove(&serial);
        if failure.error_code == FailureCode::H265Unsupported
            && self.options.h265_fallback
            && !self.options.h264_phones.contains(&serial)
        {
            self.use_h264(&serial);
            self.set_toast(
                true,
                format!("{label} can't do H.265, so it now uses H.264."),
            );
            let opts = self.options.clone();
            self.send(WorkerCmd::Start {
                serial,
                label,
                opts,
            });
            return;
        }
        // Typing the normal way always works, so switch by itself (no setting needed).
        if failure.fix == Some(FailureFix::PlainKeyboard)
            && !self.options.plain_keyboard_phones.contains(&serial)
        {
            self.use_plain_keyboard(&serial);
            self.set_toast(
                true,
                format!(
                    "{label} can't use the PC-keyboard typing mode, so it now types the normal way."
                ),
            );
            let opts = self.options.clone();
            self.send(WorkerCmd::Start {
                serial,
                label,
                opts,
            });
            return;
        }
        let message = format!("{label}: {}", failure.message);
        self.set_toast(false, message);
        if let Some(t) = self.toast.as_mut() {
            t.action = Some(ToastAction {
                serial: serial.clone(),
                label,
                fix: failure.fix,
            });
        }
        self.mirror_failures.insert(serial, failure);
    }

    fn use_h264(&mut self, serial: &str) {
        if !self.options.h264_phones.iter().any(|s| s == serial) {
            self.options.h264_phones.push(serial.to_string());
            self.options.h264_phones.sort();
            self.persist_options();
        }
    }

    fn use_plain_keyboard(&mut self, serial: &str) {
        if !self.options.plain_keyboard_phones.iter().any(|s| s == serial) {
            self.options.plain_keyboard_phones.push(serial.to_string());
            self.options.plain_keyboard_phones.sort();
            self.persist_options();
        }
    }

    pub(super) fn failure_click(&mut self, click: FailureClick) {
        let serial = match &click {
            FailureClick::Fix(s, ..) | FailureClick::OpenLog(s) | FailureClick::Dismiss(s) => {
                s.clone()
            }
        };
        let toast_is_this = self
            .toast
            .as_ref()
            .and_then(|t| t.action.as_ref())
            .is_some_and(|a| a.serial == serial);
        match click {
            FailureClick::OpenLog(serial) => {
                if let Err(e) = adb_mirror::open_mirror_log(&serial) {
                    self.set_toast(false, e);
                }
                return;
            }
            FailureClick::Dismiss(serial) => {
                self.mirror_failures.remove(&serial);
            }
            FailureClick::Fix(serial, label, fix) => {
                self.mirror_failures.remove(&serial);
                match fix {
                    FailureFix::UseH264 => {
                        self.use_h264(&serial);
                        let opts = self.options.clone();
                        self.send(WorkerCmd::Start {
                            serial,
                            label,
                            opts,
                        });
                    }
                    FailureFix::PlainKeyboard => {
                        self.use_plain_keyboard(&serial);
                        let opts = self.options.clone();
                        self.send(WorkerCmd::Start {
                            serial,
                            label,
                            opts,
                        });
                    }
                    FailureFix::ShowScreen => {
                        let mut opts = self.options.clone();
                        opts.video_source = VideoSource::Screen;
                        self.send(WorkerCmd::Start {
                            serial,
                            label,
                            opts,
                        });
                    }
                    FailureFix::UpdateScrcpy => {
                        if let Err(e) = adb_mirror::launch_scrcpy_update() {
                            self.set_toast(false, e);
                            return;
                        }
                    }
                }
            }
        }
        if toast_is_this {
            self.toast = None;
        }
    }

    /// Buttons under a failure toast; the click is applied by the caller after drawing.
    pub(super) fn toast_buttons(ui: &mut egui::Ui, action: &ToastAction) -> Option<FailureClick> {
        let mut click = None;
        ui.horizontal(|ui| {
            ui.add_space(30.0);
            if let Some(fix) = action.fix {
                if Btn::primary(fix_label(fix))
                    .small()
                    .show(ui)
                    .on_hover_text(fix_tip(fix))
                    .clicked()
                {
                    click = Some(FailureClick::Fix(
                        action.serial.clone(),
                        action.label.clone(),
                        fix,
                    ));
                }
            }
            if Btn::secondary("Open log").small().show(ui).clicked() {
                click = Some(FailureClick::OpenLog(action.serial.clone()));
            }
        });
        click
    }

    /// The reason a phone's last mirror failed, on its card, with the fix and Open log.
    pub(super) fn failure_note(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        dev: &DeviceInfo,
    ) -> Option<FailureClick> {
        if dev.mirroring {
            return None;
        }
        let failure = self.mirror_failures.get(&dev.serial)?;
        let mut click = None;
        egui::Frame::NONE
            .fill(p.red_tint)
            .corner_radius(egui::CornerRadius::same(theme::R_MD))
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                let text = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&failure.message)
                            .size(12.0)
                            .color(p.text),
                    )
                    .wrap(),
                );
                if let Some(detail) = &failure.detail {
                    text.on_hover_text(format!("scrcpy said: {detail}"));
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(fix) = failure
                        .fix
                        .filter(|_| dev.online || fix_is_local(failure.fix))
                    {
                        if Btn::primary(fix_label(fix))
                            .small()
                            .show(ui)
                            .on_hover_text(fix_tip(fix))
                            .clicked()
                        {
                            click = Some(FailureClick::Fix(
                                dev.serial.clone(),
                                dev.display_name(),
                                fix,
                            ));
                        }
                    }
                    if Btn::secondary("Open log").small().show(ui).clicked() {
                        click = Some(FailureClick::OpenLog(dev.serial.clone()));
                    }
                    if Btn::new(Kind::Ghost, "Dismiss").small().show(ui).clicked() {
                        click = Some(FailureClick::Dismiss(dev.serial.clone()));
                    }
                });
            });
        click
    }

    /// Settings › Diagnostics: the phones' last scrcpy logs, read only when asked for.
    pub(super) fn mirror_logs_rows(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let shown = self.mirror_logs.is_some();
        let mut toggle = false;
        let mut reload = false;
        widgets::setting_row(
            ui,
            "Mirror logs",
            "What scrcpy said during each phone's last two mirror starts, and why a mirror stopped.",
            |ui| {
                if shown && Btn::new(Kind::Ghost, "Refresh").small().show(ui).clicked() {
                    reload = true;
                }
                toggle = Btn::secondary(if shown { "Hide" } else { "Show mirror logs" })
                    .small()
                    .show(ui)
                    .clicked();
                false
            },
        );
        if toggle {
            self.mirror_logs = if shown {
                None
            } else {
                Some(load_logs(&self.devices))
            };
        } else if reload {
            self.mirror_logs = Some(load_logs(&self.devices));
        }
        let Some(logs) = &self.mirror_logs else {
            return;
        };
        let mut open: Option<PathBuf> = None;
        if logs.is_empty() {
            widgets::muted(
                ui,
                "No mirror logs yet. A log is written each time a phone is mirrored.",
            );
        }
        for entry in logs {
            let title = match &entry.reason {
                Some(r) => format!("{} · {r}", entry.name),
                None => format!("{} · no errors", entry.name),
            };
            egui::CollapsingHeader::new(egui::RichText::new(title).color(p.text))
                .id_salt(("mirror-log", &entry.latest))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("mirror-log-text", &entry.latest))
                        .max_height(180.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&entry.latest_tail)
                                        .monospace()
                                        .size(11.0)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                        });
                    ui.horizontal(|ui| {
                        if Btn::secondary("Open latest").small().show(ui).clicked() {
                            open = Some(entry.latest.clone());
                        }
                        if let Some(prev) = &entry.previous {
                            if Btn::new(Kind::Ghost, "Open previous")
                                .small()
                                .show(ui)
                                .clicked()
                            {
                                open = Some(prev.clone());
                            }
                        }
                    });
                });
        }
        if let Some(path) = open {
            if let Err(e) = adb_mirror::open_file(&path) {
                self.set_toast(false, e);
            }
        }
    }
}

/// A fix that doesn't need the phone online (updating scrcpy).
fn fix_is_local(fix: Option<FailureFix>) -> bool {
    fix == Some(FailureFix::UpdateScrcpy)
}

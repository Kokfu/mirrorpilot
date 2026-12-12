//! Settings › Backup: "Back up…" and "Restore…", and the window that shows what a backup
//! holds and lets you choose what to bring back. The work is in `adb_mirror::backup`.

use super::*;
use crate::icons::Icon;
use crate::theme;
use crate::widgets::{self, Btn, Kind};
use adb_mirror::backup::{self, AutomationsMode, Backup, Contents, Part, RestoreChoice};
use std::collections::BTreeSet;
use std::sync::Mutex;

/// What a file dialog's helper thread found, picked up on the next frame.
enum Picked {
    Cancelled,
    Saved(Result<backup::CreateReport, String>),
    Opened(PathBuf, Result<Backup, String>),
}

static PICKED: Mutex<Option<Picked>> = Mutex::new(None);

#[derive(Default)]
pub(super) struct BackupUi {
    /// A file dialog (or the backup it leads to) is still open.
    busy: bool,
    restore: Option<RestoreWindow>,
}

struct RestoreWindow {
    path: PathBuf,
    backup: Backup,
    contents: Contents,
    parts: BTreeSet<Part>,
    add: bool,
    error: Option<String>,
}

impl MirrorApp {
    /// The Backup section of Settings.
    pub(super) fn backup_section(&mut self, ui: &mut egui::Ui, p: &theme::Palette) {
        let busy = self.backup_ui.busy || self.backup_ui.restore.is_some();
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::heading(ui, "Backup");
            ui.add_space(4.0);
            widgets::caption(
                ui,
                "One file with your settings, automations, pictures, game keys and agent permissions, for moving to another PC or keeping safe. Saved notes and PINs only work again on this Windows account.",
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if Btn::secondary("Back up…").icon(Icon::Folder).small().enabled(!busy).show(ui).clicked() {
                    self.backup_ui.busy = true;
                    save_async(ui.ctx().clone());
                }
                if Btn::secondary("Restore…").small().enabled(!busy).show(ui).clicked() {
                    self.backup_ui.busy = true;
                    open_async(ui.ctx().clone());
                }
            });
        });
    }

    /// Takes dialog results and shows the restore window while one is open.
    pub(super) fn backup_window(&mut self, ctx: &egui::Context) {
        if let Some(picked) = PICKED.lock().ok().and_then(|mut slot| slot.take()) {
            self.backup_ui.busy = false;
            match picked {
                Picked::Cancelled => {}
                Picked::Saved(Ok(rep)) => {
                    let skipped = if rep.skipped.is_empty() {
                        String::new()
                    } else {
                        format!(" Left out (couldn't be read): {}.", rep.skipped.join(", "))
                    };
                    self.set_toast(true, format!("Backup saved to {}.{skipped}", rep.path.display()));
                }
                Picked::Saved(Err(e)) => self.set_toast(false, e),
                Picked::Opened(_, Err(e)) => self.set_toast(false, e),
                Picked::Opened(path, Ok(backup)) => {
                    let contents = backup.contents();
                    let parts = Part::defaults().into_iter().filter(|p| contents.has(*p)).collect();
                    self.backup_ui.restore = Some(RestoreWindow {
                        path,
                        backup,
                        contents,
                        parts,
                        add: false,
                        error: None,
                    });
                }
            }
        }
        let Some(w) = self.backup_ui.restore.as_mut() else {
            return;
        };
        let p = theme::pal(ctx);
        let mut open = true;
        let mut restore = false;
        let mut cancel = false;
        egui::Window::new("Restore a backup")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                let file = w.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                widgets::muted(
                    ui,
                    &format!(
                        "{file}, made {} by MirrorPilot {}. Choose what to bring back:",
                        w.contents.created_utc.replace('T', " ").replace('Z', " UTC"),
                        w.contents.app_version
                    ),
                );
                ui.add_space(6.0);
                let c = &w.contents;
                let yes_no = |b: bool| if b { "in the backup" } else { "not in the backup" };
                for (part, detail) in [
                    (Part::Settings, yes_no(c.settings).to_string()),
                    (Part::Automations, format!("{}", c.automations.unwrap_or(0))),
                    (Part::Pictures, format!("{}", c.pictures.len())),
                    (Part::Keys, format!("{} set(s)", c.key_sets.unwrap_or(0))),
                    (Part::Agents, yes_no(c.agent_permissions).to_string()),
                ] {
                    let has = c.has(part);
                    let mut on = w.parts.contains(&part);
                    let label = format!("{}: {detail}", part.label());
                    if ui.add_enabled(has, egui::Checkbox::new(&mut on, label)).changed() {
                        if on {
                            w.parts.insert(part);
                        } else {
                            w.parts.remove(&part);
                        }
                    }
                    if part == Part::Agents && has {
                        ui.label(egui::RichText::new(backup::AGENTS_NOTE).size(12.0).color(p.amber));
                    }
                }
                if w.parts.contains(&Part::Automations) || w.parts.contains(&Part::Pictures) {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut w.add, false, "Replace mine");
                        ui.radio_value(&mut w.add, true, "Add to mine");
                    });
                    widgets::caption(
                        ui,
                        if w.add {
                            "The backup's automations are added next to yours. A picture with a name you already use is kept as \"name 2\", and the added automations use it."
                        } else {
                            "The backup's automations replace yours, and its pictures replace saved ones with the same name."
                        },
                    );
                }
                ui.add_space(6.0);
                widgets::caption(ui, backup::PIN_NOTE);
                widgets::caption(
                    ui,
                    "Files it replaces are copied to a before-restore folder in the data folder first.",
                );
                if let Some(e) = &w.error {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(e).color(p.danger_text));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    restore = Btn::primary("Restore").enabled(!w.parts.is_empty()).show(ui).clicked();
                    cancel = Btn::new(Kind::Ghost, "Cancel").show(ui).clicked();
                });
            });
        if cancel || !open {
            self.backup_ui.restore = None;
            return;
        }
        if !restore {
            return;
        }
        let parts = w.parts.clone();
        if parts.contains(&Part::Automations) && (self.auto_running || self.sync_ctrl.is_recording()) {
            w.error = Some("Stop the running or recording automation first.".into());
            return;
        }
        let choice = RestoreChoice {
            parts,
            mode: if w.add { AutomationsMode::Add } else { AutomationsMode::Replace },
        };
        match backup::restore_backup(&w.backup, &choice) {
            Ok(rep) => {
                self.backup_ui.restore = None;
                self.reload_restored(&rep.parts);
                let mut msg = format!("Restored: {}.", rep.restored.join("; "));
                if let Some(dir) = &rep.before_restore {
                    msg.push_str(&format!(" The files it replaced are in {}.", dir.display()));
                }
                for note in &rep.notes {
                    msg.push(' ');
                    msg.push_str(note);
                }
                self.set_toast(true, msg);
            }
            Err(e) => w.error = Some(e),
        }
    }

    /// Reads restored parts back in, so the app shows them and doesn't save over them.
    fn reload_restored(&mut self, parts: &[Part]) {
        for part in parts {
            match part {
                Part::Settings => self.options = load_config(),
                Part::Automations => {
                    self.automations = load_automations();
                    self.selected_auto_idx = 0;
                    self.schedule_last_run.clear();
                    for a in &self.automations {
                        if a.schedule_mins > 0 {
                            self.schedule_last_run.insert(a.id.clone(), Instant::now());
                        }
                    }
                }
                Part::Pictures => self.pictures = adb_mirror::imagematch::list_pictures(),
                Part::Keys => {
                    self.keymaps = load_keymaps();
                    self.sync_ctrl.set_game_keys(
                        self.sync_ctrl.game_keys_on(),
                        &self.keymaps.active_profile(),
                    );
                }
                Part::Agents => self.agents_ui.refresh(),
            }
        }
    }
}

fn hand_over(picked: Picked, ctx: &egui::Context) {
    if let Ok(mut slot) = PICKED.lock() {
        *slot = Some(picked);
    }
    ctx.request_repaint();
}

/// Asks where to save, then writes the backup (on a helper thread).
fn save_async(ctx: egui::Context) {
    thread::spawn(move || {
        let picked = match save_file_dialog(&backup::default_backup_name(), "Save a MirrorPilot backup") {
            Some(path) => Picked::Saved(backup::create_backup(&path)),
            None => Picked::Cancelled,
        };
        hand_over(picked, &ctx);
    });
}

/// Asks for a backup file, then reads and checks it (on a helper thread).
fn open_async(ctx: egui::Context) {
    thread::spawn(move || {
        let picked = match crate::devices::open_file_dialog(
            "MirrorPilot backup (*.mpbackup)",
            "*.mpbackup",
            "Choose a MirrorPilot backup to restore",
        ) {
            Some(path) => {
                let read = backup::read_backup(&path);
                Picked::Opened(path, read)
            }
            None => Picked::Cancelled,
        };
        hand_over(picked, &ctx);
    });
}

/// Shows the Windows "Save as" picker for a backup (blocks; call it off the UI thread).
#[cfg(windows)]
fn save_file_dialog(default_name: &str, title: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    let mut filter: Vec<u16> = Vec::new();
    for part in ["MirrorPilot backup (*.mpbackup)", "*.mpbackup"] {
        filter.extend(part.encode_utf16());
        filter.push(0);
    }
    filter.push(0);
    let mut buf = vec![0u16; 4096];
    for (slot, c) in buf.iter_mut().zip(default_name.encode_utf16().take(4000)) {
        *slot = c;
    }
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let ext: Vec<u16> = backup::EXTENSION.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: all pointers reference live, NUL-terminated buffers for the call's duration.
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrDefExt = ext.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetSaveFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

#[cfg(not(windows))]
fn save_file_dialog(_default_name: &str, _title: &str) -> Option<PathBuf> {
    None
}

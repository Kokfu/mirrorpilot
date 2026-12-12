//! Automations › Pictures: every saved picture with a small preview, its size and the
//! automations that use it; rename and delete. Also sharing pictures with Export / Import.
//!
//! Nothing here runs while the window is closed. Previews are decoded only when their row
//! is on screen, a few per frame, shrunk to the size shown, and dropped with the window.

use super::*;
use crate::widgets::{self, Btn, Kind, Tone};
use adb_mirror::imagematch;
use adb_mirror::pictures::{self, Import, PictureInfo, PictureUse, SameName};

/// Size of the preview box, in points (wide, for banner-shaped pictures).
const THUMB_W: f32 = 96.0;
const THUMB_H: f32 = 64.0;
/// Most previews decoded in one frame, so opening the window never stalls.
const THUMBS_PER_FRAME: usize = 3;

pub(super) struct PicturesManager {
    list: Vec<PictureInfo>,
    /// Previews by picture key, with the file's change time they were made from.
    thumbs: HashMap<String, (u64, Option<egui::TextureHandle>)>,
    filter: String,
    only_unused: bool,
    /// Row being renamed: (picture, typed name).
    renaming: Option<(String, String)>,
    /// Rename waiting for "Rename it?": (picture, new clean name).
    confirm_rename: Option<(String, String)>,
    confirm_delete: Option<String>,
    confirm_delete_unused: bool,
    error: Option<String>,
}

impl PicturesManager {
    fn new(automations: &[Automation]) -> Self {
        Self {
            list: pictures::list_pictures(automations),
            thumbs: HashMap::new(),
            filter: String::new(),
            only_unused: false,
            renaming: None,
            confirm_rename: None,
            confirm_delete: None,
            confirm_delete_unused: false,
            error: None,
        }
    }

    /// The preview for `pic`, decoding it if `budget` allows.
    fn thumb(
        &mut self,
        ctx: &egui::Context,
        pic: &PictureInfo,
        budget: &mut usize,
    ) -> Option<egui::TextureHandle> {
        let key = pictures::picture_key(&pic.name);
        if let Some((modified, tex)) = self.thumbs.get(&key) {
            if *modified == pic.modified_ms {
                return tex.clone();
            }
        }
        if *budget == 0 {
            ctx.request_repaint();
            return None;
        }
        *budget -= 1;
        let ppp = ctx.pixels_per_point();
        let (max_w, max_h) = ((THUMB_W * ppp).ceil() as u32, (THUMB_H * ppp).ceil() as u32);
        let tex = std::fs::read(imagematch::picture_path_in(
            &imagematch::pictures_dir(),
            &pic.name,
        ))
        .ok()
        .and_then(|bytes| imagematch::decode_png_rgba(&bytes).ok())
        .map(|(w, h, rgba)| {
            let (w, h, small) = imagematch::shrink_rgba(w, h, &rgba, max_w, max_h);
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &small);
            ctx.load_texture(
                format!("picture-thumb-{key}"),
                img,
                egui::TextureOptions::LINEAR,
            )
        });
        self.thumbs.insert(key, (pic.modified_ms, tex.clone()));
        tex
    }
}

/// What the person asked for this frame.
enum Action {
    Rename(String, String),
    Delete(String),
    DeleteUnused,
    OpenFolder,
}

/// The names the steps' picture menus list, in the manager's order (both sort by name).
fn picture_names(list: &[PictureInfo]) -> Vec<String> {
    list.iter().map(|p| p.name.clone()).collect()
}

impl MirrorApp {
    pub(super) fn open_pictures_manager(&mut self) {
        self.flush_automations();
        let m = PicturesManager::new(&self.automations);
        // Pictures added to the folder outside the app show in the steps' menus too.
        self.pictures = picture_names(&m.list);
        self.pictures_mgr = Some(m);
    }

    fn refresh_pictures(&mut self) {
        self.pictures = imagematch::list_pictures();
        if let Some(m) = self.pictures_mgr.as_mut() {
            m.list = pictures::list_pictures(&self.automations);
            let keys: HashSet<String> = m
                .list
                .iter()
                .map(|p| pictures::picture_key(&p.name))
                .collect();
            m.thumbs.retain(|k, _| keys.contains(k));
        }
    }

    pub(super) fn pictures_manager_window(&mut self, ctx: &egui::Context) {
        self.picture_import_question(ctx);
        let Some(m) = self.pictures_mgr.as_mut() else {
            return;
        };
        // A picture cut out (or a backup restored) while the window is open shows up.
        if m.list.len() != self.pictures.len() {
            m.list = pictures::list_pictures(&self.automations);
            self.pictures = picture_names(&m.list);
        }
        // Steps may change while the window is open: who uses what is worked out each frame.
        let usage = pictures::usage_map(&self.automations);
        let used_by = |name: &str| -> &[PictureUse] {
            usage
                .get(&pictures::picture_key(name))
                .map(Vec::as_slice)
                .unwrap_or(&[])
        };
        let busy = self.auto_running;
        let p = theme::pal(ctx);
        let mut open = true;
        let mut action: Option<Action> = None;
        let unused: Vec<String> = m
            .list
            .iter()
            .filter(|pic| used_by(&pic.name).is_empty())
            .map(|pic| pic.name.clone())
            .collect();
        let max_h = (ctx.screen_rect().height() - 120.0).max(240.0);
        egui::Window::new("Pictures")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(620.0)
            .max_height(max_h)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let total: u64 = m.list.iter().map(|pic| pic.file_bytes).sum();
                widgets::muted(
                    ui,
                    &format!(
                        "{}, {}. {} not used by any automation.",
                        match m.list.len() {
                            1 => "1 saved picture".to_string(),
                            n => format!("{n} saved pictures"),
                        },
                        pictures::size_label(total),
                        unused.len()
                    ),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut m.filter)
                            .hint_text("Find a picture")
                            .desired_width(180.0),
                    );
                    ui.checkbox(&mut m.only_unused, "Only unused");
                    if Btn::new(Kind::Secondary, "Open folder").small().show(ui).clicked() {
                        action = Some(Action::OpenFolder);
                    }
                    if Btn::new(Kind::Danger, &format!("Delete {} unused…", unused.len()))
                        .small()
                        .enabled(!unused.is_empty() && !busy)
                        .show(ui)
                        .clicked()
                    {
                        m.confirm_delete_unused = true;
                    }
                });
                if m.confirm_delete_unused && !unused.is_empty() {
                    ui.add_space(6.0);
                    confirm_box(ui, &p, |ui| {
                        let names = name_list(&unused, 8);
                        ui.label(format!(
                            "Delete {} picture(s) no automation uses? They go to the Recycle Bin. {names}",
                            unused.len()
                        ));
                        ui.horizontal(|ui| {
                            if Btn::new(Kind::Danger, "Delete them").small().enabled(!busy).show(ui).clicked() {
                                action = Some(Action::DeleteUnused);
                            }
                            if Btn::secondary("Keep them").small().show(ui).clicked() {
                                m.confirm_delete_unused = false;
                            }
                        });
                    });
                }
                if let Some(e) = &m.error {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(e).color(p.danger_text));
                }
                if busy {
                    widgets::muted(ui, "Renaming and deleting wait until the automation run ends.");
                }
                ui.add_space(6.0);
                let needle = m.filter.trim().to_lowercase();
                let shown: Vec<PictureInfo> = m
                    .list
                    .iter()
                    .filter(|pic| needle.is_empty() || pic.name.to_lowercase().contains(&needle))
                    .filter(|pic| !m.only_unused || used_by(&pic.name).is_empty())
                    .cloned()
                    .collect();
                let mut budget = THUMBS_PER_FRAME;
                egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                    if m.list.is_empty() {
                        widgets::muted(ui, "No saved pictures yet. Add a \"Tap picture\" step and press Cut out to make one.");
                    } else if shown.is_empty() {
                        widgets::muted(ui, "No picture fits.");
                    }
                    for pic in &shown {
                        let users = used_by(&pic.name);
                        widgets::section(&p).inner_margin(8.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(THUMB_W, THUMB_H), egui::Sense::hover());
                                ui.painter().rect_filled(rect, 4.0, p.sunken);
                                // Decoded only once the row is on screen.
                                if ui.is_rect_visible(rect) {
                                    if let Some(tex) = m.thumb(ui.ctx(), pic, &mut budget) {
                                        let size = tex.size_vec2();
                                        let scale = (THUMB_W / size.x).min(THUMB_H / size.y);
                                        let fit = egui::Rect::from_center_size(rect.center(), size * scale);
                                        egui::Image::new(&tex).paint_at(ui, fit);
                                    }
                                }
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(&pic.name).strong());
                                        if users.is_empty() {
                                            widgets::pill(ui, Tone::Paused, "Not used");
                                        }
                                    });
                                    let mut facts = format!("{} × {} px, {}", pic.width, pic.height, pictures::size_label(pic.file_bytes));
                                    if !pic.colour {
                                        facts.push_str(", no colour (cut it out again to check colour)");
                                    }
                                    widgets::muted(ui, &facts);
                                    if !users.is_empty() {
                                        ui.label(
                                            egui::RichText::new(format!("Used by {}", pictures::users_label(users)))
                                                .size(12.0),
                                        );
                                    }
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if Btn::new(Kind::Danger, "Delete").small().enabled(!busy).show(ui).clicked() {
                                        m.confirm_delete = Some(pic.name.clone());
                                        m.renaming = None;
                                        m.confirm_rename = None;
                                    }
                                    if Btn::secondary("Rename").small().enabled(!busy).show(ui).clicked() {
                                        m.renaming = Some((pic.name.clone(), pic.name.clone()));
                                        m.confirm_rename = None;
                                        m.confirm_delete = None;
                                        m.error = None;
                                    }
                                });
                            });
                            let this = |n: &Option<String>| n.as_deref() == Some(pic.name.as_str());
                            if m.renaming.as_ref().is_some_and(|(n, _)| n == &pic.name) && m.confirm_rename.is_none() {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    let typed = &mut m.renaming.as_mut().expect("checked").1;
                                    let edit = ui.add(egui::TextEdit::singleline(typed).desired_width(220.0));
                                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if Btn::primary("Rename").small().enabled(!busy).show(ui).clicked() || enter {
                                        let typed = typed.clone();
                                        match pictures::check_new_name(&imagematch::pictures_dir(), &pic.name, &typed) {
                                            Ok(new) if users.is_empty() => action = Some(Action::Rename(pic.name.clone(), new)),
                                            Ok(new) => m.confirm_rename = Some((pic.name.clone(), new)),
                                            Err(e) => m.error = Some(e),
                                        }
                                    }
                                    if Btn::new(Kind::Ghost, "Cancel").small().show(ui).clicked() {
                                        m.renaming = None;
                                        m.error = None;
                                    }
                                });
                            }
                            if let Some((old, new)) = m.confirm_rename.clone().filter(|(o, _)| o == &pic.name) {
                                ui.add_space(4.0);
                                confirm_box(ui, &p, |ui| {
                                    let steps: usize = users.iter().map(|u| u.steps).sum();
                                    ui.label(format!(
                                        "Rename '{old}' to '{new}'? {steps} step(s) will use the new name: {}.",
                                        pictures::users_label(users)
                                    ));
                                    ui.horizontal(|ui| {
                                        if Btn::primary("Rename").small().enabled(!busy).show(ui).clicked() {
                                            action = Some(Action::Rename(old.clone(), new.clone()));
                                        }
                                        if Btn::new(Kind::Ghost, "Cancel").small().show(ui).clicked() {
                                            m.confirm_rename = None;
                                        }
                                    });
                                });
                            }
                            if this(&m.confirm_delete) {
                                ui.add_space(4.0);
                                confirm_box(ui, &p, |ui| {
                                    if users.is_empty() {
                                        ui.label(format!("Delete '{}'? No automation uses it. It goes to the Recycle Bin.", pic.name));
                                    } else {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "Delete '{}'? These automations use it, and those steps will fail until you cut it out again: {}. It goes to the Recycle Bin.",
                                                pic.name,
                                                pictures::users_label(users)
                                            ))
                                            .color(p.danger_text),
                                        );
                                    }
                                    ui.horizontal(|ui| {
                                        if Btn::new(Kind::Danger, "Delete").small().enabled(!busy).show(ui).clicked() {
                                            action = Some(Action::Delete(pic.name.clone()));
                                        }
                                        if Btn::secondary("Keep it").small().show(ui).clicked() {
                                            m.confirm_delete = None;
                                        }
                                    });
                                });
                            }
                        });
                        ui.add_space(4.0);
                    }
                    let missing = pictures::missing_pictures(&self.automations, &m.list);
                    if !missing.is_empty() && needle.is_empty() && !m.only_unused {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Missing pictures").strong());
                        for (name, users) in &missing {
                            ui.label(
                                egui::RichText::new(format!(
                                    "'{name}' isn't saved, but steps look for it in {}.",
                                    pictures::users_label(users)
                                ))
                                .size(12.0)
                                .color(p.amber),
                            );
                        }
                    }
                });
            });
        if !open {
            // Previews are freed with the window.
            self.pictures_mgr = None;
            return;
        }
        let Some(action) = action else { return };
        if busy && !matches!(action, Action::OpenFolder) {
            return;
        }
        match action {
            Action::OpenFolder => {
                let dir = imagematch::pictures_dir();
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = std::process::Command::new("explorer.exe").arg(&dir).spawn() {
                    self.set_toast(false, format!("Couldn't open the folder: {e}"));
                }
            }
            Action::Rename(old, new) => match pictures::rename_picture(&old, &new) {
                Ok(new) => {
                    let steps = pictures::rename_in_steps(&mut self.automations, &old, &new);
                    if steps > 0 {
                        self.persist_automations();
                    }
                    if let Some(m) = self.pictures_mgr.as_mut() {
                        m.renaming = None;
                        m.confirm_rename = None;
                        m.error = None;
                    }
                    self.refresh_pictures();
                    let tail = if steps > 0 {
                        format!("; {steps} step(s) use the new name")
                    } else {
                        String::new()
                    };
                    self.set_toast(true, format!("Renamed '{old}' to '{new}'{tail}."));
                }
                Err(e) => {
                    if let Some(m) = self.pictures_mgr.as_mut() {
                        m.confirm_rename = None;
                        m.error = Some(e);
                    }
                }
            },
            Action::Delete(name) => {
                match pictures::delete_picture(&name) {
                    Ok(()) => {
                        self.set_toast(true, format!("Deleted '{name}'. It is in the Recycle Bin."))
                    }
                    Err(e) => self.set_toast(false, e),
                }
                if let Some(m) = self.pictures_mgr.as_mut() {
                    m.confirm_delete = None;
                }
                self.refresh_pictures();
            }
            Action::DeleteUnused => {
                let (mut done, mut failed) = (0, Vec::new());
                for name in &unused {
                    match pictures::delete_picture(name) {
                        Ok(()) => done += 1,
                        Err(e) => failed.push(e),
                    }
                }
                if let Some(m) = self.pictures_mgr.as_mut() {
                    m.confirm_delete_unused = false;
                }
                self.refresh_pictures();
                match failed.first() {
                    None => self.set_toast(
                        true,
                        format!("Deleted {done} unused picture(s). They are in the Recycle Bin."),
                    ),
                    Some(e) => self.set_toast(
                        false,
                        format!("Deleted {done}; {} couldn't be deleted: {e}", failed.len()),
                    ),
                }
            }
        }
    }

    /// Export: copies the selected automation, with the pictures its steps use, as JSON.
    pub(super) fn export_selected_automation(&mut self, ctx: &egui::Context) {
        self.flush_automations();
        match pictures::export_automation(&self.automations[self.selected_auto_idx]) {
            Ok(export) => {
                ctx.copy_text(export.json.clone());
                self.set_toast(
                    true,
                    format!(
                        "Copied automation JSON{} to clipboard",
                        export.pictures_note()
                    ),
                );
            }
            Err(e) => self.set_toast(false, format!("Couldn't export: {e}")),
        }
    }

    /// Import: adds the automations in `text` (one exported automation, a list, or a whole
    /// automations.json) and saves the pictures that came with them, asking first when a
    /// picture with the same name is already saved. Returns true when it was imported or is
    /// waiting for that answer.
    pub(super) fn import_shared_json(&mut self, text: &str) -> bool {
        let import = match pictures::parse_import(text) {
            Ok(import) if !import.automations.is_empty() => import,
            Ok(_) => {
                self.set_toast(false, "That file has no automations in it.");
                return false;
            }
            Err(e) => {
                self.set_toast(false, e);
                return false;
            }
        };
        let conflicts = pictures::import_conflicts(&import);
        if conflicts.is_empty() {
            self.finish_import(import, SameName::Replace);
        } else {
            self.picture_import = Some((import, conflicts));
        }
        true
    }

    fn finish_import(&mut self, mut import: Import, same: SameName) {
        let saved = match pictures::save_imported_pictures(&mut import, same) {
            Ok(rep) => rep,
            Err(e) => {
                self.set_toast(
                    false,
                    format!("Couldn't save the pictures, so the automations weren't imported: {e}"),
                );
                return;
            }
        };
        let base = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let count = import.automations.len();
        let first_name = import.automations[0].name.clone();
        for (i, mut auto) in import.automations.into_iter().enumerate() {
            auto.id = format!("auto-{}", base + i as u128);
            if auto.schedule_mins > 0 {
                self.schedule_last_run
                    .insert(auto.id.clone(), Instant::now());
            }
            self.automations.push(auto);
        }
        self.selected_auto_idx = self.automations.len() - count;
        self.persist_automations();
        self.show_import_box = false;
        self.refresh_pictures();
        let what = if count == 1 {
            format!("'{first_name}'")
        } else {
            format!("{count} automations")
        };
        let mut msg = format!("Imported {what}{}", saved.note());
        if !import.skipped.is_empty() {
            msg.push_str(&format!(". Left out: {}", import.skipped.join(", ")));
        }
        if import.schedules_off > 0 {
            msg.push_str(". Schedules are off after an import, so nothing runs until you start it (Run every turns one back on)");
        }
        self.set_toast(true, msg);
    }

    /// "A picture with the same name is already saved": replace, keep both or keep mine.
    fn picture_import_question(&mut self, ctx: &egui::Context) {
        let Some((import, conflicts)) = self.picture_import.as_ref() else {
            return;
        };
        let mut answer: Option<Option<SameName>> = None;
        let mut open = true;
        egui::Window::new("Pictures with the same name")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                let what = if import.automations.len() == 1 {
                    format!("'{}'", import.automations[0].name)
                } else {
                    format!("{} automations", import.automations.len())
                };
                ui.label(format!(
                    "{what} came with {} picture(s). {} already saved here, but different: {}",
                    import.pictures.len(),
                    if conflicts.len() == 1 { "This one is" } else { "These are" },
                    name_list(conflicts, 10)
                ));
                ui.add_space(6.0);
                widgets::muted(ui, "Replace: the imported picture is used everywhere (yours goes to the Recycle Bin). Keep both: the imported one is saved under a new name for the imported steps. Keep mine: the imported steps use your picture.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if Btn::new(Kind::Danger, "Replace").small().show(ui).clicked() {
                        answer = Some(Some(SameName::Replace));
                    }
                    if Btn::primary("Keep both").small().show(ui).clicked() {
                        answer = Some(Some(SameName::KeepBoth));
                    }
                    if Btn::secondary("Keep mine").small().show(ui).clicked() {
                        answer = Some(Some(SameName::KeepMine));
                    }
                    if Btn::new(Kind::Ghost, "Cancel import").small().show(ui).clicked() {
                        answer = Some(None);
                    }
                });
            });
        if !open {
            answer = Some(None);
        }
        if let Some(choice) = answer {
            let (import, _) = self.picture_import.take().expect("checked above");
            match choice {
                Some(same) => self.finish_import(import, same),
                None => self.set_toast(true, "Import cancelled; nothing was changed."),
            }
        }
    }
}

/// A red-edged box for a question.
fn confirm_box(ui: &mut egui::Ui, p: &theme::Palette, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(p.card)
        .stroke(egui::Stroke::new(1.0_f32, p.red))
        .corner_radius(7.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// "'A', 'B' and 3 more".
fn name_list(names: &[String], most: usize) -> String {
    let mut s = names
        .iter()
        .take(most)
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > most {
        s.push_str(&format!(" and {} more", names.len() - most));
    }
    s
}

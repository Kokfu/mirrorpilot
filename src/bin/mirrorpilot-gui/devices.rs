//! Devices screen: summary strip, one card per phone with a single primary action
//! (Mirror / Stop), a floating bar for selected phones, and the Add device dialog.

use super::*;
use crate::icons::{self, Icon};
use crate::shell;
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn, Kind, Tone};
use eframe::egui::{Color32, CornerRadius, Margin, Rect, Sense, Stroke, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AddTab {
    Usb,
    Wifi,
    Pair,
}

/// What a card asked for this frame; applied after the card loop so `self` stays free.
enum CardAction {
    Cmd(Box<WorkerCmd>),
    ToggleSelect(String),
    StartRename(String, String),
    CommitRename(String, String),
    CancelRename,
    StartNote(String, String),
    CommitNote(String, String),
    CancelNote,
    ToggleReveal(String),
    CopyNote(String, String),
    CopyText(String, String),
    OpenShots,
    /// Bring a phone's mirror window forward: (phone name, scrcpy process).
    FocusMirror(String, u32),
    /// A button of a mirror failure note.
    Failure(super::mirror_failures::FailureClick),
}

const CARD_MIN_W: f32 = 300.0;

impl MirrorApp {
    /// Keeps the card previews fresh: one phone at a time, each at most every
    /// `PREVIEW_EVERY`, only while this page is drawn and the setting is on.
    fn refresh_previews(&mut self, ctx: &egui::Context) {
        if !self.options.card_previews {
            if !self.previews.is_empty() || !self.preview_last.is_empty() {
                self.previews.clear();
                self.preview_last.clear();
            }
            while self.preview_rx.try_recv().is_ok() {}
            self.preview_busy = false;
            return;
        }
        while let Ok((serial, img)) = self.preview_rx.try_recv() {
            self.preview_busy = false;
            self.preview_last.insert(serial.clone(), Instant::now());
            if let Some(img) = img {
                let dark = mostly_black(&img);
                ctx.data_mut(|d| d.insert_temp(preview_dark_id(&serial), dark));
                match self.previews.get_mut(&serial) {
                    Some(tex) => tex.set(img, egui::TextureOptions::LINEAR),
                    None => {
                        let tex = ctx.load_texture(format!("preview-{serial}"), img, egui::TextureOptions::LINEAR);
                        self.previews.insert(serial, tex);
                    }
                }
            }
        }
        let online: HashSet<&str> = self.devices.iter().filter(|d| d.online).map(|d| d.serial.as_str()).collect();
        self.previews.retain(|s, _| online.contains(s.as_str()));
        if !self.preview_busy {
            let due = self
                .devices
                .iter()
                .filter(|d| d.online)
                .map(|d| (d, self.preview_last.get(&d.serial)))
                .filter(|(_, last)| last.is_none_or(|t| t.elapsed() >= PREVIEW_EVERY))
                .min_by_key(|(_, last)| last.map(|t| t.elapsed()).map(std::cmp::Reverse))
                .map(|(d, _)| d.serial.clone());
            if let Some(serial) = due {
                self.preview_busy = true;
                let tx = self.preview_tx.clone();
                let ctx = ctx.clone();
                thread::spawn(move || {
                    let img = adb_mirror::screenshot_rgba(&serial)
                        .ok()
                        .map(|(w, h, rgba)| {
                            let (w, h, small) = adb_mirror::imagematch::shrink_rgba(w, h, &rgba, 80, 144);
                            egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &small)
                        });
                    let _ = tx.send((serial, img));
                    ctx.request_repaint();
                });
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    pub(super) fn devices_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.refresh_previews(ctx);
        let p = theme::pal(ctx);
        let online: Vec<&DeviceInfo> = self.devices.iter().filter(|d| d.online).collect();
        let ready_unmirrored = online.iter().filter(|d| !d.mirroring).count();
        let mirroring = self.devices.iter().filter(|d| d.mirroring).count();

        // Drop selections that no longer exist.
        let known: HashSet<&str> = self.devices.iter().map(|d| d.serial.as_str()).collect();
        self.selected.retain(|s| known.contains(s.as_str()));

        // ── Top bar ────────────────────────────────────────────────────────────────
        let mut open_add = false;
        let mut mirror_all = false;
        let mut stop_all = false;
        let mut one_window = false;
        shell::top_bar(ui, &p, "Devices", |ui| {
            if ready_unmirrored > 0 || mirroring == 0 {
                mirror_all = Btn::primary("Mirror all")
                    .icon(Icon::Play)
                    .enabled(ready_unmirrored > 0 && self.scrcpy_ready)
                    .show(ui)
                    .on_hover_text("Open a mirror window for every ready phone")
                    .clicked();
            }
            if mirroring > 0 {
                stop_all = Btn::new(Kind::Danger, "Stop all")
                    .icon(Icon::Stop)
                    .show(ui)
                    .on_hover_text("Close every mirror window")
                    .clicked();
                one_window = if adb_mirror::gridview::is_open() {
                    Btn::secondary("Separate windows")
                        .icon(Icon::Tile)
                        .show(ui)
                        .on_hover_text("Give each phone its own mirror window again")
                        .clicked()
                } else {
                    Btn::secondary("One window")
                        .icon(Icon::Tile)
                        .show(ui)
                        .on_hover_text("Show every mirrored phone together in one window")
                        .clicked()
                };
            }
            open_add = Btn::secondary("Add device")
                .icon(Icon::Plus)
                .show(ui)
                .clicked();
            if ui.available_width() > 200.0 {
                let id = egui::Id::new("device_search");
                let w = ui.available_width().min(280.0);
                let resp = widgets::search_field(ui, &mut self.search, "Search devices", w, id);
                if self.focus_search {
                    resp.request_focus();
                    self.focus_search = false;
                }
                if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.search.clear();
                }
            }
        });
        if open_add {
            self.show_add_device = true;
        }
        if mirror_all {
            let opts = self.options.clone();
            self.send(WorkerCmd::StartAll { opts, force: false });
        }
        if stop_all {
            self.send(WorkerCmd::StopAll);
        }
        if one_window {
            self.toggle_one_window();
        }

        // ── Floating selection bar ─────────────────────────────────────────────────
        if !self.selected.is_empty() {
            self.selection_bar(ui, &p);
        }

        // ── Content ────────────────────────────────────────────────────────────────
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.bg)
                    .inner_margin(Margin::symmetric(20, 16)),
            )
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.setup_banner(ui, &p);
                        self.data_files_banner(ui, &p);
                        if let Some(err) = self.last_error.clone() {
                            banner(
                                ui,
                                &p,
                                Tone::Error,
                                &format!("Couldn't read the phone list: {err}"),
                                None,
                            );
                            ui.add_space(10.0);
                        }
                        self.summary_strip(ui, &p);
                        ui.add_space(14.0);
                        if self.devices.is_empty() {
                            self.empty_state(ui, &p);
                        } else {
                            self.device_grid(ui, ctx, &p);
                        }
                        ui.add_space(12.0);
                    });
            });
    }

    /// Saved settings or automations that couldn't be read. They were kept aside (never
    /// overwritten); this says where, until the user dismisses it.
    fn data_files_banner(&mut self, ui: &mut egui::Ui, p: &Palette) {
        for msg in &self.unmovable_data_files {
            banner(ui, p, Tone::Error, msg, None);
            ui.add_space(10.0);
        }
        if self.set_aside_files.is_empty() {
            return;
        }
        let what: Vec<&str> = self
            .set_aside_files
            .iter()
            .map(|n| {
                if n.starts_with("config.json") {
                    "settings"
                } else if n.starts_with("automations.json") {
                    "automations"
                } else if n.starts_with("keymaps.json") {
                    "game key sets"
                } else {
                    "files"
                }
            })
            .collect();
        let mut kinds = what;
        kinds.sort_unstable();
        kinds.dedup();
        let msg = format!(
            "MirrorPilot couldn't read your saved {} and started fresh. Nothing was deleted: \
             the old file is kept in the data folder as {}.",
            kinds.join(" and "),
            self.set_aside_files.join(", ")
        );
        let (mut open, mut dismiss) = (false, false);
        banner(
            ui,
            p,
            Tone::Paused,
            &msg,
            Some(&mut |ui: &mut egui::Ui| {
                dismiss = Btn::secondary("Dismiss").small().show(ui).clicked();
                open = Btn::secondary("Open folder").small().show(ui).clicked();
            }),
        );
        if open {
            if let Err(e) = adb_mirror::open_data_folder() {
                self.set_toast(false, e);
            }
        }
        if dismiss {
            let names = std::mem::take(&mut self.set_aside_files);
            self.options.dismissed_set_aside.extend(names);
            if let Err(e) = save_config(&self.options) {
                self.set_toast(false, format!("Couldn't save settings: {e}"));
            }
        }
        ui.add_space(12.0);
    }

    fn setup_banner(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if self.adb_ready && self.scrcpy_ready {
            return;
        }
        let msg = if !self.adb_ready {
            "MirrorPilot needs the Android tools to talk to your phone."
        } else {
            "MirrorPilot needs one more tool to show your phone's screen."
        };
        let mut install = false;
        banner(
            ui,
            p,
            Tone::Paused,
            msg,
            Some(&mut |ui: &mut egui::Ui| {
                install = Btn::primary("Install it for me").small().show(ui).clicked();
            }),
        );
        if install {
            match launch_winget_prereq_install() {
                Ok(()) => self.set_toast(
                    true,
                    "Installer opened. Phones appear here as soon as it finishes.",
                ),
                Err(e) => self.set_toast(false, e),
            }
        }
        ui.add_space(12.0);
    }

    fn summary_strip(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let online = self.devices.iter().filter(|d| d.online).count();
        let wifi = self
            .devices
            .iter()
            .filter(|d| d.online && d.transport == Transport::Wifi)
            .count();
        let usb = self
            .devices
            .iter()
            .filter(|d| d.online && d.transport == Transport::Usb)
            .count();
        let mirroring = self.devices.iter().filter(|d| d.mirroring).count();
        let scheduled = self
            .automations
            .iter()
            .filter(|a| a.schedule_mins > 0)
            .count();
        let emulators = online - usb - wifi;
        let mut links: Vec<String> = Vec::new();
        if usb > 0 {
            links.push(format!("{usb} USB"));
        }
        if wifi > 0 {
            links.push(format!("{wifi} Wi-Fi"));
        }
        if emulators > 0 {
            links.push(format!("{emulators} emulator{}", if emulators == 1 { "" } else { "s" }));
        }
        let link = match links.len() {
            0 => "none connected".to_string(),
            1 if usb > 0 => format!("{usb} over USB"),
            1 if wifi > 0 => format!("{wifi} over Wi-Fi"),
            _ => links.join(" · "),
        };
        let tools_ok = self.adb_ready && self.scrcpy_ready;
        let cols = if ui.available_width() >= 640.0 { 4 } else { 2 };
        let gap = 10.0;
        let w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
        let tiles: [(String, Color32, String); 4] = [
            (online.to_string(), p.text, format!("online · {link}")),
            (
                mirroring.to_string(),
                if mirroring > 0 { p.accent } else { p.text },
                "mirroring now".to_string(),
            ),
            (
                self.automations.len().to_string(),
                p.text,
                format!("automations · {scheduled} scheduled"),
            ),
            if tools_ok {
                (
                    "Ready".to_string(),
                    p.accent,
                    "phone tools found".to_string(),
                )
            } else {
                (
                    "Setup".to_string(),
                    p.amber,
                    "a tool is missing".to_string(),
                )
            },
        ];
        for row in tiles.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (v, c, k) in row {
                    widgets::stat(ui, w, v, *c, k);
                }
            });
            if cols == 2 {
                ui.add_space(gap - 6.0);
            }
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, p: &Palette) {
        widgets::card(p, false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                icons::paint_mark(ui.painter(), r);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("Connect your first phone").font(theme::strong(17.0)).color(p.text));
                    widgets::muted(ui, "Three steps, about a minute. Phones show up here on their own.");
                });
            });
            ui.add_space(12.0);
            let steps = [
                (
                    "Turn on USB debugging",
                    "On the phone: Settings → About phone → tap the build or OS version 7 times. Then Developer options → USB debugging. Xiaomi phones also need \"USB debugging (Security settings)\".",
                ),
                (
                    "Plug the phone in",
                    "Use a data cable. Charge-only cables won't work.",
                ),
                (
                    "Tap Allow on the phone",
                    "Tick \"Always allow from this computer\" so you only do this once.",
                ),
            ];
            for (i, (t, d)) in steps.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    ui.painter().circle_stroke(r.center(), 11.0, Stroke::new(1.5_f32, p.accent));
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, (i + 1).to_string(), theme::strong(12.0), p.accent);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(egui::RichText::new(*t).font(theme::strong(13.0)).color(p.text));
                        ui.add(egui::Label::new(egui::RichText::new(*d).size(12.0).color(p.muted)).wrap());
                    });
                });
                ui.add_space(6.0);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let t = ui.input(|i| i.time) as f32;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                let pulse = (t * 2.0).sin() * 0.5 + 0.5;
                ui.painter().circle_filled(r.center(), 4.0, p.accent);
                ui.painter().circle_stroke(r.center(), 5.0 + pulse * 4.0, Stroke::new(1.5_f32, p.accent.gamma_multiply(1.0 - pulse * 0.8)));
                widgets::muted(ui, "Looking for phones…");
                if animating(ui.ctx()) {
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Btn::secondary("Connect over Wi-Fi instead").icon(Icon::Wifi).small().show(ui).clicked() {
                        self.add_tab = AddTab::Wifi;
                        self.show_add_device = true;
                    }
                });
            });
        });
    }

    fn device_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let q = self.search.trim().to_lowercase();
        let devices: Vec<DeviceInfo> = self
            .devices
            .iter()
            .filter(|d| {
                q.is_empty()
                    || d.display_name().to_lowercase().contains(&q)
                    || d.serial.to_lowercase().contains(&q)
                    || d.model.as_deref().unwrap_or("").to_lowercase().contains(&q)
            })
            .cloned()
            .collect();
        if devices.is_empty() {
            widgets::muted(ui, &format!("No phone matches \"{}\".", self.search.trim()));
            return;
        }

        let gap = 12.0;
        let avail = ui.available_width();
        let cols = ((avail + gap) / (CARD_MIN_W + gap)).floor().clamp(1.0, 4.0) as usize;
        let w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
        let mut actions: Vec<CardAction> = Vec::new();
        let mut cells: Vec<Option<&DeviceInfo>> = devices.iter().map(Some).collect();
        cells.push(None); // "Add another phone"
        for row in cells.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for cell in row {
                    ui.allocate_ui_with_layout(
                        egui::vec2(w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(w);
                            match cell {
                                Some(dev) => self.device_card(ui, p, dev, &mut actions),
                                None => {
                                    if add_card(ui, p) {
                                        self.add_tab = AddTab::Usb;
                                        self.show_add_device = true;
                                    }
                                }
                            }
                        },
                    );
                }
            });
            ui.add_space(gap);
        }
        for a in actions {
            self.apply_card_action(ctx, a);
        }
    }

    fn device_card(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        dev: &DeviceInfo,
        out: &mut Vec<CardAction>,
    ) {
        let selected = self.selected.contains(&dev.serial);
        widgets::card(p, selected).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;

            // Header: thumbnail, name + facts, selection box.
            ui.horizontal_top(|ui| {
                let thumb = phone_thumb(ui, p, dev, self.previews.get(&dev.serial));
                // Clicking the preview opens the mirror, or brings its window forward.
                let click = if dev.mirroring {
                    dev.mirror_pid.map(|pid| CardAction::FocusMirror(dev.display_name(), pid))
                } else if dev.online && self.scrcpy_ready {
                    Some(CardAction::Cmd(Box::new(WorkerCmd::Start {
                        serial: dev.serial.clone(),
                        label: dev.display_name(),
                        opts: self.options.clone(),
                    })))
                } else {
                    None
                };
                let mut tip = String::new();
                if let Some((w, h)) = dev.screen_size {
                    tip.push_str(&format!("Screen {w}×{h}"));
                }
                if let Some(s) = dev.second_screen {
                    tip.push_str(&format!(
                        "\nIts mirror shows a second screen ({}×{}): screenshots, taps, picture and text steps go there",
                        s.width, s.height
                    ));
                }
                if let Some(pid) = dev.mirror_pid {
                    tip.push_str(&format!("\nMirror window process {pid}"));
                }
                let thumb = match click {
                    Some(action) => {
                        if thumb.clicked() {
                            out.push(action);
                        }
                        if !tip.is_empty() {
                            tip.push('\n');
                        }
                        tip.push_str(if dev.mirroring {
                            "Click to bring its window forward"
                        } else {
                            "Click to mirror"
                        });
                        thumb.on_hover_cursor(egui::CursorIcon::PointingHand)
                    }
                    None => thumb,
                };
                if !tip.is_empty() {
                    thumb.on_hover_text(tip);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let right_w = 30.0;
                    ui.set_width(ui.available_width() - right_w);
                    if self.editing_serial.as_deref() == Some(dev.serial.as_str()) {
                        // Inline rename.
                        let mut name = self.editing_name.clone();
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut name)
                                .hint_text("Name this phone")
                                .desired_width(ui.available_width()),
                        );
                        // TextEdit borrows a copy; persist edits through the action list.
                        if name != self.editing_name {
                            out.push(CardAction::StartRename(dev.serial.clone(), name.clone()));
                        }
                        if ui.memory(|m| m.focused().is_none()) {
                            resp.request_focus();
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            out.push(CardAction::CommitRename(dev.serial.clone(), name));
                        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            out.push(CardAction::CancelRename);
                        }
                        widgets::caption(ui, "Enter to save · Esc to cancel · empty resets");
                    } else {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(dev.display_name())
                                    .font(theme::strong(theme::HEADING))
                                    .color(p.text),
                            )
                            .truncate(),
                        );
                    }
                    let mut meta: Vec<String> = Vec::new();
                    if dev.alias.is_some() {
                        if let Some(m) = dev.model.as_ref().filter(|m| !m.is_empty()) {
                            meta.push(m.clone());
                        }
                    }
                    if let Some(v) = &dev.android_version {
                        meta.push(format!("Android {v}"));
                    }
                    if !meta.is_empty() {
                        ui.add(egui::Label::new(egui::RichText::new(meta.join(" · ")).size(11.5).color(p.faint)).truncate());
                    }
                    ui.add(egui::Label::new(egui::RichText::new(&dev.serial).size(11.5).color(p.faint)).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if widgets::select_box(ui, selected, "Select for group actions").clicked() {
                        out.push(CardAction::ToggleSelect(dev.serial.clone()));
                    }
                });
            });

            // Facts.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                let (tone, word) = status_of(dev);
                widgets::pill(ui, tone, word);
                match dev.transport {
                    Transport::Wifi => widgets::fact(ui, Some(Icon::Wifi), "Wi-Fi", None),
                    Transport::Usb => widgets::fact(ui, Some(Icon::Usb), "USB", None),
                    Transport::Emulator => widgets::fact(ui, Some(Icon::Phone), "Emulator", None),
                };
                if let Some(level) = dev.battery_level {
                    let trailing = dev.battery_charging.then_some((Icon::Bolt, p.amber));
                    widgets::fact(ui, Some(Icon::Battery), &format!("{level}%"), trailing)
                        .on_hover_text(if dev.battery_charging { "Charging" } else { "Battery" });
                }
                let dark = ui.data(|d| d.get_temp::<bool>(preview_dark_id(&dev.serial)));
                if dev.online && dark == Some(true) && self.previews.contains_key(&dev.serial) {
                    widgets::fact(ui, None, "Screen off or protected", None).on_hover_text(
                        "The preview is black: the screen is off or locked, or the app on it blocks screenshots",
                    );
                }
                if dev.has_note || self.options.device_notes.contains_key(&dev.serial) {
                    widgets::fact(ui, Some(Icon::Lock), "PIN saved", None)
                        .on_hover_text("A note or unlock PIN is stored on this PC, encrypted for your Windows account");
                }
            });

            if dev.state == "unauthorized" {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("Look at the phone and tap Allow to finish connecting.")
                            .size(12.0)
                            .color(p.amber),
                    )
                    .wrap(),
                );
            } else if !dev.online {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("The phone stopped answering. Unlock it, or plug it back in.")
                            .size(12.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
            }

            // Why the last mirror failed, with its fix.
            if let Some(click) = self.failure_note(ui, p, dev) {
                out.push(CardAction::Failure(click));
            }

            // Note / PIN: reveal or edit inline.
            if self.editing_note_serial.as_deref() == Some(dev.serial.as_str()) {
                let mut text = self.editing_note_text.clone();
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .password(true)
                            .hint_text("Unlock PIN or a short note")
                            .desired_width(ui.available_width() - 120.0),
                    );
                    if ui.memory(|m| m.focused().is_none()) {
                        resp.request_focus();
                    }
                    if Btn::primary("Save").small().show(ui).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        out.push(CardAction::CommitNote(dev.serial.clone(), text.clone()));
                    }
                    if Btn::new(Kind::Ghost, "Cancel").small().show(ui).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        out.push(CardAction::CancelNote);
                    }
                });
                if text != self.editing_note_text {
                    out.push(CardAction::StartNote(dev.serial.clone(), text));
                }
            } else if self.revealed_notes.contains(&dev.serial) {
                if let Some(note) = self.options.device_notes.get(&dev.serial) {
                    ui.horizontal(|ui| {
                        icons::show(ui, Icon::Lock, 14.0, p.faint);
                        ui.label(egui::RichText::new(note).monospace().color(p.text));
                        if Btn::new(Kind::Ghost, "Hide").small().show(ui).clicked() {
                            out.push(CardAction::ToggleReveal(dev.serial.clone()));
                        }
                    });
                }
            }

            // Actions: one primary, then icon buttons.
            ui.horizontal(|ui| {
                if dev.mirroring {
                    if Btn::new(Kind::Danger, "Stop").icon(Icon::Stop).show(ui).clicked() {
                        out.push(CardAction::Cmd(Box::new(WorkerCmd::Stop(dev.serial.clone()))));
                    }
                } else {
                    let can = dev.online && self.scrcpy_ready;
                    let resp = Btn::primary("Mirror").icon(Icon::Play).enabled(can).show(ui);
                    let resp = if !self.scrcpy_ready {
                        resp.on_disabled_hover_text("Install the screen tool first (see the banner above)")
                    } else if !dev.online {
                        resp.on_disabled_hover_text("The phone isn't ready yet")
                    } else {
                        resp.on_hover_text("Show and control this phone in its own window")
                    };
                    if resp.clicked() {
                        out.push(CardAction::Cmd(Box::new(WorkerCmd::Start {
                            serial: dev.serial.clone(),
                            label: dev.display_name(),
                            opts: self.options.clone(),
                        })));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let more = widgets::icon_button(ui, Icon::More, "More actions");
                    let popup_id = ui.make_persistent_id(("more", &dev.serial));
                    if more.clicked() {
                        ui.memory_mut(|m| m.toggle_popup(popup_id));
                    }
                    egui::popup::popup_below_widget(
                        ui,
                        popup_id,
                        &more,
                        egui::PopupCloseBehavior::CloseOnClick,
                        |ui| {
                            ui.set_min_width(210.0);
                            self.more_menu(ui, dev, out);
                        },
                    );
                    if dev.online
                        && widgets::icon_button(ui, Icon::Camera, "Take a screenshot (saved to Pictures)").clicked()
                    {
                        out.push(CardAction::Cmd(Box::new(WorkerCmd::Screenshot(dev.serial.clone()))));
                    }
                });
            });
        });
    }

    fn more_menu(&self, ui: &mut egui::Ui, dev: &DeviceInfo, out: &mut Vec<CardAction>) {
        let item =
            |ui: &mut egui::Ui, text: &str| ui.add(egui::Button::new(text).frame(false)).clicked();
        if item(ui, "Rename…") {
            out.push(CardAction::StartRename(
                dev.serial.clone(),
                dev.alias.clone().unwrap_or_else(|| dev.display_name()),
            ));
        }
        let note = self.options.device_notes.get(&dev.serial).cloned();
        match note {
            Some(n) => {
                let revealed = self.revealed_notes.contains(&dev.serial);
                if item(
                    ui,
                    if revealed {
                        "Hide PIN / note"
                    } else {
                        "Show PIN / note"
                    },
                ) {
                    out.push(CardAction::ToggleReveal(dev.serial.clone()));
                }
                if item(ui, "Copy PIN / note") {
                    out.push(CardAction::CopyNote(dev.display_name(), n.clone()));
                }
                if item(ui, "Change PIN / note…") {
                    out.push(CardAction::StartNote(dev.serial.clone(), n));
                }
            }
            None => {
                if item(ui, "Save unlock PIN or note…") {
                    out.push(CardAction::StartNote(dev.serial.clone(), String::new()));
                }
            }
        }
        ui.separator();
        if dev.online
            && dev.transport == Transport::Usb
            && item(ui, "Switch to Wi-Fi (unplug after)")
        {
            out.push(CardAction::Cmd(Box::new(WorkerCmd::EnableWireless(
                dev.serial.clone(),
            ))));
        }
        if dev.transport == Transport::Wifi && item(ui, "Disconnect Wi-Fi") {
            out.push(CardAction::Cmd(Box::new(WorkerCmd::Disconnect(
                dev.serial.clone(),
            ))));
        }
        if item(ui, "Open screenshots folder") {
            out.push(CardAction::OpenShots);
        }
        if item(ui, "Copy device ID") {
            out.push(CardAction::CopyText("device ID".into(), dev.serial.clone()));
        }
        if item(ui, "Open mirror log") {
            out.push(CardAction::Failure(
                super::mirror_failures::FailureClick::OpenLog(dev.serial.clone()),
            ));
        }
    }

    fn apply_card_action(&mut self, ctx: &egui::Context, action: CardAction) {
        match action {
            CardAction::Cmd(cmd) => self.send(*cmd),
            CardAction::Failure(click) => self.failure_click(click),
            CardAction::ToggleSelect(s) => {
                if !self.selected.remove(&s) {
                    self.selected.insert(s);
                }
            }
            CardAction::StartRename(serial, name) => {
                self.editing_serial = Some(serial);
                self.editing_name = name;
            }
            CardAction::CommitRename(serial, new_name) => {
                self.editing_serial = None;
                match set_device_alias(&serial, Some(&new_name)) {
                    Ok(saved) => {
                        match &saved {
                            Some(n) => {
                                self.options
                                    .device_aliases
                                    .insert(serial.clone(), n.clone());
                                self.set_toast(true, format!("Renamed to {n}"));
                            }
                            None => {
                                self.options.device_aliases.remove(&serial);
                                self.set_toast(true, "Name reset to the phone's model");
                            }
                        }
                        if let Some(d) = self.devices.iter_mut().find(|d| d.serial == serial) {
                            d.alias = saved;
                        }
                    }
                    Err(e) => self.set_toast(false, e),
                }
            }
            CardAction::CancelRename => self.editing_serial = None,
            CardAction::StartNote(serial, text) => {
                self.editing_note_serial = Some(serial);
                self.editing_note_text = text;
            }
            CardAction::CommitNote(serial, text) => {
                self.editing_note_serial = None;
                match set_device_note(&serial, Some(&text)) {
                    Ok(saved) => {
                        self.options.locked_notes.remove(&serial);
                        match &saved {
                            Some(n) => {
                                self.options.device_notes.insert(serial.clone(), n.clone());
                                self.set_toast(
                                    true,
                                    "Saved on this PC, encrypted for your Windows account",
                                );
                            }
                            None => {
                                self.options.device_notes.remove(&serial);
                                self.revealed_notes.remove(&serial);
                                self.set_toast(true, "PIN / note removed");
                            }
                        }
                        if let Some(d) = self.devices.iter_mut().find(|d| d.serial == serial) {
                            d.has_note = saved.is_some();
                        }
                    }
                    Err(e) => self.set_toast(false, e),
                }
            }
            CardAction::CancelNote => self.editing_note_serial = None,
            CardAction::FocusMirror(name, pid) => {
                if !adb_mirror::focus_mirror_window(pid) {
                    self.set_toast(false, format!("Couldn't find {name}'s mirror window"));
                }
            }
            CardAction::ToggleReveal(s) => {
                if !self.revealed_notes.remove(&s) {
                    self.revealed_notes.insert(s);
                }
            }
            CardAction::CopyNote(name, val) => {
                if copy_secret(ctx, &val) {
                    self.set_toast(
                        true,
                        format!("Copied the PIN / note for {name}. It's cleared from the clipboard in 30 seconds."),
                    );
                } else {
                    self.set_toast(false, "Couldn't copy: another app is using the clipboard. Try again.");
                }
            }
            CardAction::CopyText(what, val) => {
                ctx.copy_text(val);
                self.set_toast(true, format!("Copied {what}"));
            }
            CardAction::OpenShots => match open_screenshots_folder() {
                Ok(p) => self.set_toast(true, format!("Opened {}", p.display())),
                Err(e) => self.set_toast(false, e),
            },
        }
    }

    /// Serials of selected phones that are online (targets of the floating bar).
    pub(super) fn selected_online(&self) -> Vec<String> {
        self.devices
            .iter()
            .filter(|d| d.online && self.selected.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect()
    }

    fn selection_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let n = self.selected.len();
        let targets = self.selected_online();
        let mut control = false;
        let mut unlock = false;
        let mut apk = false;
        let mut tile = false;
        let mut clear = false;
        egui::TopBottomPanel::bottom("selection_bar")
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(Margin { left: 20, right: 20, top: 4, bottom: 16 }))
            .show_inside(ui, |ui| {
                egui::Frame::NONE
                    .fill(if p.dark { theme::INK_850 } else { Color32::WHITE })
                    .stroke(Stroke::new(1.0_f32, p.border_strong))
                    .corner_radius(CornerRadius::same(theme::R_LG))
                    .inner_margin(Margin { left: 14, right: 8, top: 8, bottom: 8 })
                    .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: p.shadow })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(egui::RichText::new(format!("{n} selected")).font(theme::strong(13.0)).color(p.text));
                            ui.add_space(4.0);
                            let any = !targets.is_empty();
                            control = Btn::secondary("Control together").icon(Icon::Group).enabled(targets.len() >= 2).show(ui)
                                .on_hover_text("Mirror the selected phones and copy every tap, swipe and key from one window to all of them")
                                .on_disabled_hover_text("Select at least two online phones")
                                .clicked();
                            unlock = Btn::secondary("Unlock").icon(Icon::Lock).enabled(any).show(ui)
                                .on_hover_text("Wake and unlock with each phone's saved PIN")
                                .clicked();
                            apk = Btn::secondary("Install APK…").icon(Icon::Package).enabled(any).show(ui)
                                .on_hover_text("Pick an .apk file and install it on the selected phones")
                                .clicked();
                            tile = Btn::secondary("Tile windows").icon(Icon::Tile).show(ui)
                                .on_hover_text("Arrange all mirror windows side by side")
                                .clicked();
                            widgets::vsep(ui);
                            clear = Btn::new(Kind::Ghost, "Clear").show(ui).clicked();
                            if ui.available_width() > 150.0 {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    widgets::caption(ui, "Drop an .apk to install");
                                });
                            }
                        });
                    });
            });
        if clear {
            self.selected.clear();
        }
        if unlock {
            self.send(WorkerCmd::BroadcastUnlock(targets.clone()));
            self.set_toast(true, format!("Unlocking {} phone(s)…", targets.len()));
        }
        if apk {
            pick_apk_async(self.evt_tx.clone(), targets.clone());
        }
        if tile {
            match tile_mirror_windows() {
                Ok(0) => self.set_toast(false, "No mirror windows are open yet."),
                Ok(n) => self.set_toast(true, format!("Arranged {n} mirror window(s)")),
                Err(e) => self.set_toast(false, e),
            }
        }
        if control {
            self.control_together(&targets);
        }
    }

    /// Mirrors the given phones (if needed), limits Group Control to them and turns it on.
    pub(super) fn control_together(&mut self, serials: &[String]) {
        let wanted: HashSet<&String> = serials.iter().collect();
        self.sync_excluded = self
            .devices
            .iter()
            .filter(|d| !wanted.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect();
        let to_start: Vec<(String, String)> = self
            .devices
            .iter()
            .filter(|d| d.online && !d.mirroring && wanted.contains(&d.serial))
            .map(|d| (d.serial.clone(), d.display_name()))
            .collect();
        for (serial, label) in to_start {
            let opts = self.options.clone();
            self.send(WorkerCmd::Start {
                serial,
                label,
                opts,
            });
        }
        self.push_sync_targets();
        self.sync_ctrl.set_enabled(true);
        self.page = Page::Group;
        self.set_toast(
            true,
            format!(
                "Controlling {} phones together — what you do on one happens on all.",
                serials.len()
            ),
        );
    }

    /// Add device dialog: USB, Wi-Fi address, or Android 11+ pairing code.
    pub(super) fn add_device_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_add_device {
            return;
        }
        let p = theme::pal(ctx);
        let mut close = false;
        let mut cmds: Vec<WorkerCmd> = Vec::new();
        let mut forget: Option<String> = None;
        let modal = egui::Modal::new(egui::Id::new("add_device"))
            .frame(
                egui::Frame::NONE
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(CornerRadius::same(theme::R_LG))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Add a phone").font(theme::strong(17.0)).color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, Icon::Close, "Close").clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(8.0);
                segmented(ui, &p, &mut self.add_tab, &[(AddTab::Usb, "USB cable"), (AddTab::Wifi, "Wi-Fi"), (AddTab::Pair, "Pair with code")]);
                ui.add_space(12.0);
                match self.add_tab {
                    AddTab::Usb => {
                        for line in [
                            "1.  On the phone, turn on Developer options and USB debugging.",
                            "2.  Plug the phone into this PC with a data cable.",
                            "3.  Tap Allow on the phone. It appears in Devices right away.",
                        ] {
                            ui.add(egui::Label::new(egui::RichText::new(line).color(p.text)).wrap());
                        }
                        let usb: Vec<(String, String)> = self
                            .devices
                            .iter()
                            .filter(|d| d.online && d.transport == Transport::Usb)
                            .map(|d| (d.serial.clone(), d.display_name()))
                            .collect();
                        if !usb.is_empty() {
                            ui.add_space(10.0);
                            widgets::heading(ui, "Go wireless");
                            widgets::muted(ui, "Switch a plugged-in phone to Wi-Fi, then unplug it. Both must be on the same network.");
                            for (serial, name) in usb {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&name).color(p.text));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if Btn::secondary("Use over Wi-Fi").icon(Icon::Wifi).small().show(ui).clicked() {
                                            cmds.push(WorkerCmd::EnableWireless(serial.clone()));
                                        }
                                    });
                                });
                            }
                        }
                    }
                    AddTab::Wifi => {
                        widgets::muted(ui, "Type the phone's address. On Android 11+ it's on the Wireless debugging screen; older phones need USB once first (USB cable tab → Use over Wi-Fi).");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.wifi_input)
                                    .hint_text("192.168.1.50:5555")
                                    .desired_width(300.0),
                            );
                            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let ok = !self.wifi_input.trim().is_empty();
                            if (Btn::primary("Connect").enabled(ok).show(ui).clicked() || enter) && ok {
                                cmds.push(WorkerCmd::Connect(self.wifi_input.trim().to_string()));
                            }
                        });
                        if !self.options.saved_wifi_hosts.is_empty() {
                            ui.add_space(10.0);
                            widgets::heading(ui, "Connected before");
                            for host in self.options.saved_wifi_hosts.clone() {
                                let label = self
                                    .options
                                    .device_aliases
                                    .get(&host)
                                    .map(|a| format!("{a}  ·  {host}"))
                                    .unwrap_or_else(|| host.clone());
                                ui.horizontal(|ui| {
                                    icons::show(ui, Icon::Wifi, 14.0, p.faint);
                                    ui.label(egui::RichText::new(label).color(p.text));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if Btn::new(Kind::Ghost, "Forget").small().show(ui).clicked() {
                                            forget = Some(host.clone());
                                        }
                                        if Btn::secondary("Connect").small().show(ui).clicked() {
                                            cmds.push(WorkerCmd::Connect(host.clone()));
                                        }
                                    });
                                });
                            }
                        }
                    }
                    AddTab::Pair => {
                        widgets::muted(ui, "Android 11 or newer: Settings → Developer options → Wireless debugging → Pair device with pairing code. Type the address and code shown in that pop-up.");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.pair_addr_input)
                                    .hint_text("Pairing address, e.g. 192.168.1.50:37123")
                                    .desired_width(260.0),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.pair_code_input)
                                    .hint_text("6-digit code")
                                    .desired_width(100.0),
                            );
                        });
                        ui.add_space(4.0);
                        let ok = !self.pair_addr_input.trim().is_empty() && !self.pair_code_input.trim().is_empty();
                        if Btn::primary("Pair").enabled(ok).show(ui).clicked() {
                            cmds.push(WorkerCmd::Pair {
                                address: self.pair_addr_input.trim().to_string(),
                                code: self.pair_code_input.trim().to_string(),
                            });
                        }
                        ui.add_space(6.0);
                        widgets::caption(ui, "After pairing, connect on the Wi-Fi tab with the address on the Wireless debugging screen — its port differs from the pairing port.");
                    }
                }
            });
        if modal.should_close() || close {
            self.show_add_device = false;
        }
        if let Some(h) = forget {
            forget_wifi_host(&h);
            self.options.saved_wifi_hosts.retain(|x| x != &h);
        }
        for c in cmds {
            self.send(c);
        }
    }
}

fn status_of(dev: &DeviceInfo) -> (Tone, &'static str) {
    if dev.mirroring {
        (Tone::Live, "Mirroring")
    } else if dev.online {
        (Tone::Idle, "Ready")
    } else if dev.state == "unauthorized" {
        (Tone::Paused, "Tap Allow on phone")
    } else {
        (Tone::Error, "Offline")
    }
}

/// How often each phone's card preview may refresh.
const PREVIEW_EVERY: Duration = Duration::from_secs(10);

/// Where the GUI remembers whether a phone's latest preview came out black.
fn preview_dark_id(serial: &str) -> egui::Id {
    egui::Id::new(("preview-dark", serial))
}

/// True when a preview is all or nearly black: the screen is off, or the app on it
/// blocks screenshots (banking apps, DRM video).
fn mostly_black(img: &egui::ColorImage) -> bool {
    let lit = img
        .pixels
        .iter()
        .filter(|c| c.r().max(c.g()).max(c.b()) > 24)
        .count();
    lit * 100 <= img.pixels.len()
}

fn phone_thumb(
    ui: &mut egui::Ui,
    p: &Palette,
    dev: &DeviceInfo,
    preview: Option<&egui::TextureHandle>,
) -> egui::Response {
    let sense = if dev.online { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(44.0, 78.0), sense);
    let fill = if p.dark {
        Color32::from_rgb(0x15, 0x23, 0x3A)
    } else {
        Color32::from_rgb(0xE9, 0xEE, 0xF5)
    };
    let border = if dev.mirroring {
        p.accent
    } else {
        p.border_strong
    };
    let alpha = if dev.online { 1.0 } else { 0.45 };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(9),
        fill.gamma_multiply(alpha),
        Stroke::new(2.0_f32, border.gamma_multiply(alpha)),
        egui::StrokeKind::Inside,
    );
    let preview = preview.filter(|_| dev.online);
    if let Some(tex) = preview {
        let inner = rect.shrink(3.0);
        let size = tex.size_vec2();
        let f = (inner.width() / size.x).min(inner.height() / size.y);
        let shown = Rect::from_center_size(inner.center(), size * f);
        egui::Image::new(tex)
            .corner_radius(CornerRadius::same(6))
            .paint_at(ui, shown);
    }
    // Over a real picture the accent border already says "mirroring".
    if dev.mirroring && preview.is_none() {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
            Icon::Play,
            p.accent,
        );
    }
    resp
}

fn add_card(ui: &mut egui::Ui, p: &Palette) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 84.0), Sense::click());
    let painter = ui.painter();
    let stroke_color = if resp.hovered() {
        p.accent
    } else {
        p.border_strong
    };
    let r = rect.shrink(1.0);
    let c = theme::R_LG as f32;
    // Dashed rounded outline (straight dashes plus solid corners).
    let st = Stroke::new(1.5_f32, stroke_color);
    for seg in [
        [
            r.left_top() + egui::vec2(c, 0.0),
            r.right_top() - egui::vec2(c, 0.0),
        ],
        [
            r.left_bottom() + egui::vec2(c, 0.0),
            r.right_bottom() - egui::vec2(c, 0.0),
        ],
        [
            r.left_top() + egui::vec2(0.0, c),
            r.left_bottom() - egui::vec2(0.0, c),
        ],
        [
            r.right_top() + egui::vec2(0.0, c),
            r.right_bottom() - egui::vec2(0.0, c),
        ],
    ] {
        painter.extend(egui::Shape::dashed_line(&seg, st, 6.0, 4.0));
    }
    for (center, a0) in [
        (r.left_top() + egui::vec2(c, c), 180.0f32),
        (r.right_top() + egui::vec2(-c, c), 270.0),
        (r.right_bottom() + egui::vec2(-c, -c), 0.0),
        (r.left_bottom() + egui::vec2(c, -c), 90.0),
    ] {
        let pts: Vec<egui::Pos2> = (0..=6)
            .map(|i| {
                let a = (a0 + 90.0 * i as f32 / 6.0).to_radians();
                center + egui::vec2(a.cos(), a.sin()) * c
            })
            .collect();
        painter.add(egui::epaint::PathShape::line(pts, st));
    }
    let ic = Rect::from_min_size(
        egui::pos2(r.left() + 14.0, r.center().y - 20.0),
        Vec2::splat(40.0),
    );
    painter.rect_filled(ic, CornerRadius::same(10), p.raised);
    icons::paint(painter, ic.shrink(10.0), Icon::Plus, p.accent);
    let tx = ic.right() + 12.0;
    painter.text(
        egui::pos2(tx, r.center().y - 9.0),
        egui::Align2::LEFT_CENTER,
        "Add another phone",
        theme::strong(13.5),
        p.text,
    );
    painter.text(
        egui::pos2(tx, r.center().y + 10.0),
        egui::Align2::LEFT_CENTER,
        "USB cable, or Wi-Fi with a pairing code",
        theme::body(12.0),
        p.muted,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Inline message strip with an optional trailing control.
fn banner(
    ui: &mut egui::Ui,
    p: &Palette,
    tone: Tone,
    text: &str,
    trailing: Option<&mut dyn FnMut(&mut egui::Ui)>,
) {
    let (fg, bg) = match tone {
        Tone::Error => (p.red, p.red_tint),
        Tone::Paused => (p.amber, p.amber_tint),
        Tone::Agent => (p.sky, p.sky_tint),
        _ => (p.accent, p.accent_tint),
    };
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(theme::R_MD))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, fg);
                ui.add(
                    egui::Label::new(egui::RichText::new(text).color(if p.dark {
                        p.text
                    } else {
                        fg
                    }))
                    .wrap(),
                );
                if let Some(t) = trailing {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| t(ui));
                }
            });
        });
}

/// Segmented tab control.
pub(super) fn segmented<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut T,
    items: &[(T, &str)],
) -> bool {
    let mut changed = false;
    egui::Frame::NONE
        .fill(if p.dark {
            theme::INK_850
        } else {
            Color32::from_rgb(0xE8, 0xED, 0xF3)
        })
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(theme::R_SM + 1))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (v, label) in items {
                    let on = *value == *v;
                    let galley = ui.painter().layout_no_wrap(
                        label.to_string(),
                        theme::strong(12.5),
                        if on { p.text } else { p.muted },
                    );
                    let (r, resp) = ui.allocate_exact_size(
                        egui::vec2(galley.size().x + 24.0, 28.0),
                        Sense::click(),
                    );
                    if on {
                        ui.painter().rect_filled(
                            r,
                            CornerRadius::same(5),
                            if p.dark {
                                theme::INK_700
                            } else {
                                Color32::WHITE
                            },
                        );
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, CornerRadius::same(5), p.raised);
                    }
                    ui.painter()
                        .galley(r.center() - galley.size() / 2.0, galley, p.text);
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        && !on
                    {
                        *value = *v;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Opens the Windows file picker on a helper thread and reports the chosen APK.
fn pick_apk_async(evt_tx: Sender<WorkerEvent>, serials: Vec<String>) {
    thread::spawn(move || {
        if let Some(path) = open_file_dialog("Android app (*.apk)", "*.apk", "Choose an app to install") {
            let _ = evt_tx.send(WorkerEvent::ApkChosen { serials, path });
        }
    });
}

/// Shows the Windows "Open" file picker (blocks until it closes; call it off the UI thread).
#[cfg(windows)]
pub(super) fn open_file_dialog(filter_name: &str, pattern: &str, title: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut filter: Vec<u16> = Vec::new();
    for part in [filter_name, pattern] {
        filter.extend(part.encode_utf16());
        filter.push(0);
    }
    filter.push(0);
    let mut buf = vec![0u16; 4096];
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: all pointers reference live, NUL-terminated buffers for the call's duration.
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

#[cfg(not(windows))]
pub(super) fn open_file_dialog(_filter_name: &str, _pattern: &str, _title: &str) -> Option<PathBuf> {
    None
}

/// How long a copied PIN or note stays on the clipboard.
#[cfg(windows)]
const SECRET_CLIPBOARD_SECS: u64 = 30;

/// Copies a PIN or note so it stays on this PC: Windows leaves it out of clipboard history
/// (Win+V) and cloud clipboard sync, and it's cleared after 30 s if it's still there.
/// `false` if the clipboard couldn't be set.
#[cfg(windows)]
fn copy_secret(_ctx: &egui::Context, text: &str) -> bool {
    if !secret_clipboard::set(text) {
        return false;
    }
    let text = text.to_string();
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_secs(SECRET_CLIPBOARD_SECS));
        secret_clipboard::clear_if_holds(&text);
    });
    true
}

#[cfg(not(windows))]
fn copy_secret(ctx: &egui::Context, text: &str) -> bool {
    ctx.copy_text(text.to_string());
    true
}

/// The toast after starting mirroring: what started, and only the counts that aren't zero,
/// such as "Mirroring 3 phones" or "Mirroring 2 phones, 1 already running, 1 failed".
pub(super) fn mirror_start_summary(started: usize, running: usize, failed: usize, h264: usize) -> String {
    let phones = |n: usize| if n == 1 { "1 phone".to_string() } else { format!("{n} phones") };
    let mut parts = Vec::new();
    if started > 0 {
        parts.push(format!("Mirroring {}", phones(started)));
    }
    if running > 0 {
        parts.push(if parts.is_empty() {
            format!("{} already mirroring", phones(running))
        } else {
            format!("{running} already running")
        });
    }
    if failed > 0 {
        parts.push(if parts.is_empty() {
            format!("Couldn't start {}", phones(failed))
        } else {
            format!("{failed} failed")
        });
    }
    let mut text = if parts.is_empty() { "No phones to mirror".to_string() } else { parts.join(", ") };
    if h264 > 0 {
        text.push_str(&format!(" ({h264} switched to H.264: no H.265 on the phone)"));
    }
    text
}

#[cfg(windows)]
mod secret_clipboard {
    use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
        SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};

    /// `CF_UNICODETEXT` (in `Win32_System_Ole`, which this crate doesn't otherwise need).
    const CF_UNICODETEXT: u32 = 13;

    /// Holds the clipboard open; closes it when dropped.
    struct Open;

    impl Open {
        /// Another app may hold the clipboard for a moment: try for about half a second.
        fn new() -> Option<Self> {
            for _ in 0..25 {
                // SAFETY: plain Win32 call; a null owner is allowed.
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Some(Self);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            None
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: the clipboard was opened by `Open::new` on this thread.
            unsafe { CloseClipboard() };
        }
    }

    fn format(name: &str) -> u32 {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated and lives for the call.
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }

    /// Hands `bytes` to the clipboard as `fmt`. The clipboard must be open.
    fn put(fmt: u32, bytes: &[u8]) -> bool {
        if fmt == 0 {
            return false;
        }
        // SAFETY: the block is allocated with room for `bytes`, filled while locked, and
        // freed again only when the clipboard didn't take it.
        unsafe {
            let mem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            if mem.is_null() {
                return false;
            }
            let p = GlobalLock(mem) as *mut u8;
            if p.is_null() {
                GlobalFree(mem);
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            GlobalUnlock(mem);
            if SetClipboardData(fmt, mem).is_null() {
                GlobalFree(mem);
                return false;
            }
        }
        true
    }

    fn utf16_bytes(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|u| u.to_le_bytes())
            .collect()
    }

    /// Puts `text` on the clipboard, marked as not for clipboard history, cloud sync or
    /// clipboard monitors.
    pub fn set(text: &str) -> bool {
        let Some(_open) = Open::new() else {
            return false;
        };
        // SAFETY: the clipboard is open.
        if unsafe { EmptyClipboard() } == 0 {
            return false;
        }
        let zero = 0u32.to_le_bytes();
        // The "keep private" formats go first, so nothing that reacts to the text sees it
        // without them.
        put(format("ExcludeClipboardContentFromMonitorProcessing"), &zero);
        put(format("CanIncludeInClipboardHistory"), &zero);
        put(format("CanUploadToCloudClipboard"), &zero);
        put(CF_UNICODETEXT, &utf16_bytes(text))
    }

    /// The clipboard's text, if it has any. The clipboard must be open.
    fn text() -> Option<String> {
        // SAFETY: the handle belongs to the clipboard; it's read only while locked, within
        // `GlobalSize`, and not kept.
        unsafe {
            let mem = GetClipboardData(CF_UNICODETEXT);
            if mem.is_null() {
                return None;
            }
            let units = GlobalSize(mem) / 2;
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(p, units);
            let len = all.iter().position(|&c| c == 0).unwrap_or(units);
            let s = String::from_utf16_lossy(&all[..len]);
            GlobalUnlock(mem);
            Some(s)
        }
    }

    /// Empties the clipboard if it still holds `copied` (nothing else was copied since).
    pub fn clear_if_holds(copied: &str) {
        let Some(_open) = Open::new() else {
            return;
        };
        if text().as_deref() == Some(copied) {
            // SAFETY: the clipboard is open.
            unsafe { EmptyClipboard() };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn utf16_is_nul_terminated() {
            assert_eq!(utf16_bytes("1é"), vec![0x31, 0, 0xE9, 0, 0, 0]);
        }

        /// Uses the real clipboard and puts back the text that was there:
        /// `cargo test --bin mirrorpilot-gui secret_clipboard -- --ignored`.
        #[test]
        #[ignore]
        fn sets_private_text_and_clears_it() {
            let before = Open::new().and_then(|_o| text());
            assert!(set("4821 test"));
            {
                let _o = Open::new().unwrap();
                assert_eq!(text().as_deref(), Some("4821 test"));
                for name in [
                    "ExcludeClipboardContentFromMonitorProcessing",
                    "CanIncludeInClipboardHistory",
                    "CanUploadToCloudClipboard",
                ] {
                    // SAFETY: the clipboard is open.
                    assert!(!unsafe { GetClipboardData(format(name)) }.is_null(), "{name} missing");
                }
            }
            clear_if_holds("something else");
            assert_eq!(Open::new().and_then(|_o| text()).as_deref(), Some("4821 test"));
            clear_if_holds("4821 test");
            assert_eq!(Open::new().and_then(|_o| text()), None);
            if let Some(b) = before {
                let _o = Open::new().unwrap();
                // SAFETY: the clipboard is open.
                unsafe { EmptyClipboard() };
                put(CF_UNICODETEXT, &utf16_bytes(&b));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mirror_start_summary;

    #[test]
    fn mirror_toast_names_only_what_happened() {
        assert_eq!(mirror_start_summary(3, 0, 0, 0), "Mirroring 3 phones");
        assert_eq!(mirror_start_summary(1, 0, 0, 0), "Mirroring 1 phone");
        assert_eq!(mirror_start_summary(2, 1, 1, 0), "Mirroring 2 phones, 1 already running, 1 failed");
        assert_eq!(mirror_start_summary(0, 2, 0, 0), "2 phones already mirroring");
        assert_eq!(mirror_start_summary(0, 0, 1, 0), "Couldn't start 1 phone");
        assert_eq!(mirror_start_summary(0, 1, 2, 0), "1 phone already mirroring, 2 failed");
        assert_eq!(mirror_start_summary(0, 0, 0, 0), "No phones to mirror");
        assert_eq!(
            mirror_start_summary(2, 0, 0, 1),
            "Mirroring 2 phones (1 switched to H.264: no H.265 on the phone)"
        );
    }
}

//! Automations screen: routine list, step builder, macro recorder, run log.

use super::*;
use crate::icons::Icon;
use crate::theme;
use crate::widgets::{Btn, Kind};
impl MirrorApp {
    pub(super) fn render_automations_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let is_recording = self.sync_ctrl.is_recording();

        if self.automations.is_empty() {
            self.automations.push(Automation {
                id: format!("auto-{}", now_ms_id()),
                name: "My Automation".to_string(),
                description: String::new(),
                repeat: 1,
                schedule_mins: 0,
                excluded_serials: Vec::new(),
                display: Default::default(),
                steps: Vec::new(),
            });
            self.selected_auto_idx = 0;
            self.persist_automations();
        }
        if self.selected_auto_idx >= self.automations.len() {
            self.selected_auto_idx = self.automations.len() - 1;
        }
        let targets = self.selected_automation_targets();

        // Row 1: Automation selector + New / Duplicate / Delete
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Automation")
                    .size(12.0)
                    .color(theme::cur().faint),
            );
            let current_name = self.automations[self.selected_auto_idx].name.clone();
            let shown_idx = self.selected_auto_idx;
            egui::ComboBox::from_id_salt("automation_picker")
                .selected_text(current_name)
                .width(235.0)
                .show_ui(ui, |ui| {
                    for idx in 0..self.automations.len() {
                        let lbl = format!(
                            "{} ({} steps)",
                            self.automations[idx].name,
                            self.automations[idx].steps.len()
                        );
                        ui.selectable_value(&mut self.selected_auto_idx, idx, lbl);
                    }
                });
            if self.selected_auto_idx != shown_idx {
                // Switching automations: save the one just edited first.
                self.flush_automations();
            }

            if Btn::secondary("New")
                .icon(Icon::Plus)
                .small()
                .enabled(!self.auto_running)
                .show(ui)
                .clicked()
            {
                let n = self.automations.len() + 1;
                self.automations.push(Automation {
                    id: format!("auto-{}", now_ms_id()),
                    name: format!("Custom Routine {n}"),
                    description: String::new(),
                    repeat: 1,
                    schedule_mins: 0,
                    excluded_serials: Vec::new(),
                    display: Default::default(),
                    steps: Vec::new(),
                });
                self.selected_auto_idx = self.automations.len() - 1;
                self.persist_automations();
            }

            if Btn::secondary("Duplicate")
                .small()
                .enabled(!self.auto_running)
                .show(ui)
                .clicked()
            {
                let mut cloned = self.automations[self.selected_auto_idx].clone();
                cloned.id = format!("auto-{}", now_ms_id());
                cloned.name = format!("{} (Copy)", cloned.name);
                self.automations.push(cloned);
                self.selected_auto_idx = self.automations.len() - 1;
                self.persist_automations();
            }

            if Btn::secondary("Export")
                .small()
                .enabled(!self.auto_running)
                .show(ui)
                .on_hover_text("Copy this automation as shareable JSON to clipboard")
                .clicked()
            {
                // A shared copy never carries a custom Unlock PIN.
                let shared = adb_mirror::automation::without_pins(
                    std::slice::from_ref(&self.automations[self.selected_auto_idx]),
                    adb_mirror::automation::HIDDEN_PIN,
                );
                if let Ok(json) = serde_json::to_string_pretty(&shared[0]) {
                    ctx.copy_text(json);
                    self.set_toast(true, "Copied automation JSON to clipboard");
                }
            }

            if Btn::secondary("Import")
                .small()
                .enabled(!self.auto_running)
                .show(ui)
                .on_hover_text("Import a shared automation JSON")
                .clicked()
            {
                self.show_import_box = !self.show_import_box;
            }

            if self.automations.len() > 1
                && Btn::new(Kind::Danger, "Delete")
                    .small()
                    .enabled(!self.auto_running)
                    .show(ui)
                    .clicked()
            {
                let id = self.automations[self.selected_auto_idx].id.clone();
                ctx.data_mut(|d| d.insert_temp(confirm_delete_id(), id));
            }
        });

        ui.add_space(8.0);

        // Asks before deleting; the question goes away when another automation is picked.
        let pending_delete: Option<String> = ctx.data(|d| d.get_temp(confirm_delete_id()));
        if let Some(pending) = pending_delete {
            let current = &self.automations[self.selected_auto_idx];
            if current.id != pending || self.auto_running || self.automations.len() < 2 {
                ctx.data_mut(|d| d.remove::<String>(confirm_delete_id()));
            } else {
                let question = format!(
                    "Delete '{}' and its {} step(s)? You can't undo this here.",
                    current.name.trim(),
                    current.steps.len()
                );
                let mut answer: Option<bool> = None;
                egui::Frame::NONE
                    .fill(theme::cur().card)
                    .stroke(egui::Stroke::new(1.0_f32, theme::cur().red))
                    .corner_radius(7.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(question).size(11.5));
                            if Btn::new(Kind::Danger, "Delete").small().show(ui).clicked() {
                                answer = Some(true);
                            }
                            if Btn::secondary("Keep it").small().show(ui).clicked() {
                                answer = Some(false);
                            }
                        });
                    });
                ui.add_space(6.0);
                if let Some(delete) = answer {
                    ctx.data_mut(|d| d.remove::<String>(confirm_delete_id()));
                    if delete {
                        let name = self.automations.remove(self.selected_auto_idx).name;
                        if self.selected_auto_idx >= self.automations.len() {
                            self.selected_auto_idx = self.automations.len() - 1;
                        }
                        self.persist_automations();
                        self.set_toast(true, format!("Deleted '{}'", name.trim()));
                    }
                }
            }
        }

        if self.show_import_box {
            egui::Frame::NONE
                .fill(theme::cur().card)
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    egui::Color32::from_rgb(56, 189, 248),
                ))
                .corner_radius(7.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Paste Automation JSON:").size(11.5));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.import_json_text)
                                .hint_text("{\"id\":..., \"name\":..., \"steps\":[...]}")
                                .desired_width((ui.available_width() - 240.0).max(160.0)),
                        );
                        if ui.button("Import Now").clicked() {
                            let text = self.import_json_text.clone();
                            if self.import_automations_json(&text) {
                                self.import_json_text.clear();
                            }
                        }
                        if ui
                            .button("From file…")
                            .on_hover_text("Pick a .json file: one exported automation, or a whole automations.json")
                            .clicked()
                        {
                            pick_import_file_async(ctx.clone());
                        }
                    });
                });
            ui.add_space(6.0);
        }
        let picked = IMPORT_FILE.lock().ok().and_then(|mut slot| slot.take());
        match picked {
            Some(Ok(text)) => {
                self.import_automations_json(&text);
            }
            Some(Err(e)) => self.set_toast(false, e),
            None => {}
        }

        // Row 2: Selected Routine Header (Name, Repeat, Schedule, Record, Run/Stop)
        let mut modified = false;
        let mut want_start_run = false;
        let mut want_stop_run = false;
        let mut want_toggle_record = false;

        egui::Frame::NONE
            .fill(theme::cur().card)
            .stroke(egui::Stroke::new(
                1.0_f32,
                if is_recording {
                    theme::cur().red
                } else if self.auto_running {
                    theme::cur().accent
                } else {
                    theme::cur().border
                },
            ))
            .corner_radius(9.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let auto = &mut self.automations[self.selected_auto_idx];

                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Name").size(11.5));
                    if ui
                        .add_enabled(
                            !self.auto_running,
                            egui::TextEdit::singleline(&mut auto.name).desired_width(175.0),
                        )
                        .changed()
                    {
                        modified = true;
                    }

                    ui.label(egui::RichText::new("Repeat").size(11.5));
                    egui::ComboBox::from_id_salt("repeat_combo")
                        .selected_text(format!("{}x", auto.repeat.max(1)))
                        .width(56.0)
                        .show_ui(ui, |ui| {
                            for n in [1u32, 2, 3, 5, 10, 20] {
                                if ui
                                    .selectable_value(&mut auto.repeat, n, format!("{n}x"))
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                        });

                    ui.label(egui::RichText::new("Run every").size(11.5));
                    let sched_lbl = if auto.schedule_mins == 0 {
                        "Off".to_string()
                    } else {
                        format!("{}m", auto.schedule_mins)
                    };
                    egui::ComboBox::from_id_salt("sched_combo")
                        .selected_text(sched_lbl)
                        .width(54.0)
                        .show_ui(ui, |ui| {
                            for (mins, lbl) in [
                                (0u32, "Off"),
                                (5, "5m"),
                                (15, "15m"),
                                (30, "30m"),
                                (60, "60m"),
                            ] {
                                if ui
                                    .selectable_value(&mut auto.schedule_mins, mins, lbl)
                                    .changed()
                                {
                                    modified = true;
                                    if mins > 0 {
                                        self.schedule_last_run
                                            .insert(auto.id.clone(), Instant::now());
                                    } else {
                                        self.schedule_last_run.remove(&auto.id);
                                    }
                                }
                            }
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.auto_running {
                            if Btn::new(Kind::Danger, "Stop").icon(Icon::Stop).show(ui).clicked() {
                                want_stop_run = true;
                            }
                        } else {
                            let run_label = match targets.len() {
                                0 => "Run".to_string(),
                                1 => "Run on 1 phone".to_string(),
                                n => format!("Run on {n} phones"),
                            };
                            if Btn::primary(&run_label)
                                .icon(Icon::Play)
                                .enabled(!targets.is_empty() && !is_recording)
                                .show(ui)
                                .on_hover_text("Runs every step on the phones ticked under \"Run on\", all at once")
                                .clicked()
                            {
                                want_start_run = true;
                            }
                        }
                        let rec = if is_recording {
                            Btn::new(Kind::Danger, "Stop recording").icon(Icon::Stop)
                        } else {
                            Btn::secondary("Record").icon(Icon::Camera)
                        };
                        if rec
                            .enabled(!self.auto_running)
                            .show(ui)
                            .on_hover_text(
                                "Click Record, then tap, swipe, scroll or type in any mirrored phone window to capture steps",
                            )
                            .clicked()
                        {
                            want_toggle_record = true;
                        }
                    });
                });
                if auto.name.trim().is_empty() {
                    ui.label(
                        egui::RichText::new("Give the automation a name.")
                            .size(11.0)
                            .color(theme::cur().red),
                    );
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Description").size(11.5));
                    if ui
                        .add_enabled(
                            !self.auto_running,
                            egui::TextEdit::singleline(&mut auto.description)
                                .hint_text("What it does, for you and anyone you share it with (optional)")
                                .desired_width(ui.available_width()),
                        )
                        .changed()
                    {
                        modified = true;
                    }
                });

                if is_recording {
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new(
                            "Recording. Use any mirrored phone window: tap, swipe, scroll, type; right-click for Back, middle-click for Home. Steps appear below as you go.",
                        )
                        .size(11.0)
                        .color(theme::cur().red),
                    );
                } else if let Some((loop_i, step_i, ref summary)) = self.auto_active_step {
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Running: round {loop_i} of {} · step {} · {summary}",
                            auto.repeat.max(1),
                            step_i + 1
                        ))
                        .size(11.5)
                        .color(theme::cur().accent),
                    );
                }
            });

        if want_stop_run {
            self.auto_cancel.store(true, Ordering::Relaxed);
        }
        if want_start_run {
            self.start_selected_automation(ctx);
        }
        if want_toggle_record {
            let next = !is_recording;
            self.push_sync_targets();
            self.sync_ctrl.set_recording(next);
            if next {
                self.set_toast(
                    true,
                    "Recording started — use any mirrored phone window to capture steps",
                );
            } else {
                let remaining = self.sync_ctrl.drain_recorded_steps();
                if !remaining.is_empty() {
                    self.automations[self.selected_auto_idx]
                        .steps
                        .extend(remaining);
                    modified = true;
                }
                self.set_toast(true, "Recording stopped and saved.");
            }
        }

        ui.add_space(6.0);

        // Row 2.5: Per-Automation Device Selector ("Run on")
        let online_devices: Vec<(String, String)> = self
            .devices
            .iter()
            .filter(|d| d.online)
            .map(|d| (d.serial.clone(), d.display_name()))
            .collect();
        // The screen choice shows only where it matters: a phone shows a second screen, or
        // this automation already has a choice.
        let second_screen_open = self
            .devices
            .iter()
            .any(|d| d.online && d.second_screen.is_some());

        egui::Frame::NONE
            .fill(theme::cur().card)
            .stroke(egui::Stroke::new(1.0_f32, theme::cur().border))
            .corner_radius(7.0)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("Run on")
                            .size(11.5)
                            .strong()
                            .color(theme::cur().faint),
                    );
                    if online_devices.is_empty() {
                        ui.label(
                            egui::RichText::new("No phones online")
                                .size(11.0)
                                .color(theme::cur().faint),
                        );
                    } else {
                        let auto = &mut self.automations[self.selected_auto_idx];
                        if Btn::secondary("All")
                            .small()
                            .enabled(!self.auto_running)
                            .show(ui)
                            .clicked()
                        {
                            auto.excluded_serials.clear();
                            modified = true;
                        }
                        if Btn::secondary("None")
                            .small()
                            .enabled(!self.auto_running)
                            .show(ui)
                            .clicked()
                        {
                            auto.excluded_serials =
                                online_devices.iter().map(|(s, _)| s.clone()).collect();
                            modified = true;
                        }
                        ui.separator();
                        for (serial, name) in &online_devices {
                            let mut checked = !auto.excluded_serials.contains(serial);
                            if ui
                                .add_enabled(
                                    !self.auto_running,
                                    egui::Checkbox::new(&mut checked, name),
                                )
                                .on_hover_text(serial)
                                .changed()
                            {
                                if checked {
                                    auto.excluded_serials.retain(|s| s != serial);
                                } else if !auto.excluded_serials.contains(serial) {
                                    auto.excluded_serials.push(serial.clone());
                                }
                                modified = true;
                            }
                        }
                    }
                    let auto = &mut self.automations[self.selected_auto_idx];
                    if second_screen_open || !auto.display.is_auto() {
                        ui.separator();
                        ui.label(egui::RichText::new("Screen").size(11.5).strong().color(theme::cur().faint));
                        ui.add_enabled_ui(!self.auto_running, |ui| {
                            egui::ComboBox::from_id_salt("auto_display_combo")
                                .selected_text(auto.display.label())
                                .show_ui(ui, |ui| {
                                    for t in adb_mirror::display::DisplayTarget::ALL {
                                        if ui.selectable_value(&mut auto.display, t, t.label()).changed() {
                                            modified = true;
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("For phones whose mirror shows a second screen: which screen the steps act on");
                        });
                    }
                });
            });

        ui.add_space(6.0);

        // Row 3: "+ Add Step" plain-English visual chip palette
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Add a step")
                    .size(11.5)
                    .strong()
                    .color(theme::cur().faint),
            );
            let mut add_step: Option<AutomationStep> = None;
            let enabled = !self.auto_running;

            if Btn::secondary("Unlock").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text(
                    "Wake screen, swipe up, and automatically enter each phone's saved Note/PIN if locked",
                )
                .clicked()
            {
                add_step = Some(AutomationStep::Unlock { pin: String::new() });
            }

            if Btn::secondary("Website").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::OpenUrl {
                    url: "https://www.google.com".to_string(),
                    browser: "chrome".to_string(),
                });
            }
            if Btn::secondary("App or game").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::LaunchApp {
                    package: "com.android.chrome".to_string(),
                });
            }
            if Btn::secondary("Tap text").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::TapText {
                    query: "Continue".to_string(),
                    exact: false,
                });
            }
            if Btn::secondary("Tap if shown").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Optional conditional tap: taps if visible on screen, skips cleanly if absent (great for popups)")
                .clicked()
            {
                add_step = Some(AutomationStep::IfTextTap {
                    query: "Skip".to_string(),
                    exact: false,
                });
            }
            if Btn::secondary("Wait for text").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::WaitText {
                    query: "Loaded".to_string(),
                    timeout_secs: 12,
                });
            }
            if Btn::secondary("Scroll").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::Scroll {
                    direction: "up".to_string(),
                });
            }
            if Btn::secondary("Type").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::TypeText {
                    text: "hello".to_string(),
                });
            }
            if Btn::secondary("Key").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::PressKey {
                    keycode: "HOME".to_string(),
                });
            }
            if Btn::secondary("Wait").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::Wait { ms: 1000 });
            }
            if Btn::secondary("Screenshot").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .clicked()
            {
                add_step = Some(AutomationStep::Screenshot);
            }
            if Btn::secondary("Tap picture").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Wait for a button or icon to appear, then tap it. You cut the picture out of a phone screenshot.")
                .clicked()
            {
                add_step = Some(AutomationStep::TapImage {
                    image: self.pictures.first().cloned().unwrap_or_default(),
                    timeout_secs: 10,
                    optional: false,
                    matching: Default::default(),
                });
            }
            if Btn::secondary("Watch picture").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Like Tap picture, but looks many times a second and taps at once: for things that are on screen only briefly. Fastest with the phone's mirror open.")
                .clicked()
            {
                add_step = Some(AutomationStep::WatchImage {
                    image: self.pictures.first().cloned().unwrap_or_default(),
                    timeout_secs: 60,
                    optional: false,
                    keep_tapping: false,
                    matching: Default::default(),
                });
            }
            if Btn::secondary("If picture shown").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Adds an If and its End if. The steps between them run only on the phones where the picture shows within a few seconds. Add an Else for the other phones.")
                .clicked()
            {
                add_step = Some(AutomationStep::IfImage {
                    image: self.pictures.first().cloned().unwrap_or_default(),
                    wait_secs: 3,
                });
            }
            if Btn::secondary("If text shown").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Adds an If and its End if. The steps between them run only on the phones where the text shows within a few seconds.")
                .clicked()
            {
                add_step = Some(AutomationStep::IfText {
                    query: "Claim".to_string(),
                    exact: false,
                    wait_secs: 3,
                });
            }
            if Btn::secondary("Else").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Inside an If: the steps after Else run on the phones where the If didn't show.")
                .clicked()
            {
                add_step = Some(AutomationStep::Else);
            }
            if Btn::secondary("End if").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Ends an If: every phone carries on with the steps after it.")
                .clicked()
            {
                add_step = Some(AutomationStep::EndIf);
            }
            if Btn::secondary("Wait until picture gone").icon(Icon::Plus).small().enabled(enabled).show(ui)
                .on_hover_text("Waits until a picture is no longer on screen, such as a loading circle or a popup that closes by itself.")
                .clicked()
            {
                add_step = Some(AutomationStep::WaitImageGone {
                    image: self.pictures.first().cloned().unwrap_or_default(),
                    timeout_secs: 10,
                    optional: false,
                });
            }

            if let Some(first_online) = targets.first().cloned() {
                if Btn::new(Kind::Ghost, "Load apps from phone").small().enabled(enabled).show(ui)
                    .on_hover_text("Load installed app/game package names from your connected phone")
                    .clicked()
                {
                    self.send(WorkerCmd::LoadPackages(first_online));
                }
            }

            if let Some(step) = add_step {
                let steps = &mut self.automations[self.selected_auto_idx].steps;
                // An If comes with its End if; move steps in between them with the arrows.
                let opens_block = step.starts_block();
                steps.push(step);
                if opens_block {
                    steps.push(AutomationStep::EndIf);
                }
                modified = true;
            }
        });

        ui.add_space(8.0);

        // Row 4: Visual Step Cards List
        let active_step_idx = self.auto_active_step.as_ref().map(|(_, idx, _)| *idx);
        let mut move_up: Option<usize> = None;
        let mut move_down: Option<usize> = None;
        let mut remove_idx: Option<usize> = None;
        let mut duplicate_idx: Option<usize> = None;
        let mut detect_app_for_step: Option<usize> = None;
        let mut capture_for_step: Option<usize> = None;
        let pkgs = self.installed_packages.clone();
        let pictures = self.pictures.clone();

        let step_count = self.automations[self.selected_auto_idx].steps.len();

        egui::ScrollArea::vertical()
            .id_salt("automation_steps_scroll")
            .show(ui, |ui| {
                if step_count == 0 {
                    ui.vertical_centered(|ui| {
                        ui.add_space(36.0);
                        ui.label(
                            egui::RichText::new("No steps yet")
                                .size(15.0)
                                .strong()
                                .color(theme::cur().text),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "Add a step above, or click Record and use a mirrored phone window.",
                            )
                            .size(12.0)
                            .color(theme::cur().faint),
                        );
                    });
                } else {
                    let depths = adb_mirror::automation::block_depths(&self.automations[self.selected_auto_idx].steps);
                    let block_issues = adb_mirror::automation::block_problems(&self.automations[self.selected_auto_idx].steps);
                    let steps = &mut self.automations[self.selected_auto_idx].steps;
                    for (idx, step) in steps.iter_mut().enumerate() {
                        let depth = depths.get(idx).copied().unwrap_or(0).min(MAX_SHOWN_DEPTH);
                        let is_active = active_step_idx == Some(idx);
                        let border = if is_active {
                            theme::cur().accent
                        } else {
                            theme::cur().border
                        };
                        let bg = if is_active {
                            theme::cur().accent_tint
                        } else {
                            theme::cur().card
                        };

                        let card = egui::Frame::NONE
                            .fill(bg)
                            .stroke(egui::Stroke::new(1.0_f32, border))
                            .corner_radius(8.0)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .outer_margin(egui::Margin { left: (depth as f32 * BLOCK_INDENT) as i8, ..Default::default() })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("{}.", idx + 1))
                                            .strong()
                                            .size(12.0)
                                            .color(theme::cur().faint),
                                    );
                                    badge(
                                        ui,
                                        step.kind_label(),
                                        step_badge_color(step),
                                    );

                                    ui.add_enabled_ui(!self.auto_running, |ui| {
                                        let (chg, want_detect, want_capture) =
                                            render_step_editor(ui, idx, step, &pkgs, &pictures);
                                        modified |= chg;
                                        if want_detect {
                                            detect_app_for_step = Some(idx);
                                        }
                                        if want_capture {
                                            capture_for_step = Some(idx);
                                        }
                                    });

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if Btn::new(Kind::Ghost, "✕").small().enabled(!self.auto_running).show(ui).on_hover_text("Remove step")
                                                .clicked()
                                            {
                                                remove_idx = Some(idx);
                                            }
                                            if Btn::new(Kind::Ghost, "Duplicate").small().enabled(!self.auto_running).show(ui).on_hover_text("Duplicate step: adds a copy right below it")
                                                .clicked()
                                            {
                                                duplicate_idx = Some(idx);
                                            }
                                            if idx + 1 < step_count
                                                && Btn::new(Kind::Ghost, "↓").small().enabled(!self.auto_running).show(ui).on_hover_text("Move down")
                                                    .clicked()
                                            {
                                                move_down = Some(idx);
                                            }
                                            if idx > 0
                                                && Btn::new(Kind::Ghost, "↑").small().enabled(!self.auto_running).show(ui).on_hover_text("Move up")
                                                    .clicked()
                                            {
                                                move_up = Some(idx);
                                            }
                                        },
                                    );
                                });
                                if let Some(problem) = adb_mirror::automation::step_problem(step) {
                                    ui.label(
                                        egui::RichText::new(problem)
                                            .size(11.0)
                                            .color(theme::cur().red),
                                    );
                                }
                                for (_, problem) in block_issues.iter().filter(|(at, _)| *at == idx) {
                                    ui.label(
                                        egui::RichText::new(*problem)
                                            .size(11.0)
                                            .color(theme::cur().red),
                                    );
                                }
                            });
                        // Steps inside an If: a rule on the left for each block they're in,
                        // reaching up to the step above so the block reads as one piece.
                        let rect = card.response.rect;
                        let gap = 5.0 + ui.spacing().item_spacing.y;
                        for level in 0..depth {
                            let x = rect.left() + BLOCK_INDENT * level as f32 + BLOCK_INDENT / 2.0;
                            ui.painter().vline(
                                x,
                                (rect.top() - gap)..=rect.bottom(),
                                egui::Stroke::new(2.0_f32, theme::cur().border),
                            );
                        }
                        ui.add_space(5.0);
                    }
                }

                // Recent Run Log
                if !self.auto_run_logs.is_empty() {
                    ui.add_space(8.0);
                    egui::Frame::NONE
                        .fill(theme::cur().card)
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            theme::cur().border,
                        ))
                        .corner_radius(7.0)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                egui::RichText::new("Last run")
                                    .size(11.5)
                                    .strong()
                                    .color(theme::cur().text),
                            );
                            for entry in self.auto_run_logs.iter().rev().take(8).rev() {
                                let color = if entry.ok {
                                    theme::cur().accent
                                } else {
                                    theme::cur().red
                                };
                                let tag = if entry.ok { "\u{2713}" } else { "!" };
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{tag} round {} · step {} · {} · {}",
                                        entry.loop_index,
                                        entry.step_index + 1,
                                        entry.step_summary,
                                        entry.detail
                                    ))
                                    .size(10.5)
                                    .color(color),
                                );
                            }
                        });
                }
            });

        if let Some(step_idx) = capture_for_step {
            match targets.first() {
                Some(serial) => self.start_picture_capture(step_idx, serial.clone()),
                None => self.set_toast(false, "Connect a phone showing the button first."),
            }
        }
        if let Some(step_idx) = detect_app_for_step {
            if targets.is_empty() {
                self.set_toast(
                    false,
                    "Connect and unlock a phone with the app/game open first.",
                );
            } else {
                self.send(WorkerCmd::DetectOpenApp {
                    serials: targets,
                    auto_idx: self.selected_auto_idx,
                    step_idx,
                });
            }
        }
        let steps = &mut self.automations[self.selected_auto_idx].steps;
        if let Some(i) = move_up {
            steps.swap(i, i - 1);
            modified = true;
        }
        if let Some(i) = move_down {
            steps.swap(i, i + 1);
            modified = true;
        }
        if let Some(i) = remove_idx {
            steps.remove(i);
            modified = true;
        }
        if let Some(i) = duplicate_idx {
            let copy = steps[i].clone();
            steps.insert(i + 1, copy);
            modified = true;
        }
        if modified {
            // Saved when the edit ends (`save_automations_when_idle`), not every frame.
            self.automations_dirty = Some(Instant::now());
        }
    }
}

impl MirrorApp {
    /// Adds the automations in `text`: one exported automation, a list of them, or a whole
    /// automations.json. Each gets a new id. Returns true when something was imported.
    fn import_automations_json(&mut self, text: &str) -> bool {
        let text = text.trim().trim_start_matches('\u{feff}');
        let parsed: Result<Vec<Automation>, String> = match serde_json::from_str::<Automation>(text) {
            Ok(one) => Ok(vec![one]),
            Err(e) => serde_json::from_str::<Vec<Automation>>(text)
                .or_else(|_| {
                    serde_json::from_str::<adb_mirror::automation::AutomationStore>(text)
                        .map(|store| store.automations)
                })
                .map_err(|_| format!("Invalid JSON: {e}")),
        };
        let list = match parsed {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => {
                self.set_toast(false, "That file has no automations in it.");
                return false;
            }
            Err(e) => {
                self.set_toast(false, e);
                return false;
            }
        };
        let base = now_ms_id();
        let count = list.len();
        let first_name = list[0].name.clone();
        for (i, mut auto) in list.into_iter().enumerate() {
            auto.id = format!("auto-{}", base + i as u128);
            if auto.schedule_mins > 0 {
                self.schedule_last_run.insert(auto.id.clone(), Instant::now());
            }
            self.automations.push(auto);
        }
        self.selected_auto_idx = self.automations.len() - count;
        self.persist_automations();
        self.show_import_box = false;
        if count == 1 {
            self.set_toast(true, format!("Imported '{first_name}'"));
        } else {
            self.set_toast(true, format!("Imported {count} automations"));
        }
        true
    }
}

/// Egui memory key for the automation waiting for "Delete?" to be answered.
fn confirm_delete_id() -> egui::Id {
    egui::Id::new("automations-confirm-delete")
}

/// Text of the .json file picked for import, handed from the file picker's thread.
static IMPORT_FILE: std::sync::Mutex<Option<Result<String, String>>> = std::sync::Mutex::new(None);

/// Opens the Windows file picker on a helper thread; the chosen file's text lands in
/// [`IMPORT_FILE`] and is imported on the next frame.
fn pick_import_file_async(ctx: egui::Context) {
    thread::spawn(move || {
        let Some(path) = crate::devices::open_file_dialog(
            "Automation (*.json)",
            "*.json",
            "Choose an automation to import",
        ) else {
            return;
        };
        let text = match std::fs::metadata(&path) {
            Ok(m) if m.len() > 5 * 1024 * 1024 => Err("That file is too big to be an automation.".to_string()),
            _ => std::fs::read_to_string(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display())),
        };
        if let Ok(mut slot) = IMPORT_FILE.lock() {
            *slot = Some(text);
        }
        ctx.request_repaint();
    });
}

fn now_ms_id() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn step_badge_color(step: &AutomationStep) -> egui::Color32 {
    match step {
        AutomationStep::Unlock { .. } => egui::Color32::from_rgb(245, 158, 11),
        AutomationStep::OpenUrl { .. } | AutomationStep::LaunchApp { .. } => {
            egui::Color32::from_rgb(56, 189, 248)
        }
        AutomationStep::TapText { .. }
        | AutomationStep::IfTextTap { .. }
        | AutomationStep::TapPos { .. }
        | AutomationStep::TypeText { .. } => egui::Color32::from_rgb(34, 197, 94),
        AutomationStep::Scroll { .. } | AutomationStep::SwipePos { .. } => {
            egui::Color32::from_rgb(167, 139, 250)
        }
        AutomationStep::Wait { .. } | AutomationStep::WaitText { .. } => {
            egui::Color32::from_rgb(251, 191, 36)
        }
        AutomationStep::TapImage { .. } | AutomationStep::WatchImage { .. } => {
            egui::Color32::from_rgb(34, 197, 94)
        }
        AutomationStep::PressKey { .. } | AutomationStep::Screenshot => {
            egui::Color32::from_rgb(148, 163, 184)
        }
        AutomationStep::IfImage { .. }
        | AutomationStep::IfText { .. }
        | AutomationStep::Else
        | AutomationStep::EndIf => egui::Color32::from_rgb(129, 140, 248),
        AutomationStep::WaitImageGone { .. } => egui::Color32::from_rgb(251, 191, 36),
    }
}

/// The "Match" menu of a picture step: strictness, colour check and where to look.
fn picture_match_menu(ui: &mut egui::Ui, image: &str, m: &mut adb_mirror::imagematch::PictureMatch) -> bool {
    use adb_mirror::imagematch::{self, AROUND_CUT, LOOK_IN, STRICTNESS};
    let mut changed = false;
    let extras = m.check_colour as usize + m.region().is_some() as usize;
    let label = if extras > 0 {
        format!("Match: {} +{extras}", imagematch::strictness_label(m.min_score))
    } else {
        format!("Match: {}", imagematch::strictness_label(m.min_score))
    };
    let menu = ui.menu_button(label, |ui| {
        ui.label(egui::RichText::new("Match").strong());
        ui.horizontal(|ui| {
            for (name, value) in STRICTNESS {
                let tip = match name {
                    "Loose" => "Finds it even when it looks a bit different (0.70). Can tap the wrong thing.",
                    "Strict" => "Only when it looks almost exactly the same (0.90).",
                    _ => "The usual (0.80).",
                };
                changed |= ui.selectable_value(&mut m.min_score, value, name).on_hover_text(tip).changed();
            }
        });
        widgets::muted(ui, "Not found? The run log says the best match and what it needs.");
        ui.add_space(4.0);
        changed |= ui
            .checkbox(&mut m.check_colour, "Check colour")
            .on_hover_text("Also compare the colour, so a red button isn't taken for a green one of the same shape. Pictures cut out before this option need cutting out again.")
            .changed();
        ui.separator();
        ui.label(egui::RichText::new("Look in").strong());
        changed |= ui.selectable_value(&mut m.region, None, "Whole screen").changed();
        for (name, r) in LOOK_IN {
            changed |= ui.selectable_value(&mut m.region, Some(r), name).changed();
        }
        // Read only while the menu is open; hidden for pictures cut out without the spot.
        let custom = m.region.filter(|r| !LOOK_IN.iter().any(|(_, p)| p == r));
        match imagematch::load_cut(image) {
            Some(cut) => {
                let around = cut.around();
                // A region from before the picture was cut out again still shows as chosen.
                let selected = custom.is_some();
                if ui.selectable_label(selected, AROUND_CUT).on_hover_text("Faster, and other spots that look alike are left out").clicked() && m.region != Some(around) {
                    m.region = Some(around);
                    changed = true;
                }
            }
            None if custom.is_some() => {
                let _ = ui.selectable_label(true, AROUND_CUT);
            }
            None => {}
        }
    });
    menu.response.on_hover_text(match m.describe() {
        Some(d) => format!("This step: {d}"),
        None => "Match strictness, colour check and where on the screen to look".to_string(),
    });
    changed
}

/// After a picture step's picture changes: a region around where the old picture was cut out
/// moves to where the new one was (or goes when that isn't known).
fn follow_cut_region(image: &str, m: &mut adb_mirror::imagematch::PictureMatch) {
    use adb_mirror::imagematch::{self, LOOK_IN};
    if m.region.is_some_and(|r| !LOOK_IN.iter().any(|(_, p)| *p == r)) {
        m.region = imagematch::load_cut(image).map(|c| c.around());
    }
}

/// How far each If block level is indented in the step list, in points.
const BLOCK_INDENT: f32 = 18.0;
/// Deeper blocks than this are drawn at this depth (the indent has to fit an `i8` margin).
const MAX_SHOWN_DEPTH: usize = 6;

/// How long an If looks before deciding; shared by the picture and text versions.
const IF_LOOK_TIP: &str = "How long to keep looking before deciding it isn't there. 0 looks once.";

/// The picture choice and Cut out… button of a picture step. Returns (changed, wants Cut out).
fn picture_picker(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    image: &mut String,
    pictures: &[String],
    cut_tip: &str,
) -> (bool, bool) {
    let mut changed = false;
    let shown = if image.is_empty() { "Choose…" } else { image.as_str() };
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown.to_string())
        .width(130.0)
        .show_ui(ui, |ui| {
            if pictures.is_empty() {
                ui.label("No pictures yet");
            }
            for name in pictures {
                changed |= ui.selectable_value(image, name.clone(), name).changed();
            }
        });
    let cut = ui.button("Cut out…").on_hover_text(cut_tip).clicked();
    (changed, cut)
}

/// The run never stops at a failed step, so "Skip if not seen" only decides how the step is marked.
const SKIP_IF_NOT_SEEN_TIP: &str = "On: a picture that doesn't show up counts as fine. Off: the step is marked failed in Last run. Either way the run carries on with the next step.";

fn render_step_editor(
    ui: &mut egui::Ui,
    idx: usize,
    step: &mut AutomationStep,
    installed_packages: &[String],
    pictures: &[String],
) -> (bool, bool, bool) {
    let mut changed = false;
    let mut want_detect_open_app = false;
    let mut want_capture = false;
    match step {
        AutomationStep::Unlock { pin } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(pin)
                        .password(true)
                        .hint_text("Auto (uses each phone's saved Note/PIN)")
                        .desired_width(245.0),
                )
                .on_hover_text(
                    "Leave blank to automatically use each device's own saved Note/PIN from the Devices tab, or type a custom PIN here",
                )
                .changed();
        }
        AutomationStep::OpenUrl { url, browser } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(url)
                        .hint_text("https://...")
                        .desired_width(210.0),
                )
                .changed();
            let b_lbl = if browser == "chrome" {
                "Chrome"
            } else {
                "Default"
            };
            egui::ComboBox::from_id_salt(("browser_cb", idx))
                .selected_text(b_lbl)
                .width(74.0)
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(browser, "chrome".to_string(), "Chrome")
                        .changed();
                    changed |= ui
                        .selectable_value(browser, String::new(), "Default")
                        .changed();
                });
        }
        AutomationStep::LaunchApp { package } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(package)
                        .hint_text("com.example.app")
                        .desired_width(165.0),
                )
                .changed();
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("Use Open App")
                            .size(10.5)
                            .color(theme::cur().accent),
                    )
                    .corner_radius(4.0),
                )
                .on_hover_text(
                    "Open the app/game on your phone first, then click here to auto-fill its exact package ID",
                )
                .clicked()
            {
                want_detect_open_app = true;
            }
            if !installed_packages.is_empty() {
                egui::ComboBox::from_id_salt(("pkg_cb", idx))
                    .selected_text("Pick...")
                    .width(64.0)
                    .show_ui(ui, |ui| {
                        for p in installed_packages {
                            if ui.selectable_label(package == p, p).clicked() {
                                *package = p.clone();
                                changed = true;
                            }
                        }
                    });
            }
        }
        AutomationStep::TapText { query, exact } | AutomationStep::IfTextTap { query, exact } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(query)
                        .hint_text("Visible button text")
                        .desired_width(180.0),
                )
                .changed();
            changed |= ui.checkbox(exact, "Exact").changed();
        }
        AutomationStep::WaitText {
            query,
            timeout_secs,
        } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(query)
                        .hint_text("Text to wait for")
                        .desired_width(165.0),
                )
                .changed();
            changed |= ui
                .add(
                    egui::DragValue::new(timeout_secs)
                        .range(1..=120)
                        .suffix("s"),
                )
                .changed();
        }
        AutomationStep::Scroll { direction } => {
            let lbl = match direction.as_str() {
                "up" => "Scroll Down (feed)",
                "down" => "Scroll Up (feed)",
                "left" => "Next Page (->)",
                "right" => "Prev Page (<-)",
                other => other,
            };
            egui::ComboBox::from_id_salt(("scroll_cb", idx))
                .selected_text(lbl)
                .width(150.0)
                .show_ui(ui, |ui| {
                    for (val, text) in [
                        ("up", "Scroll Down (feed)"),
                        ("down", "Scroll Up (feed)"),
                        ("left", "Next Page (->)"),
                        ("right", "Prev Page (<-)"),
                    ] {
                        changed |= ui
                            .selectable_value(direction, val.to_string(), text)
                            .changed();
                    }
                });
        }
        AutomationStep::TapPos { nx, ny } => {
            let mut x_pct = *nx * 100.0;
            let mut y_pct = *ny * 100.0;
            ui.label(egui::RichText::new("X:").size(11.0));
            if ui
                .add(
                    egui::DragValue::new(&mut x_pct)
                        .range(0.0..=100.0)
                        .suffix("%")
                        .speed(0.5),
                )
                .changed()
            {
                *nx = (x_pct / 100.0).clamp(0.0, 1.0);
                changed = true;
            }
            ui.label(egui::RichText::new("Y:").size(11.0));
            if ui
                .add(
                    egui::DragValue::new(&mut y_pct)
                        .range(0.0..=100.0)
                        .suffix("%")
                        .speed(0.5),
                )
                .changed()
            {
                *ny = (y_pct / 100.0).clamp(0.0, 1.0);
                changed = true;
            }
        }
        AutomationStep::SwipePos {
            nx1,
            ny1,
            nx2,
            ny2,
            duration_ms,
        } => {
            ui.label(
                egui::RichText::new(format!(
                    "({:.0}%,{:.0}%) -> ({:.0}%,{:.0}%)",
                    *nx1 * 100.0,
                    *ny1 * 100.0,
                    *nx2 * 100.0,
                    *ny2 * 100.0
                ))
                .monospace()
                .size(11.0),
            );
            changed |= ui
                .add(
                    egui::DragValue::new(duration_ms)
                        .range(100..=1500)
                        .suffix("ms"),
                )
                .changed();
        }
        AutomationStep::TypeText { text } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(text)
                        .hint_text("Text to type")
                        .desired_width(210.0),
                )
                .changed();
        }
        AutomationStep::PressKey { keycode } => {
            egui::ComboBox::from_id_salt(("key_cb", idx))
                .selected_text(keycode.as_str())
                .width(120.0)
                .show_ui(ui, |ui| {
                    for k in [
                        "HOME",
                        "BACK",
                        "APP_SWITCH",
                        "WAKEUP",
                        "ENTER",
                        "VOLUME_UP",
                        "VOLUME_DOWN",
                        "SLEEP",
                    ] {
                        changed |= ui.selectable_value(keycode, k.to_string(), k).changed();
                    }
                });
        }
        AutomationStep::Wait { ms } => {
            let mut secs = *ms as f64 / 1000.0;
            if ui
                .add(
                    egui::DragValue::new(&mut secs)
                        .range(0.1..=60.0)
                        .speed(0.1)
                        .suffix(" s"),
                )
                .changed()
            {
                *ms = (secs * 1000.0).round() as u64;
                changed = true;
            }
        }
        AutomationStep::Screenshot => {
            ui.label(
                egui::RichText::new(format!(
                    "Saves a PNG of each checked phone to the screenshots folder, Pictures\\{}",
                    adb_mirror::brand::SCREENSHOTS_DIR_NAME
                ))
                    .size(11.0)
                    .color(theme::cur().faint),
            );
        }
        AutomationStep::TapImage {
            image,
            timeout_secs,
            optional,
            matching,
        } => {
            let shown = if image.is_empty() { "Choose…" } else { image.as_str() };
            let mut picked = false;
            egui::ComboBox::from_id_salt(("picture_cb", idx))
                .selected_text(shown)
                .width(130.0)
                .show_ui(ui, |ui| {
                    if pictures.is_empty() {
                        ui.label("No pictures yet");
                    }
                    for name in pictures {
                        picked |= ui.selectable_value(image, name.clone(), name).changed();
                    }
                });
            if picked {
                follow_cut_region(image, matching);
                changed = true;
            }
            if ui
                .button("Cut out…")
                .on_hover_text("Take a screenshot of the first phone and drag a box around the button")
                .clicked()
            {
                want_capture = true;
            }
            ui.label(egui::RichText::new("wait").color(theme::cur().faint));
            changed |= ui
                .add(egui::DragValue::new(timeout_secs).range(1..=120).suffix(" s"))
                .changed();
            changed |= picture_match_menu(ui, image, matching);
            changed |= ui
                .checkbox(optional, "Skip if not seen")
                .on_hover_text(SKIP_IF_NOT_SEEN_TIP)
                .changed();
        }
        AutomationStep::WatchImage {
            image,
            timeout_secs,
            optional,
            keep_tapping,
            matching,
        } => {
            let shown = if image.is_empty() { "Choose…" } else { image.as_str() };
            let mut picked = false;
            egui::ComboBox::from_id_salt(("watch_picture_cb", idx))
                .selected_text(shown)
                .width(130.0)
                .show_ui(ui, |ui| {
                    if pictures.is_empty() {
                        ui.label("No pictures yet");
                    }
                    for name in pictures {
                        picked |= ui.selectable_value(image, name.clone(), name).changed();
                    }
                });
            if picked {
                follow_cut_region(image, matching);
                changed = true;
            }
            if ui
                .button("Cut out…")
                .on_hover_text("Take a screenshot of the first phone and drag a box around what to watch for")
                .clicked()
            {
                want_capture = true;
            }
            ui.label(egui::RichText::new("watch").color(theme::cur().faint));
            changed |= ui
                .add(egui::DragValue::new(timeout_secs).range(1..=3600).suffix(" s"))
                .changed();
            changed |= picture_match_menu(ui, image, matching);
            changed |= ui
                .checkbox(keep_tapping, "Keep tapping")
                .on_hover_text("Tap every time it shows (falling or moving things), until it's been gone for 3 seconds")
                .changed();
            changed |= ui
                .checkbox(optional, "Skip if not seen")
                .on_hover_text(SKIP_IF_NOT_SEEN_TIP)
                .changed();
        }
        AutomationStep::IfImage { image, wait_secs } => {
            let (chg, cut) = picture_picker(
                ui,
                ("if_picture_cb", idx),
                image,
                pictures,
                "Take a screenshot of the first phone and drag a box around what to look for",
            );
            changed |= chg;
            want_capture |= cut;
            ui.label(egui::RichText::new("look").color(theme::cur().faint));
            changed |= ui
                .add(egui::DragValue::new(wait_secs).range(0..=120).suffix(" s"))
                .on_hover_text(IF_LOOK_TIP)
                .changed();
        }
        AutomationStep::IfText {
            query,
            exact,
            wait_secs,
        } => {
            changed |= ui
                .add(
                    egui::TextEdit::singleline(query)
                        .hint_text("Text to look for")
                        .desired_width(165.0),
                )
                .changed();
            changed |= ui.checkbox(exact, "Exact").changed();
            ui.label(egui::RichText::new("look").color(theme::cur().faint));
            changed |= ui
                .add(egui::DragValue::new(wait_secs).range(0..=120).suffix(" s"))
                .on_hover_text(IF_LOOK_TIP)
                .changed();
        }
        AutomationStep::Else => {
            ui.label(
                egui::RichText::new("The steps below run on the phones where the If didn't show")
                    .size(11.0)
                    .color(theme::cur().faint),
            );
        }
        AutomationStep::EndIf => {
            ui.label(
                egui::RichText::new("Every phone carries on from here")
                    .size(11.0)
                    .color(theme::cur().faint),
            );
        }
        AutomationStep::WaitImageGone {
            image,
            timeout_secs,
            optional,
        } => {
            let (chg, cut) = picture_picker(
                ui,
                ("gone_picture_cb", idx),
                image,
                pictures,
                "Take a screenshot of the first phone and drag a box around what should go away",
            );
            changed |= chg;
            want_capture |= cut;
            ui.label(egui::RichText::new("wait").color(theme::cur().faint));
            changed |= ui
                .add(egui::DragValue::new(timeout_secs).range(1..=600).suffix(" s"))
                .changed();
            changed |= ui
                .checkbox(optional, "Fine if it stays")
                .on_hover_text("On: a picture still there at the end counts as fine. Off: the step is marked failed in Last run. Either way the run carries on.")
                .changed();
        }
    }
    (changed, want_detect_open_app, want_capture)
}

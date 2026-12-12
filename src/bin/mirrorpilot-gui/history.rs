//! History view on the Automations page: past runs, how each phone did, and the
//! screenshots a run saved.
//!
//! The history file is read when the view opens and again only when its size or time
//! changes (checked at most once a second while the view is open). Thumbnails are made
//! on a helper thread for the run being looked at, and dropped when another run is picked.

use super::*;
use crate::icons::Icon;
use crate::widgets::{pill, Btn, Kind, Tone};
use adb_mirror::history::{self, Filter, Outcome, RunRecord, StartedBy};

/// Longest side of a thumbnail, in pixels.
const THUMB_PX: u32 = 240;
/// Thumbnails shown for one run; the rest open from the folder.
const MAX_THUMBS: usize = 12;
const ROW_HEIGHT: f32 = 50.0;

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

#[derive(Default)]
pub(super) struct HistoryUi {
    /// The History view is showing instead of the steps.
    pub(super) open: bool,
    /// Who starts the next run, and on which phones; taken by `start_selected_automation`.
    pub(super) next_trigger: Option<StartedBy>,
    pub(super) next_serials: Option<Vec<String>>,
    runs: Vec<RunRecord>,
    skipped: usize,
    stamp: Option<(u64, SystemTime)>,
    loaded: bool,
    last_check: Option<Instant>,
    filter: Filter,
    /// Indices into `runs` that pass `filter`.
    shown: Vec<usize>,
    selected: Option<String>,
    thumbs: HashMap<String, Thumb>,
    thumb_rx: Option<Receiver<(String, Option<egui::ColorImage>)>>,
    confirm_clear: bool,
}

fn file_stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

impl HistoryUi {
    /// Reads the file again if it changed since the last read.
    fn refresh(&mut self) {
        if self.loaded
            && self
                .last_check
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        self.last_check = Some(Instant::now());
        let stamp = file_stamp(&history::history_file());
        if self.loaded && stamp == self.stamp {
            return;
        }
        let (runs, skipped) = history::load();
        self.runs = runs;
        self.skipped = skipped;
        self.stamp = stamp;
        self.loaded = true;
        self.apply_filter();
    }

    fn apply_filter(&mut self) {
        self.shown = (0..self.runs.len())
            .filter(|&i| self.filter.matches(&self.runs[i]))
            .collect();
    }

    /// Closing the view frees what it holds.
    pub(super) fn close(&mut self) {
        self.open = false;
        self.loaded = false;
        self.runs = Vec::new();
        self.shown = Vec::new();
        self.thumbs.clear();
        self.thumb_rx = None;
        self.confirm_clear = false;
    }

    fn selected_run(&self) -> Option<&RunRecord> {
        let id = self.selected.as_deref()?;
        self.runs.iter().find(|r| r.id == id)
    }

    fn select(&mut self, id: Option<String>) {
        if self.selected != id {
            self.selected = id;
            self.thumbs.clear();
            self.thumb_rx = None;
        }
    }

    /// Starts making the selected run's thumbnails, and takes in the ones that are done.
    fn pump_thumbs(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.thumb_rx {
            while let Ok((path, img)) = rx.try_recv() {
                let thumb = match img {
                    Some(img) => Thumb::Ready(ctx.load_texture(
                        format!("run-shot-{path}"),
                        img,
                        egui::TextureOptions::LINEAR,
                    )),
                    None => Thumb::Failed,
                };
                self.thumbs.insert(path, thumb);
            }
        }
        let Some(run) = self.selected_run() else {
            return;
        };
        let wanted: Vec<String> = run
            .screenshots()
            .take(MAX_THUMBS)
            .filter(|p| !self.thumbs.contains_key(*p))
            .map(str::to_string)
            .collect();
        if wanted.is_empty() {
            return;
        }
        for p in &wanted {
            self.thumbs.insert(p.clone(), Thumb::Loading);
        }
        let (tx, rx) = mpsc::channel();
        self.thumb_rx = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            for path in wanted {
                let img = std::fs::read(&path)
                    .ok()
                    .and_then(|png| adb_mirror::imagematch::decode_png_rgba(&png).ok())
                    .map(|(w, h, rgba)| {
                        let (w, h, small) =
                            adb_mirror::imagematch::shrink_rgba(w, h, &rgba, THUMB_PX, THUMB_PX);
                        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &small)
                    });
                if tx.send((path, img)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
    }
}

/// The Steps / History switch for the Automations top bar (laid out right to left).
/// It gets a box just its own size: in a right-to-left row the switch would otherwise
/// stretch its frame across the whole bar.
pub(super) fn view_switch(ui: &mut egui::Ui, p: &theme::Palette, show_history: &mut bool) {
    let items = [(false, "Steps"), (true, "History")];
    let text_w: f32 = items
        .iter()
        .map(|(_, label)| {
            ui.fonts(|f| {
                f.layout_no_wrap(label.to_string(), theme::strong(12.5), p.text)
                    .size()
                    .x
            })
        })
        .sum();
    // Per item 24 px padding, 2 px between items, 3 px margin and 1 px border each side.
    let width = text_w + 24.0 * items.len() as f32 + 2.0 + 8.0 + 2.0;
    ui.allocate_ui_with_layout(
        egui::vec2(width, 36.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| devices::segmented(ui, p, show_history, &items),
    );
}

fn outcome_tone(o: Outcome) -> Tone {
    match o {
        Outcome::Passed => Tone::Live,
        Outcome::Failed => Tone::Error,
        Outcome::Stopped => Tone::Paused,
    }
}

/// Shows a file in Explorer with it selected, or opens a folder.
fn show_in_explorer(path: &str) {
    let p = Path::new(path);
    let mut cmd = std::process::Command::new("explorer.exe");
    if p.is_file() {
        cmd.arg(format!("/select,{path}"));
    } else {
        cmd.arg(p);
    }
    let _ = cmd.spawn();
}

impl MirrorApp {
    fn history_phone_name(&self, serial: &str) -> String {
        self.devices
            .iter()
            .find(|d| d.serial == serial)
            .map(|d| d.display_name())
            .unwrap_or_else(|| serial.to_string())
    }

    /// The History view: filters, the list of runs, and the picked run's details.
    pub(super) fn render_run_history(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::pal(ctx);
        self.history_ui.refresh();
        self.history_ui.pump_thumbs(ctx);

        let mut filter = self.history_ui.filter.clone();
        // No filters to show before the first run: there would be nothing to filter.
        let has_runs = !self.history_ui.runs.is_empty();
        if has_runs {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Automation").size(12.0).color(p.faint));
                let mut names: Vec<(String, String)> = Vec::new();
                for r in &self.history_ui.runs {
                    if !names.iter().any(|(id, _)| *id == r.automation_id) {
                        names.push((r.automation_id.clone(), r.automation_name.clone()));
                    }
                }
                names.sort_by_key(|n| n.1.to_lowercase());
                let shown = filter
                    .automation
                    .as_ref()
                    .and_then(|id| names.iter().find(|n| n.0 == *id).map(|n| n.1.clone()))
                    .unwrap_or_else(|| "All automations".to_string());
                egui::ComboBox::from_id_salt("history_auto")
                    .selected_text(shown)
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut filter.automation, None, "All automations");
                        for (id, name) in names {
                            ui.selectable_value(&mut filter.automation, Some(id), name);
                        }
                    });

                ui.add_space(8.0);
                ui.label(egui::RichText::new("Phone").size(12.0).color(p.faint));
                let mut serials: Vec<String> = Vec::new();
                for r in &self.history_ui.runs {
                    for ph in &r.phones {
                        if !serials.contains(&ph.serial) {
                            serials.push(ph.serial.clone());
                        }
                    }
                }
                serials.sort();
                let shown = filter
                    .phone
                    .as_deref()
                    .map(|s| self.history_phone_name(s))
                    .unwrap_or_else(|| "All phones".to_string());
                egui::ComboBox::from_id_salt("history_phone")
                    .selected_text(shown)
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut filter.phone, None, "All phones");
                        for s in serials {
                            let name = self.history_phone_name(&s);
                            ui.selectable_value(&mut filter.phone, Some(s), name);
                        }
                    });
                ui.add_space(8.0);
                ui.checkbox(&mut filter.failed_only, "Failed or stopped only");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Btn::new(Kind::Danger, "Clear history").small().show(ui).clicked() {
                        self.history_ui.confirm_clear = true;
                    }
                });
            });
        }
        if filter != self.history_ui.filter {
            self.history_ui.filter = filter;
            self.history_ui.apply_filter();
        }

        if self.history_ui.confirm_clear {
            ui.add_space(6.0);
            let n = self.history_ui.runs.len();
            let mut close = false;
            widgets::section(&p).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "Forget all {n} recorded run(s)? Screenshots stay in their folder. This can't be undone."
                    ));
                    if Btn::new(Kind::Danger, "Clear").small().show(ui).clicked() {
                        match history::clear() {
                            Ok(()) => self.set_toast(true, "Run history cleared."),
                            Err(e) => self.set_toast(false, format!("Couldn't clear the run history: {e}")),
                        }
                        self.history_ui.loaded = false;
                        self.history_ui.select(None);
                        close = true;
                    }
                    if Btn::secondary("Cancel").small().show(ui).clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.history_ui.confirm_clear = false;
            }
        }
        if self.history_ui.skipped > 0 {
            ui.label(
                egui::RichText::new(format!(
                    "{} damaged line(s) in the history file were skipped.",
                    self.history_ui.skipped
                ))
                .size(11.5)
                .color(p.amber),
            );
        }
        ui.add_space(8.0);

        if !has_runs {
            ui.vertical_centered(|ui| {
                ui.add_space(36.0);
                ui.label(egui::RichText::new("No runs yet").size(15.0).strong().color(p.text));
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Run an automation and it shows here, with how each phone did. Runs from a schedule, the command line or an AI agent are kept too.",
                    )
                    .size(12.0)
                    .color(p.faint),
                );
            });
            return;
        }

        let mut pick: Option<String> = None;
        egui::SidePanel::left("history_list")
            .resizable(true)
            .default_width(360.0)
            .width_range(260.0..=560.0)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                right: 10,
                ..Default::default()
            }))
            .show_inside(ui, |ui| {
                let hu = &self.history_ui;
                if hu.shown.is_empty() {
                    widgets::muted(ui, "No runs match these filters.");
                    return;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, ROW_HEIGHT, hu.shown.len(), |ui, range| {
                        for &i in &hu.shown[range] {
                            let r = &hu.runs[i];
                            let on = hu.selected.as_deref() == Some(r.id.as_str());
                            if run_row(ui, &p, r, on).clicked() {
                                pick = Some(r.id.clone());
                            }
                        }
                    });
            });
        if let Some(id) = pick {
            self.history_ui.select(Some(id));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                left: 10,
                ..Default::default()
            }))
            .show_inside(ui, |ui| {
                let Some(run) = self.history_ui.selected_run().cloned() else {
                    widgets::muted(ui, "Pick a run to see how each phone did.");
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt("history_detail")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.run_details(ui, ctx, &p, &run));
            });
    }

    fn run_details(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        p: &theme::Palette,
        run: &RunRecord,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(&run.automation_name)
                    .font(theme::strong(16.0))
                    .color(p.text),
            );
            pill(ui, outcome_tone(run.outcome), run.outcome.label());
        });
        ui.label(
            egui::RichText::new(format!(
                "{} · started by {} · took {} · {} step(s) in {} round(s), {} failed",
                history::time_label(run.started_ms),
                run.started_by_label(),
                history::duration_label(run.duration_ms()),
                run.steps_run,
                run.rounds,
                run.failed_count
            ))
            .size(12.0)
            .color(p.muted),
        );
        if !run.stopped_reason.is_empty() {
            ui.label(
                egui::RichText::new(format!("Stopped: {}", run.stopped_reason))
                    .size(12.0)
                    .color(p.amber),
            );
        }
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            let known = self
                .automations
                .iter()
                .position(|a| a.id == run.automation_id);
            let r = Btn::primary("Run again")
                .icon(Icon::Play)
                .small()
                .enabled(known.is_some() && !self.auto_running && !self.sync_ctrl.is_recording())
                .show(ui)
                .on_hover_text("Runs this automation again on the same phones (those online now)")
                .on_disabled_hover_text(if known.is_none() {
                    "This automation was deleted"
                } else {
                    "Another run is going on"
                });
            if r.clicked() {
                if let Some(idx) = known {
                    let online: Vec<String> = run
                        .phones
                        .iter()
                        .map(|ph| ph.serial.clone())
                        .filter(|s| self.devices.iter().any(|d| d.online && d.serial == *s))
                        .collect();
                    if online.is_empty() {
                        self.set_toast(false, "None of this run's phones is online now.");
                    } else {
                        self.flush_automations();
                        self.selected_auto_idx = idx;
                        self.history_ui.next_trigger = Some(StartedBy::You);
                        self.history_ui.next_serials = Some(online);
                        self.start_selected_automation(ctx);
                        self.history_ui.next_trigger = None;
                        self.history_ui.next_serials = None;
                        if self.auto_running {
                            self.history_ui.close();
                        }
                    }
                }
            }
            let first_shot = run.screenshots().next().map(str::to_string);
            if Btn::secondary("Open folder")
                .icon(Icon::Folder)
                .small()
                .show(ui)
                .on_hover_text(
                    "Opens the screenshots folder (with this run's first screenshot picked)",
                )
                .clicked()
            {
                match first_shot {
                    Some(s) => show_in_explorer(&s),
                    None => {
                        let _ = open_screenshots_folder();
                    }
                }
            }
            if Btn::secondary("Copy report")
                .small()
                .show(ui)
                .on_hover_text("Copies a short report of this run (Markdown) to paste anywhere")
                .clicked()
            {
                ctx.copy_text(history::markdown_report(run, |s| {
                    self.history_phone_name(s)
                }));
                self.set_toast(true, "Copied the run report.");
            }
        });
        ui.add_space(10.0);

        widgets::heading(ui, "Phones");
        for ph in &run.phones {
            widgets::section(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    pill(ui, outcome_tone(ph.outcome), ph.outcome.label());
                    ui.label(
                        egui::RichText::new(self.history_phone_name(&ph.serial))
                            .strong()
                            .color(p.text),
                    );
                    ui.label(egui::RichText::new(&ph.serial).size(11.5).color(p.faint));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(history::duration_label(ph.duration_ms))
                                .size(12.0)
                                .color(p.muted),
                        );
                    });
                });
                if let Some(f) = &ph.failed {
                    ui.label(
                        egui::RichText::new(format!(
                            "Step {} ({}): {}",
                            f.step, f.summary, f.message
                        ))
                        .size(12.0)
                        .color(p.danger_text),
                    );
                }
                if !ph.screenshots.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for shot in &ph.screenshots {
                            self.thumb(ui, p, shot);
                        }
                    });
                }
            });
            ui.add_space(4.0);
        }

        if !run.failed_steps.is_empty() {
            ui.add_space(6.0);
            widgets::heading(ui, "Failed steps");
            for f in &run.failed_steps {
                ui.label(
                    egui::RichText::new(format!(
                        "Round {}, step {} ({}): {}",
                        f.round, f.step, f.summary, f.message
                    ))
                    .size(12.0)
                    .color(p.muted),
                );
            }
            if run.failed_count > run.failed_steps.len() {
                widgets::caption(
                    ui,
                    &format!("…and {} more", run.failed_count - run.failed_steps.len()),
                );
            }
        }
    }

    /// One screenshot: its thumbnail once made; a click opens the picture.
    fn thumb(&self, ui: &mut egui::Ui, p: &theme::Palette, path: &str) {
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path);
        let resp = match self.history_ui.thumbs.get(path) {
            Some(Thumb::Ready(tex)) => ui.add(
                egui::Image::new(tex)
                    .max_size(egui::vec2(96.0, 160.0))
                    .corner_radius(4)
                    .sense(egui::Sense::click()),
            ),
            Some(Thumb::Loading) => ui.add_sized([72.0, 120.0], egui::Spinner::new()),
            Some(Thumb::Failed) | None => {
                let missing = !Path::new(path).exists();
                ui.add(egui::Button::new(
                    egui::RichText::new(if missing { "Moved or deleted" } else { name })
                        .size(11.0)
                        .color(p.muted),
                ))
            }
        };
        if resp.on_hover_text(path).clicked() && Path::new(path).exists() {
            let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
        }
    }
}

/// One run in the list: outcome, name, when, who and how long.
fn run_row(ui: &mut egui::Ui, p: &theme::Palette, r: &RunRecord, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT - 4.0),
        egui::Sense::click(),
    );
    ui.add_space(4.0);
    let painter = ui.painter();
    let fill = if selected {
        p.nav_on
    } else if resp.hovered() {
        p.raised
    } else {
        p.card
    };
    painter.rect(
        rect,
        6,
        fill,
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let dot = match r.outcome {
        Outcome::Passed => p.accent,
        Outcome::Failed => p.red,
        Outcome::Stopped => p.amber,
    };
    painter.circle_filled(egui::pos2(rect.left() + 14.0, rect.top() + 16.0), 4.0, dot);
    let x = rect.left() + 26.0;
    let w = rect.width() - 34.0;
    let title = one_line(
        ui,
        r.automation_name.clone(),
        theme::strong(13.0),
        p.text,
        w,
    );
    painter.galley_with_override_text_color(egui::pos2(x, rect.top() + 7.0), title, p.text);
    let failed_phones = r
        .phones
        .iter()
        .filter(|ph| ph.outcome == Outcome::Failed)
        .count();
    let phones = if failed_phones > 0 {
        format!("{failed_phones}/{} phone(s) failed", r.phones.len())
    } else {
        format!("{} phone(s)", r.phones.len())
    };
    let sub = format!(
        "{} · {} · {} · {} · {}",
        r.outcome.label(),
        history::short_time_label(r.started_ms),
        r.started_by_label(),
        history::duration_label(r.duration_ms()),
        phones
    );
    let sub = one_line(ui, sub, theme::body(11.5), p.muted, w);
    painter.galley_with_override_text_color(egui::pos2(x, rect.top() + 26.0), sub, p.muted);
    resp
}

/// Text cut to one line of `width`, ending in "…" when it doesn't fit.
fn one_line(
    ui: &egui::Ui,
    text: String,
    font: egui::FontId,
    color: egui::Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.fonts(|f| f.layout_job(job))
}

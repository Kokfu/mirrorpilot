//! Cutting a picture out of a phone screenshot for the "Tap picture" automation step.

use super::*;
use adb_mirror::imagematch::{self, CutInfo, Gray, Rgb};
use crate::widgets::{self, Btn, Kind};

/// Longest side of the screenshot texture shown while cutting (keeps GPU memory small).
const SHOW_MAX_SIDE: u32 = 1200;

/// A screenshot as (width, height, RGBA pixels), or why it failed.
type ShotResult = Result<(u32, u32, Vec<u8>), String>;

pub(super) struct PictureCapture {
    auto_idx: usize,
    step_idx: usize,
    serial: String,
    rx: Option<Receiver<ShotResult>>,
    shot: Option<Shot>,
    error: Option<String>,
    save_error: Option<String>,
    drag_from: Option<egui::Pos2>,
    /// Selection in screenshot pixels: x, y, w, h.
    sel: Option<[u32; 4]>,
    name: String,
    /// Saved picture name waiting for "Replace it?" to be answered.
    confirm_replace: Option<String>,
}

struct Shot {
    gray: Gray,
    /// The same in colour: pictures are saved in colour for the colour check.
    colour: Rgb,
    tex: egui::TextureHandle,
}

impl PictureCapture {
    pub(super) fn start(auto_idx: usize, step_idx: usize, serial: String, name: String) -> Self {
        let mut cap = Self {
            auto_idx,
            step_idx,
            serial,
            rx: None,
            shot: None,
            error: None,
            save_error: None,
            drag_from: None,
            sel: None,
            name,
            confirm_replace: None,
        };
        cap.take();
        cap
    }

    fn take(&mut self) {
        let (tx, rx) = mpsc::channel();
        let serial = self.serial.clone();
        thread::spawn(move || {
            let _ = tx.send(adb_mirror::screenshot_rgba(&serial));
        });
        self.rx = Some(rx);
        self.shot = None;
        self.error = None;
        self.save_error = None;
        self.sel = None;
        self.drag_from = None;
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        let Ok(res) = rx.try_recv() else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.rx = None;
        let shown = res.map(|(w, h, rgba)| {
            let colour = Rgb::from_rgba(w, h, &rgba);
            let gray = colour.to_gray();
            let step = w.max(h).div_ceil(SHOW_MAX_SIDE).max(1);
            let (sw, sh) = (w.div_ceil(step), h.div_ceil(step));
            let mut small = Vec::with_capacity((sw * sh * 4) as usize);
            for y in (0..h).step_by(step as usize) {
                for x in (0..w).step_by(step as usize) {
                    let i = ((y * w + x) * 4) as usize;
                    small.extend_from_slice(&rgba[i..i + 4]);
                }
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([sw as usize, sh as usize], &small);
            let tex = ctx.load_texture("picture-capture", img, egui::TextureOptions::LINEAR);
            Shot { gray, colour, tex }
        });
        match shown {
            Ok(s) => self.shot = Some(s),
            Err(e) => self.error = Some(e),
        }
    }
}

impl MirrorApp {
    /// Starts cutting a picture for step `step_idx` of the selected automation.
    pub(super) fn start_picture_capture(&mut self, step_idx: usize, serial: String) {
        let name = match self.automations[self.selected_auto_idx]
            .steps
            .get_mut(step_idx)
            .and_then(AutomationStep::picture_mut)
        {
            Some(image) if !image.is_empty() => image.clone(),
            _ => format!("Picture {}", self.pictures.len() + 1),
        };
        self.picture_cap = Some(PictureCapture::start(
            self.selected_auto_idx,
            step_idx,
            serial,
            name,
        ));
    }

    pub(super) fn picture_capture_window(&mut self, ctx: &egui::Context) {
        let Some(cap) = self.picture_cap.as_mut() else {
            return;
        };
        cap.poll(ctx);
        let p = theme::pal(ctx);
        // A changed name needs its own answer.
        if cap.confirm_replace.as_deref().is_some_and(|n| n != imagematch::clean_picture_name(&cap.name)) {
            cap.confirm_replace = None;
        }
        let other_users = cap
            .confirm_replace
            .as_deref()
            .map(|n| steps_using_picture(&self.automations, n, (cap.auto_idx, cap.step_idx)))
            .unwrap_or(0);
        let mut close = false;
        let mut retake = false;
        let mut save = false;
        let mut replace = false;
        let mut rename = false;
        let mut open = true;
        // Room for everything but the screenshot, so the window fits the screen even
        // with the replace question or a save error showing.
        let reserve = 250.0
            + if cap.confirm_replace.is_some() { 90.0 } else { 0.0 }
            + if cap.save_error.is_some() { 24.0 } else { 0.0 };
        egui::Window::new("Cut out a picture")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                widgets::muted(ui, "Drag a box around the button or icon to look for. Keep it small and distinctive, with no changing numbers inside.");
                ui.add_space(6.0);
                if let Some(e) = &cap.error {
                    ui.label(egui::RichText::new(format!("Couldn't take a screenshot: {e}")).color(p.danger_text));
                } else if let Some(shot) = &cap.shot {
                    let (w, h) = (shot.gray.w as f32, shot.gray.h as f32);
                    let max = egui::vec2(560.0, (ctx.screen_rect().height() - reserve).clamp(240.0, 640.0));
                    let scale = (max.x / w).min(max.y / h);
                    let size = egui::vec2(w * scale, h * scale);
                    let resp = ui.add(
                        egui::Image::new(&shot.tex)
                            .fit_to_exact_size(size)
                            .sense(egui::Sense::drag()),
                    );
                    let rect = resp.rect;
                    let to_px = |pos: egui::Pos2| {
                        let v = (pos - rect.min) / scale;
                        egui::pos2(v.x.clamp(0.0, w), v.y.clamp(0.0, h))
                    };
                    if resp.drag_started() {
                        cap.drag_from = resp.interact_pointer_pos().map(to_px);
                    }
                    if let (Some(a), Some(pos)) = (cap.drag_from, resp.interact_pointer_pos()) {
                        if resp.dragged() || resp.drag_stopped() {
                            let b = to_px(pos);
                            let r = egui::Rect::from_two_pos(a, b);
                            cap.sel = Some([
                                r.min.x as u32,
                                r.min.y as u32,
                                r.width() as u32,
                                r.height() as u32,
                            ]);
                        }
                    }
                    if resp.drag_stopped() {
                        cap.drag_from = None;
                        cap.save_error = None;
                    }
                    if let Some([x, y, sw, sh]) = cap.sel {
                        let r = egui::Rect::from_min_size(
                            rect.min + egui::vec2(x as f32, y as f32) * scale,
                            egui::vec2(sw as f32, sh as f32) * scale,
                        );
                        let painter = ui.painter_at(rect);
                        painter.rect_stroke(r, 2.0, egui::Stroke::new(2.0_f32, p.accent), egui::StrokeKind::Outside);
                    }
                    if shot.gray.contrast() < 2.0 {
                        widgets::muted(ui, "The screen looks blank. Wake the phone, open the screen you need, then Take again.");
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        widgets::muted(ui, "Taking a screenshot…");
                    });
                }
                if let Some(e) = &cap.save_error {
                    ui.label(egui::RichText::new(e).color(p.danger_text));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Name").color(p.muted));
                    ui.add(egui::TextEdit::singleline(&mut cap.name).desired_width(200.0));
                });
                ui.add_space(6.0);
                if let Some(existing) = &cap.confirm_replace {
                    let also = match other_users {
                        0 => String::new(),
                        1 => " 1 other step uses it and will look for the new picture too.".to_string(),
                        n => format!(" {n} other steps use it and will look for the new picture too."),
                    };
                    ui.label(
                        egui::RichText::new(format!("A picture called '{existing}' is already saved. Replace it?{also}"))
                            .color(p.danger_text),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        replace = Btn::new(Kind::Danger, "Replace").show(ui).clicked();
                        rename = Btn::new(Kind::Secondary, "Use another name").show(ui).clicked();
                    });
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    save = Btn::primary("Save picture")
                        .enabled(cap.sel.is_some_and(|s| s[2] >= 8 && s[3] >= 8) && cap.confirm_replace.is_none())
                        .show(ui)
                        .clicked();
                    retake = Btn::new(Kind::Secondary, "Take again").enabled(cap.rx.is_none()).show(ui).clicked();
                    close = Btn::new(Kind::Ghost, "Cancel").show(ui).clicked();
                });
            });
        if retake {
            cap.take();
        }
        if rename {
            let base = imagematch::clean_picture_name(&cap.name);
            cap.name = (2..1000)
                .map(|n| format!("{base} {n}"))
                .find(|candidate| !imagematch::picture_exists(candidate))
                .unwrap_or(base);
            cap.confirm_replace = None;
        }
        if save && cap.confirm_replace.is_none() {
            let clean = imagematch::clean_picture_name(&cap.name);
            if imagematch::picture_exists(&clean) {
                cap.confirm_replace = Some(clean);
                save = false;
            }
        }
        if replace {
            cap.confirm_replace = None;
            save = true;
        }
        if save {
            if let (Some(shot), Some([x, y, w, h])) = (&cap.shot, cap.sel) {
                let piece = shot.colour.crop(x, y, w, h);
                let short = shot.gray.w.min(shot.gray.h);
                // Where it was cut, for "Look in: Around where it was cut out".
                let cut = CutInfo { x, y, w: piece.w, h: piece.h, screen_w: shot.gray.w, screen_h: shot.gray.h };
                match imagematch::save_colour_picture(&cap.name, &piece, short, Some(cut)) {
                    Ok(name) => {
                        let (ai, si) = (cap.auto_idx, cap.step_idx);
                        if let Some(step) = self.automations.get_mut(ai).and_then(|a| a.steps.get_mut(si)) {
                            if let Some(image) = step.picture_mut() {
                                *image = name.clone();
                            }
                            // A step looking around where the picture was cut follows the new spot.
                            if let Some(m) = step.picture_match_mut() {
                                if m.region.is_some_and(|r| !imagematch::LOOK_IN.iter().any(|(_, p)| *p == r)) {
                                    m.region = Some(cut.around());
                                }
                            }
                        }
                        self.persist_automations();
                        self.pictures = imagematch::list_pictures();
                        self.set_toast(true, format!("Saved picture '{name}'."));
                        close = true;
                    }
                    Err(e) => cap.save_error = Some(e),
                }
            }
        }
        if close || !open {
            self.picture_cap = None;
        }
    }
}

/// How many steps other than `this` (automation, step) look for the picture `name`.
fn steps_using_picture(automations: &[Automation], name: &str, this: (usize, usize)) -> usize {
    automations
        .iter()
        .enumerate()
        .flat_map(|(ai, a)| a.steps.iter().enumerate().map(move |(si, s)| ((ai, si), s)))
        .filter(|(at, step)| {
            *at != this && step.picture().is_some_and(|image| image.eq_ignore_ascii_case(name))
        })
        .count()
}

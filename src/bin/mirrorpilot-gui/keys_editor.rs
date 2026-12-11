//! Game keys editor (Group Control page): the selected key set drawn on a screenshot of a
//! phone, or on a phone outline until there is one. Keys are added, dragged and changed
//! here. Spots are fractions of the phone's picture, the same as where a click in a
//! mirror window lands (black bars left out).

use super::*;
use crate::icons::Icon;
use crate::theme;
use crate::widgets::{self, Btn, Kind, Tone};
use adb_mirror::keymap::{GestureKind, KeyKind, KeyProfile, KeyRef, PadKeys, MIN_TURBO_MS};
use std::cell::RefCell;

/// A phone screenshot to place keys on.
struct Shot {
    tex: egui::TextureHandle,
    size: egui::Vec2,
}

/// Which end of a key is being dragged (swipes have two).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handle {
    Start,
    End,
}

#[derive(Default)]
struct Editor {
    /// Screenshots by key set name. Kept in memory only, until MirrorPilot closes.
    shots: HashMap<String, Shot>,
    /// A screenshot being taken: for which key set, and where the picture arrives.
    pending: Option<(String, Receiver<Result<egui::ColorImage, String>>)>,
    error: Option<String>,
    /// Phone to take screenshots of.
    phone: Option<String>,
    /// Key set the selection belongs to.
    profile: usize,
    selected: Option<KeyRef>,
    /// Adding a key of this kind: waiting for a click on the picture (a swipe: two).
    adding: Option<(KeyKind, Option<(f32, f32)>)>,
    /// Waiting for the key to press for the selected entry.
    capturing: bool,
    /// The selection changed from outside while waiting for a key: stop waiting.
    stop_capture: bool,
    drag: Option<(KeyRef, Handle)>,
}

thread_local! {
    static EDITOR: RefCell<Editor> = RefCell::new(Editor::default());
}

/// Selects an entry (from the list beside the editor).
pub(super) fn select(r: KeyRef) {
    EDITOR.with_borrow_mut(|ed| {
        ed.stop_capture |= ed.capturing && ed.selected != Some(r);
        ed.selected = Some(r);
        ed.drag = None;
    });
}

pub(super) fn selected() -> Option<KeyRef> {
    EDITOR.with_borrow(|ed| ed.selected)
}

/// The list removed an entry: indexes moved, so nothing stays selected.
pub(super) fn forget_selection() {
    EDITOR.with_borrow_mut(|ed| {
        ed.stop_capture |= ed.capturing;
        ed.selected = None;
        ed.drag = None;
    });
}

/// True while the editor waits for a key press (the "Add key" flow must wait).
pub(super) fn capturing() -> bool {
    EDITOR.with_borrow(|ed| ed.capturing)
}

const MARK_R: f32 = 11.0;

fn kind_color(p: &theme::Palette, kind: KeyKind) -> egui::Color32 {
    match kind {
        KeyKind::Tap => p.accent,
        KeyKind::Hold => p.amber,
        KeyKind::Swipe | KeyKind::Pad => p.sky,
        KeyKind::Turbo => p.red,
    }
}

/// Short text drawn on a marker.
fn short_label(profile: &KeyProfile, r: KeyRef) -> String {
    let label = match r {
        KeyRef::Bind(i) => profile.binds.get(i).filter(|b| b.vk != 0).map(|b| b.label.clone()),
        KeyRef::Gesture(i) => profile.gestures.get(i).filter(|g| g.vk != 0).map(|g| g.label.clone()),
    };
    match label {
        Some(l) => l.chars().take(3).collect(),
        None => "?".to_string(),
    }
}

/// Where a swipe ends.
fn swipe_end(profile: &KeyProfile, r: KeyRef) -> Option<(f32, f32)> {
    match r {
        KeyRef::Gesture(i) => match profile.gestures.get(i)?.kind {
            GestureKind::Swipe { to_nx, to_ny, .. } => Some((to_nx, to_ny)),
            _ => None,
        },
        KeyRef::Bind(_) => None,
    }
}

fn set_swipe_end(profile: &mut KeyProfile, r: KeyRef, nx: f32, ny: f32) {
    if let KeyRef::Gesture(i) = r {
        if let Some(GestureKind::Swipe { to_nx, to_ny, .. }) = profile.gestures.get_mut(i).map(|g| &mut g.kind) {
            (*to_nx, *to_ny) = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
        }
    }
}

/// The picture would show the phone sideways: most keys were placed that way.
fn mostly_landscape(profile: &KeyProfile) -> bool {
    let flags: Vec<bool> = profile
        .binds
        .iter()
        .map(|b| b.landscape)
        .chain(profile.gestures.iter().map(|g| g.landscape))
        .collect();
    flags.iter().filter(|&&l| l).count() * 2 > flags.len()
}

/// One line about an entry, for the list.
pub(super) fn describe(profile: &KeyProfile, r: KeyRef) -> String {
    let pct = |v: f32| (v * 100.0).round();
    match r {
        KeyRef::Bind(i) => {
            let b = &profile.binds[i];
            format!("{} {:.0}% across, {:.0}% down", if b.hold { "holds" } else { "taps" }, pct(b.nx), pct(b.ny))
        }
        KeyRef::Gesture(i) => {
            let g = &profile.gestures[i];
            match g.kind {
                GestureKind::Swipe { to_nx, to_ny, ms } => format!(
                    "swipes {:.0}%, {:.0}% to {:.0}%, {:.0}% in {ms} ms",
                    pct(g.nx),
                    pct(g.ny),
                    pct(to_nx),
                    pct(to_ny)
                ),
                GestureKind::Pad { radius, .. } => format!(
                    "direction pad at {:.0}% across, {:.0}% down, reach {:.0}%",
                    pct(g.nx),
                    pct(g.ny),
                    pct(radius)
                ),
                GestureKind::Turbo { every_ms } => format!(
                    "taps {:.0}% across, {:.0}% down every {} ms while held",
                    pct(g.nx),
                    pct(g.ny),
                    every_ms.max(MIN_TURBO_MS)
                ),
            }
        }
    }
}

impl MirrorApp {
    /// The editor. Returns true when the keys changed and should be saved.
    pub(super) fn keys_editor(&mut self, ui: &mut egui::Ui, p: &theme::Palette) -> bool {
        EDITOR.with_borrow_mut(|ed| self.keys_editor_with(ui, p, ed))
    }

    fn cancel_capture(&mut self, ed: &mut Editor) {
        if ed.capturing {
            ed.capturing = false;
            self.sync_ctrl.cancel_key_pick();
        }
    }

    fn keys_editor_with(&mut self, ui: &mut egui::Ui, p: &theme::Palette, ed: &mut Editor) -> bool {
        let mut changed = false;
        if std::mem::take(&mut ed.stop_capture) {
            self.cancel_capture(ed);
        }
        self.keymaps.ensure_profile();
        let pi = self.keymaps.active;
        if ed.profile != pi {
            ed.profile = pi;
            ed.selected = None;
            ed.adding = None;
            ed.drag = None;
            self.cancel_capture(ed);
        }
        let set_name = self.keymaps.profiles[pi].name.clone();
        if ed.selected.is_some_and(|r| self.keymaps.profiles[pi].kind_of(r).is_none()) {
            ed.selected = None;
        }

        // A screenshot arrived.
        if let Some((name, rx)) = &ed.pending {
            match rx.try_recv() {
                Ok(Ok(img)) => {
                    let size = egui::vec2(img.size[0] as f32, img.size[1] as f32);
                    let tex = ui.ctx().load_texture(format!("keys-shot-{name}"), img, egui::TextureOptions::LINEAR);
                    ed.shots.insert(name.clone(), Shot { tex, size });
                    ed.pending = None;
                    ed.error = None;
                }
                Ok(Err(e)) => {
                    ed.error = Some(format!("Couldn't take a screenshot: {e}"));
                    ed.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => ed.pending = None,
                Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(Duration::from_millis(150)),
            }
        }

        // The key for the selected entry was pressed (or Esc).
        if ed.capturing {
            if let Some(b) = self.sync_ctrl.take_picked_key() {
                ed.capturing = false;
                if let Some(r) = ed.selected {
                    self.keymaps.profiles[pi].set_key(r, b.vk, b.label);
                    changed = true;
                }
            } else if self.sync_ctrl.key_pick_waiting_for_click().is_none() {
                ed.capturing = false;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        }

        // ── Screenshot ────────────────────────────────────────────────────────
        let mut phones: Vec<&DeviceInfo> = self.devices.iter().filter(|d| d.online).collect();
        phones.sort_by_key(|d| (!d.mirroring, !self.selected.contains(&d.serial)));
        if ed.phone.as_ref().is_none_or(|s| !phones.iter().any(|d| &d.serial == s)) {
            ed.phone = phones.first().map(|d| d.serial.clone());
        }
        let mut take = false;
        ui.horizontal(|ui| {
            if phones.len() > 1 {
                let current = ed.phone.clone().unwrap_or_default();
                let name = phones
                    .iter()
                    .find(|d| d.serial == current)
                    .map(|d| d.display_name())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt("keys_shot_phone")
                    .selected_text(name)
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for d in &phones {
                            ui.selectable_value(&mut ed.phone, Some(d.serial.clone()), d.display_name());
                        }
                    });
            }
            let busy = ed.pending.is_some();
            take = Btn::new(Kind::Secondary, if busy { "Taking…" } else { "Take screenshot" })
                .icon(Icon::Camera)
                .small()
                .enabled(ed.phone.is_some() && !busy)
                .show(ui)
                .on_hover_text("Shows this phone's screen behind the keys, to place them on the game's buttons")
                .on_disabled_hover_text("Connect a phone first")
                .clicked();
            if ed.shots.contains_key(&set_name)
                && Btn::new(Kind::Ghost, "Outline").small().show(ui).on_hover_text("Show the phone outline instead").clicked()
            {
                ed.shots.remove(&set_name);
            }
        });
        if take {
            if let Some(serial) = ed.phone.clone() {
                let (tx, rx) = mpsc::channel();
                let ctx = ui.ctx().clone();
                thread::spawn(move || {
                    let img = adb_mirror::screenshot_png(&serial)
                        .and_then(|png| adb_mirror::imagematch::decode_png_rgba(&png))
                        .map(|(w, h, rgba)| {
                            let (w, h, small) = adb_mirror::imagematch::shrink_rgba(w, h, &rgba, 720, 720);
                            egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &small)
                        });
                    let _ = tx.send(img);
                    ctx.request_repaint();
                });
                ed.pending = Some((set_name.clone(), rx));
            }
        }
        if let Some(e) = &ed.error {
            ui.label(egui::RichText::new(e).color(p.danger_text).size(11.5));
        }
        ui.add_space(4.0);

        // ── Add ───────────────────────────────────────────────────────────────
        let can_add = !self.picking_key && !ed.capturing;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Add").color(p.muted));
            for kind in KeyKind::ALL {
                let on = ed.adding.is_some_and(|(k, _)| k == kind);
                let r = Btn::new(if on { Kind::Primary } else { Kind::Ghost }, kind.name())
                    .small()
                    .enabled(can_add)
                    .show(ui)
                    .on_hover_text(match kind {
                        KeyKind::Tap => "A key that taps a spot",
                        KeyKind::Hold => "A key that keeps the finger down while it is held",
                        KeyKind::Swipe => "A key that swipes from one spot to another",
                        KeyKind::Pad => "W A S D (or the arrow keys) move a finger around a centre, like a joystick",
                        KeyKind::Turbo => "A key that taps a spot again and again while it is held",
                    });
                if r.clicked() {
                    ed.adding = if on { None } else { Some((kind, None)) };
                    ed.drag = None;
                }
            }
        });
        if let Some((kind, first)) = ed.adding {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                ed.adding = None;
            } else {
                let msg = match (kind, first) {
                    (KeyKind::Swipe, None) => "Click on the picture where the swipe starts. Esc cancels.",
                    (KeyKind::Swipe, Some(_)) => "Now click where it ends.",
                    (KeyKind::Pad, _) => "Click on the picture at the pad's centre. Esc cancels.",
                    _ => "Click on the picture where it should touch. Esc cancels.",
                };
                widgets::pill(ui, Tone::Live, msg);
            }
        }
        ui.add_space(6.0);

        // ── Picture ───────────────────────────────────────────────────────────
        let shot = ed.shots.get(&set_name);
        let landscape = match shot {
            Some(s) => s.size.x > s.size.y,
            None => mostly_landscape(&self.keymaps.profiles[pi]),
        };
        let aspect = match shot {
            Some(s) => s.size.x / s.size.y.max(1.0),
            None if landscape => 1.0 / 0.47,
            None => 0.47,
        };
        let max_w = ui.available_width().clamp(160.0, 440.0);
        let max_h = 440.0;
        let mut w = max_w;
        let mut h = w / aspect;
        if h > max_h {
            h = max_h;
            w = h * aspect;
        }
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect.expand(2.0));
        match shot {
            Some(s) => {
                painter.image(s.tex.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                painter.rect_stroke(rect, egui::CornerRadius::same(4), egui::Stroke::new(1.0_f32, p.border_strong), egui::StrokeKind::Outside);
            }
            None => {
                painter.rect(rect, egui::CornerRadius::same(14), p.sunken, egui::Stroke::new(1.5_f32, p.border_strong), egui::StrokeKind::Inside);
                if self.keymaps.profiles[pi].all_refs().is_empty() && ed.adding.is_none() {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Take a screenshot,\nthen add keys on it",
                        egui::FontId::proportional(12.0),
                        p.faint,
                    );
                }
            }
        }
        let to_pos = |(nx, ny): (f32, f32)| egui::pos2(rect.left() + nx * rect.width(), rect.top() + ny * rect.height());
        let to_frac = |pos: egui::Pos2| {
            (
                ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
                ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0),
            )
        };

        // Handles to grab, the selected one first so it wins when markers overlap.
        let profile = &self.keymaps.profiles[pi];
        let mut handles: Vec<(KeyRef, Handle, egui::Pos2)> = Vec::new();
        let mut refs = profile.all_refs();
        if let Some(s) = ed.selected {
            refs.retain(|&r| r != s);
            refs.insert(0, s);
        }
        for &r in &refs {
            if let Some(end) = swipe_end(profile, r) {
                handles.push((r, Handle::End, to_pos(end)));
            }
            if let Some(pt) = profile.point(r) {
                handles.push((r, Handle::Start, to_pos(pt)));
            }
        }
        let hit = |pos: egui::Pos2| -> Option<(KeyRef, Handle)> {
            handles
                .iter()
                .filter(|(_, _, c)| c.distance(pos) <= MARK_R + 4.0)
                .min_by(|a, b| a.2.distance(pos).total_cmp(&b.2.distance(pos)))
                .map(|(r, h, _)| (*r, *h))
        };

        let mut new_selection = ed.selected;
        if ed.adding.is_none() {
            if resp.drag_started() {
                let origin = ui.input(|i| i.pointer.press_origin());
                ed.drag = origin.and_then(&hit);
                if let Some((r, _)) = ed.drag {
                    new_selection = Some(r);
                }
            }
            if let (Some((r, h)), Some(pos)) = (ed.drag, resp.interact_pointer_pos()) {
                if resp.dragged() {
                    let (nx, ny) = to_frac(pos);
                    let profile = &mut self.keymaps.profiles[pi];
                    match h {
                        Handle::Start => profile.set_point(r, nx, ny),
                        Handle::End => set_swipe_end(profile, r, nx, ny),
                    }
                }
            }
            if resp.drag_stopped() && ed.drag.take().is_some() {
                changed = true;
            }
            if resp.clicked() {
                new_selection = resp.interact_pointer_pos().and_then(&hit).map(|(r, _)| r);
            }
        } else if resp.clicked() {
            if let (Some((kind, first)), Some(pos)) = (ed.adding, resp.interact_pointer_pos()) {
                let at = to_frac(pos);
                if kind == KeyKind::Swipe && first.is_none() {
                    ed.adding = Some((kind, Some(at)));
                } else {
                    let (start, end) = match first {
                        Some(start) => (start, Some(at)),
                        None => (at, None),
                    };
                    let r = self.keymaps.profiles[pi].add(kind, start.0, start.1, end, landscape);
                    changed = true;
                    ed.adding = None;
                    new_selection = Some(r);
                    if kind != KeyKind::Pad && !self.picking_key {
                        // Ask for its key straight away.
                        ed.selected = Some(r);
                        self.sync_ctrl.start_key_capture();
                        ed.capturing = true;
                    }
                }
            }
        }
        if new_selection != ed.selected {
            self.cancel_capture(ed);
            ed.selected = new_selection;
        }
        if changed {
            // Markers below were listed before this frame's change.
            ui.ctx().request_repaint();
        }
        if resp.hovered() {
            let over = ui.input(|i| i.pointer.hover_pos()).and_then(&hit);
            if ed.adding.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            } else if ed.drag.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if over.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }

        // Markers, the selected one last (on top).
        let profile = &self.keymaps.profiles[pi];
        for &r in refs.iter().rev() {
            draw_key(&painter, p, rect, profile, r, ed.selected == Some(r));
        }
        if let Some((KeyKind::Swipe, Some(start))) = ed.adding {
            let c = to_pos(start);
            painter.circle_filled(c, 5.0, p.sky);
            if let Some(pos) = ui.input(|i| i.pointer.hover_pos()).filter(|pos| rect.contains(*pos)) {
                arrow(&painter, c, pos, egui::Stroke::new(2.0_f32, p.sky));
                ui.ctx().request_repaint();
            }
        }

        // ── The selected key ──────────────────────────────────────────────────
        if let Some(r) = ed.selected {
            ui.add_space(8.0);
            changed |= self.selected_key_panel(ui, p, ed, r);
        } else if !self.keymaps.profiles[pi].all_refs().is_empty() {
            ui.add_space(6.0);
            widgets::muted(ui, "Click a key to change it; drag it to move it.");
        }
        changed
    }

    /// Kind, key, timing and Delete for the selected entry.
    fn selected_key_panel(&mut self, ui: &mut egui::Ui, p: &theme::Palette, ed: &mut Editor, r: KeyRef) -> bool {
        let pi = self.keymaps.active;
        let mut changed = false;
        let Some(kind) = self.keymaps.profiles[pi].kind_of(r) else {
            return false;
        };
        let mut delete = false;
        ui.horizontal_wrapped(|ui| {
            let mut new_kind = kind;
            egui::ComboBox::from_id_salt("keys_kind")
                .selected_text(kind.name())
                .width(120.0)
                .show_ui(ui, |ui| {
                    for k in KeyKind::ALL {
                        ui.selectable_value(&mut new_kind, k, k.name());
                    }
                });
            if new_kind != kind {
                self.cancel_capture(ed);
                let nr = self.keymaps.profiles[pi].set_kind(r, new_kind);
                ed.selected = Some(nr);
                changed = true;
                return;
            }
            if kind == KeyKind::Pad {
                let KeyRef::Gesture(i) = r else { return };
                if let GestureKind::Pad { keys, .. } = &mut self.keymaps.profiles[pi].gestures[i].kind {
                    let before = *keys;
                    egui::ComboBox::from_id_salt("keys_pad_keys")
                        .selected_text(keys.label())
                        .width(90.0)
                        .show_ui(ui, |ui| {
                            for k in [PadKeys::Wasd, PadKeys::Arrows] {
                                ui.selectable_value(keys, k, k.label());
                            }
                        });
                    changed |= *keys != before;
                }
            } else {
                let name = short_label(&self.keymaps.profiles[pi], r);
                ui.label(egui::RichText::new(if name == "?" { "No key yet" } else { "Key" }).color(p.muted));
                if name != "?" {
                    let full = match r {
                        KeyRef::Bind(i) => self.keymaps.profiles[pi].binds[i].label.clone(),
                        KeyRef::Gesture(i) => self.keymaps.profiles[pi].gestures[i].label.clone(),
                    };
                    ui.label(egui::RichText::new(full).monospace().strong().color(p.text));
                }
                if ed.capturing {
                    widgets::pill(ui, Tone::Live, "Press the key to use. Esc cancels.");
                    if Btn::new(Kind::Ghost, "Cancel").small().show(ui).clicked() {
                        self.cancel_capture(ed);
                    }
                } else if Btn::new(Kind::Secondary, if name == "?" { "Choose key" } else { "Change key" })
                    .small()
                    .enabled(!self.picking_key)
                    .show(ui)
                    .clicked()
                {
                    self.sync_ctrl.start_key_capture();
                    ed.capturing = true;
                }
            }
            delete = widgets::icon_button(ui, Icon::Close, "Remove this key").clicked();
        });
        if delete {
            self.cancel_capture(ed);
            self.keymaps.profiles[pi].remove(r);
            ed.selected = None;
            return true;
        }
        if changed {
            return true;
        }

        // Timing and reach.
        if let KeyRef::Gesture(i) = r {
            ui.horizontal(|ui| {
                let g = &mut self.keymaps.profiles[pi].gestures[i];
                let resp = match &mut g.kind {
                    GestureKind::Swipe { ms, .. } => {
                        ui.label(egui::RichText::new("Takes").color(p.muted));
                        let resp = ui.add(egui::DragValue::new(ms).range(20..=3000).suffix(" ms").speed(5.0));
                        ui.label(egui::RichText::new("Drag the small dot to move where it ends.").color(p.faint).size(11.5));
                        resp
                    }
                    GestureKind::Turbo { every_ms } => {
                        ui.label(egui::RichText::new("Taps every").color(p.muted));
                        ui.add(egui::DragValue::new(every_ms).range(MIN_TURBO_MS..=2000).suffix(" ms").speed(5.0))
                    }
                    GestureKind::Pad { radius, .. } => {
                        ui.label(egui::RichText::new("Reach").color(p.muted));
                        let mut pct = *radius * 100.0;
                        let resp = ui.add(egui::Slider::new(&mut pct, 2.0..=30.0).suffix("% of the width").fixed_decimals(0));
                        *radius = pct / 100.0;
                        resp
                    }
                };
                changed |= (resp.changed() && !resp.dragged()) || resp.drag_stopped();
            });
        }

        let profile = &self.keymaps.profiles[pi];
        let clashes = profile.clashes(r);
        if !clashes.is_empty() {
            let others: Vec<String> = clashes.iter().map(|&o| format!("{} ({})", short_label(profile, o), describe(profile, o))).collect();
            ui.label(
                egui::RichText::new(format!(
                    "Shares a key with {}. Only one of them works: tap and hold keys first, then swipe and turbo keys, then pads.",
                    others.join(", ")
                ))
                .color(p.danger_text)
                .size(11.5),
            );
        }
        if kind == KeyKind::Pad || kind == KeyKind::Hold {
            ui.label(
                egui::RichText::new("One finger at a time: pressing another game key while this is held lifts this finger.")
                    .color(p.faint)
                    .size(11.5),
            );
        }
        changed
    }
}

/// A line with an arrowhead at `to`.
fn arrow(painter: &egui::Painter, from: egui::Pos2, to: egui::Pos2, stroke: egui::Stroke) {
    painter.line_segment([from, to], stroke);
    let dir = to - from;
    let len = dir.length();
    if len < 2.0 {
        return;
    }
    let d = dir / len;
    let n = egui::vec2(-d.y, d.x);
    let size = 9.0_f32.min(len * 0.5);
    let back = to - d * size;
    painter.add(egui::Shape::convex_polygon(
        vec![to, back + n * size * 0.55, back - n * size * 0.55],
        stroke.color,
        egui::Stroke::NONE,
    ));
}

fn draw_key(painter: &egui::Painter, p: &theme::Palette, rect: egui::Rect, profile: &KeyProfile, r: KeyRef, selected: bool) {
    let Some(kind) = profile.kind_of(r) else {
        return;
    };
    let Some((nx, ny)) = profile.point(r) else {
        return;
    };
    let pos = |nx: f32, ny: f32| egui::pos2(rect.left() + nx * rect.width(), rect.top() + ny * rect.height());
    let c = pos(nx, ny);
    let color = kind_color(p, kind);
    let clash = !profile.clashes(r).is_empty();
    let ring = if clash { p.red } else { color };
    let width: f32 = if selected { 3.0 } else { 2.0 };

    match (kind, r) {
        (KeyKind::Swipe, _) => {
            if let Some((ex, ey)) = swipe_end(profile, r) {
                let e = pos(ex, ey);
                arrow(painter, c, e, egui::Stroke::new(2.5_f32, color));
                painter.circle(e, 5.5, p.card, egui::Stroke::new(2.0_f32, color));
            }
        }
        (KeyKind::Pad, KeyRef::Gesture(i)) => {
            if let GestureKind::Pad { keys, radius } = profile.gestures[i].kind {
                let rad = radius * rect.width();
                painter.circle(c, rad, color.gamma_multiply(0.18), egui::Stroke::new(width, ring));
                let [u, l, d, rr] = keys.short();
                let off = (rad - 9.0).max(MARK_R + 8.0);
                for (text, dir) in [(u, egui::vec2(0.0, -1.0)), (l, egui::vec2(-1.0, 0.0)), (d, egui::vec2(0.0, 1.0)), (rr, egui::vec2(1.0, 0.0))] {
                    let at = c + dir * off;
                    painter.circle_filled(at, 8.0, p.card);
                    painter.text(at, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(10.0), p.text);
                }
                painter.circle(c, 5.0, p.card, egui::Stroke::new(width, ring));
                if selected {
                    painter.circle_stroke(c, rad + 3.0, egui::Stroke::new(1.0_f32, p.text));
                }
                return;
            }
        }
        (KeyKind::Turbo, _) => {
            painter.circle_stroke(c, MARK_R + 4.0, egui::Stroke::new(1.5_f32, ring));
        }
        _ => {}
    }
    painter.circle(c, MARK_R, p.card, egui::Stroke::new(width, ring));
    if selected {
        painter.circle_stroke(c, MARK_R + if kind == KeyKind::Turbo { 7.0 } else { 3.5 }, egui::Stroke::new(1.0_f32, p.text));
    }
    painter.text(c, egui::Align2::CENTER_CENTER, short_label(profile, r), egui::FontId::proportional(9.5), p.text);
}

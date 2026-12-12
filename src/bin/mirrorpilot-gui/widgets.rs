//! Small themed widgets shared by every screen: buttons, pills, fact chips, cards,
//! selection boxes, stat tiles and the search field.

use crate::icons::{self, Icon};
use crate::theme::{self, Palette, R_LG, R_MD, R_SM};
use eframe::egui::{self, Color32, CornerRadius, Margin, Rect, Sense, Stroke, StrokeKind, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Teal fill — the one primary action of a surface.
    Primary,
    /// Neutral outlined button.
    Secondary,
    /// Red outline — stopping something.
    Danger,
    /// Amber outline — taking control back from agents.
    Caution,
    /// No frame until hovered.
    Ghost,
}

pub struct Btn<'a> {
    kind: Kind,
    icon: Option<Icon>,
    text: &'a str,
    small: bool,
    enabled: bool,
    min_width: f32,
    menu: bool,
    focusable: bool,
}

impl<'a> Btn<'a> {
    pub fn new(kind: Kind, text: &'a str) -> Self {
        Self {
            kind,
            icon: None,
            text,
            small: false,
            enabled: true,
            min_width: 0.0,
            menu: false,
            focusable: true,
        }
    }
    pub fn primary(text: &'a str) -> Self {
        Self::new(Kind::Primary, text)
    }
    pub fn secondary(text: &'a str) -> Self {
        Self::new(Kind::Secondary, text)
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// A small down chevron after the text, for a button that opens a menu.
    pub fn menu(mut self) -> Self {
        self.menu = true;
        self
    }
    /// Whether Tab and Shift+Tab can reach the button (on by default). Off, it still
    /// works with the mouse.
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let p = theme::pal(ui.ctx());
        let h = if self.small { 28.0 } else { 32.0 };
        let font = theme::strong(if self.small { 12.0 } else { 12.5 });
        let pad = if self.small { 10.0 } else { 12.0 };
        let icon_sz = 15.0;
        let (fg, bg, border) = colors(&p, self.kind, self.enabled);
        let galley = ui.painter().layout_no_wrap(self.text.to_string(), font, fg);
        let mut w = galley.size().x + pad * 2.0;
        if self.icon.is_some() {
            w += icon_sz + if self.text.is_empty() { 0.0 } else { 6.0 };
        }
        if self.text.is_empty() {
            w = h;
        }
        if self.menu {
            w += CHEVRON_GAP + CHEVRON_W;
        }
        let w = w.max(self.min_width);
        let sense = if self.enabled && self.focusable {
            Sense::click()
        } else if self.enabled {
            Sense::CLICK
        } else {
            Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), sense);
        if ui.is_rect_visible(rect) {
            let hovered = self.enabled && resp.hovered();
            let pressed = self.enabled && resp.is_pointer_button_down_on();
            let bg = match (self.kind, hovered, pressed) {
                (Kind::Primary, true, _) => brighten(bg, if p.dark { 18 } else { -14 }),
                (_, _, true) => {
                    if p.dark {
                        theme::INK_600
                    } else {
                        Color32::from_rgb(0xD5, 0xDE, 0xE9)
                    }
                }
                (Kind::Ghost, true, false) | (Kind::Secondary, true, false) => {
                    if p.dark {
                        theme::INK_700
                    } else {
                        Color32::from_rgb(0xEE, 0xF2, 0xF7)
                    }
                }
                (Kind::Danger, true, false) => p.red_tint,
                (Kind::Caution, true, false) => p.amber_tint,
                _ => bg,
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                CornerRadius::same(R_SM),
                bg,
                Stroke::new(1.0_f32, border),
                StrokeKind::Inside,
            );
            let content_w = galley.size().x
                + self
                    .icon
                    .map(|_| icon_sz + if self.text.is_empty() { 0.0 } else { 6.0 })
                    .unwrap_or(0.0)
                + if self.menu { CHEVRON_GAP + CHEVRON_W } else { 0.0 };
            let mut x = rect.center().x - content_w / 2.0;
            if let Some(icon) = self.icon {
                let r = Rect::from_center_size(
                    egui::pos2(x + icon_sz / 2.0, rect.center().y),
                    Vec2::splat(icon_sz),
                );
                let icon_color = match self.kind {
                    Kind::Danger if self.enabled => p.red,
                    _ => fg,
                };
                icons::paint(painter, r, icon, icon_color);
                x += icon_sz + 6.0;
            }
            let text_w = galley.size().x;
            painter.galley(
                egui::pos2(x, rect.center().y - galley.size().y / 2.0),
                galley,
                fg,
            );
            if self.menu {
                let cx = x + text_w + CHEVRON_GAP + CHEVRON_W / 2.0;
                let cy = rect.center().y + 1.0;
                let (hw, hh) = (CHEVRON_W / 2.0, CHEVRON_W / 4.0);
                painter.add(egui::epaint::PathShape::line(
                    vec![
                        egui::pos2(cx - hw, cy - hh),
                        egui::pos2(cx, cy + hh),
                        egui::pos2(cx + hw, cy - hh),
                    ],
                    Stroke::new(1.5_f32, fg),
                ));
            }
            if resp.has_focus() {
                painter.rect_stroke(
                    rect.expand(2.0),
                    CornerRadius::same(R_SM + 2),
                    Stroke::new(1.5_f32, p.accent),
                    StrokeKind::Outside,
                );
            }
        }
        if self.enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        }
    }
}

/// Width of a menu button's chevron, and the space before it.
const CHEVRON_W: f32 = 8.0;
const CHEVRON_GAP: f32 = 6.0;

fn brighten(c: Color32, d: i16) -> Color32 {
    let f = |v: u8| (v as i16 + d).clamp(0, 255) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

fn colors(p: &Palette, kind: Kind, enabled: bool) -> (Color32, Color32, Color32) {
    if !enabled {
        let fg = p.faint.gamma_multiply(0.75);
        return (
            fg,
            if kind == Kind::Ghost {
                Color32::TRANSPARENT
            } else {
                p.sunken
            },
            if kind == Kind::Ghost {
                Color32::TRANSPARENT
            } else {
                p.border
            },
        );
    }
    match kind {
        Kind::Primary => (p.on_accent, p.accent, p.accent),
        Kind::Secondary => (
            p.text,
            if p.dark { p.raised } else { Color32::WHITE },
            p.border_strong,
        ),
        Kind::Danger => (
            p.danger_text,
            Color32::TRANSPARENT,
            p.red.gamma_multiply(0.6),
        ),
        Kind::Caution => (p.amber, Color32::TRANSPARENT, p.amber.gamma_multiply(0.7)),
        Kind::Ghost => (p.muted, Color32::TRANSPARENT, Color32::TRANSPARENT),
    }
}

/// 30×30 outlined icon button with a required tooltip.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> egui::Response {
    let p = theme::pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let bg = if hovered {
            if p.dark {
                theme::INK_700
            } else {
                Color32::from_rgb(0xEE, 0xF2, 0xF7)
            }
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(R_SM),
            bg,
            Stroke::new(1.0_f32, p.border),
            StrokeKind::Inside,
        );
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
            icon,
            if hovered { p.text } else { p.muted },
        );
    }
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Live,
    Agent,
    Paused,
    Error,
    Idle,
}

fn tone_colors(p: &Palette, tone: Tone) -> (Color32, Color32) {
    match tone {
        Tone::Live => (p.accent, p.accent_tint),
        Tone::Agent => (p.sky, p.sky_tint),
        Tone::Paused => (p.amber, p.amber_tint),
        Tone::Error => (p.red, p.red_tint),
        Tone::Idle => (p.muted, p.raised),
    }
}

/// Rounded status pill: dot + word. Color is never the only signal.
pub fn pill(ui: &mut egui::Ui, tone: Tone, text: &str) -> egui::Response {
    let p = theme::pal(ui.ctx());
    let (fg, bg) = tone_colors(&p, tone);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::strong(11.5), fg);
    let size = egui::vec2(galley.size().x + 9.0 + 7.0 + 6.0 + 9.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), bg);
    painter.circle_filled(
        egui::pos2(rect.left() + 9.0 + 3.5, rect.center().y),
        3.5,
        fg,
    );
    painter.galley(
        egui::pos2(
            rect.left() + 9.0 + 7.0 + 6.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        fg,
    );
    resp
}

/// Small neutral chip with an optional icon, e.g. "Wi-Fi", "82 %".
pub fn fact(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    text: &str,
    trailing: Option<(Icon, Color32)>,
) -> egui::Response {
    let p = theme::pal(ui.ctx());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::body(11.5), p.muted);
    let isz = 13.0;
    let mut w = galley.size().x + 14.0;
    if icon.is_some() {
        w += isz + 5.0;
    }
    if trailing.is_some() {
        w += isz + 2.0;
    }
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 22.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), p.raised);
    let mut x = rect.left() + 7.0;
    if let Some(icon) = icon {
        icons::paint(
            painter,
            Rect::from_center_size(egui::pos2(x + isz / 2.0, rect.center().y), Vec2::splat(isz)),
            icon,
            p.muted,
        );
        x += isz + 5.0;
    }
    let gw = galley.size().x;
    painter.galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        p.muted,
    );
    x += gw + 2.0;
    if let Some((icon, color)) = trailing {
        icons::paint(
            painter,
            Rect::from_center_size(egui::pos2(x + isz / 2.0, rect.center().y), Vec2::splat(isz)),
            icon,
            color,
        );
    }
    resp
}

/// Square selection box drawn like the mockup (teal fill + check when on).
pub fn select_box(ui: &mut egui::Ui, on: bool, tooltip: &str) -> egui::Response {
    let p = theme::pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let r = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
    let painter = ui.painter();
    if on {
        painter.rect_filled(r, CornerRadius::same(5), p.accent);
        icons::paint(painter, r.shrink(2.0), Icon::Check, p.on_accent);
    } else {
        let stroke = if resp.hovered() {
            p.accent
        } else {
            p.border_strong
        };
        painter.rect_stroke(
            r,
            CornerRadius::same(5),
            Stroke::new(1.5_f32, stroke),
            StrokeKind::Inside,
        );
    }
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Bordered card frame.
pub fn card(p: &Palette, selected: bool) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.card)
        .stroke(Stroke::new(
            if selected { 2.0_f32 } else { 1.0 },
            if selected { p.accent } else { p.border },
        ))
        .corner_radius(CornerRadius::same(R_LG))
        // The thicker selected border eats 1 px: keep content from shifting.
        .inner_margin(Margin::same(if selected { 13 } else { 14 }))
}

/// Plain panel used for sections on settings-like pages.
pub fn section(p: &Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(R_MD))
        .inner_margin(Margin::same(16))
}

/// One tile of the summary strip on top of Devices.
pub fn stat(ui: &mut egui::Ui, width: f32, value: &str, value_color: Color32, label: &str) {
    let p = theme::pal(ui.ctx());
    egui::Frame::NONE
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(R_MD))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    egui::RichText::new(value)
                        .font(theme::strong(20.0))
                        .color(value_color),
                );
                ui.add(
                    egui::Label::new(egui::RichText::new(label).size(11.5).color(p.faint))
                        .truncate(),
                );
            });
        });
}

pub fn heading(ui: &mut egui::Ui, text: &str) {
    let p = theme::pal(ui.ctx());
    ui.label(
        egui::RichText::new(text)
            .font(theme::strong(theme::HEADING))
            .color(p.text),
    );
}

pub fn caption(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = theme::pal(ui.ctx());
    ui.label(
        egui::RichText::new(text)
            .size(theme::CAPTION)
            .color(p.faint),
    )
}

pub fn muted(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = theme::pal(ui.ctx());
    ui.label(egui::RichText::new(text).size(12.5).color(p.muted))
}

/// Search field with a magnifier and a keyboard hint. Returns the TextEdit response.
pub fn search_field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    id: egui::Id,
) -> egui::Response {
    let p = theme::pal(ui.ctx());
    let mut out = None;
    egui::Frame::NONE
        .fill(p.sunken)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(R_SM))
        .inner_margin(Margin::symmetric(9, 0))
        .show(ui, |ui| {
            ui.set_height(32.0);
            ui.set_width(width - 18.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                icons::show(ui, Icon::Search, 15.0, p.faint);
                let kbd_w = 46.0;
                let edit_w = (ui.available_width() - kbd_w - 8.0).max(40.0);
                out = Some(
                    ui.add(
                        egui::TextEdit::singleline(text)
                            .id(id)
                            .hint_text(egui::RichText::new(hint).color(p.faint))
                            .frame(false)
                            .desired_width(edit_w)
                            .font(theme::body(12.5))
                            .text_color(p.text),
                    ),
                );
                let galley = ui.painter().layout_no_wrap(
                    "Ctrl K".into(),
                    egui::FontId::monospace(10.5),
                    p.faint,
                );
                let (r, _) = ui
                    .allocate_exact_size(egui::vec2(galley.size().x + 10.0, 18.0), Sense::hover());
                ui.painter().rect_stroke(
                    r,
                    CornerRadius::same(4),
                    Stroke::new(1.0_f32, p.border_strong),
                    StrokeKind::Inside,
                );
                ui.painter()
                    .galley(r.center() - galley.size() / 2.0, galley, p.faint);
            });
        });
    out.expect("search field rendered")
}

/// A thin vertical separator for toolbars.
pub fn vsep(ui: &mut egui::Ui) {
    let p = theme::pal(ui.ctx());
    let (r, _) = ui.allocate_exact_size(egui::vec2(9.0, 20.0), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1.0_f32, p.border));
}

/// Two-state switch used on settings pages.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let p = theme::pal(ui.ctx());
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let bg = if *on { p.accent } else { p.border_strong };
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t);
    ui.painter().circle_filled(
        egui::pos2(x, rect.center().y),
        7.0,
        if p.dark && !*on {
            p.text
        } else {
            Color32::WHITE
        },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A settings row: title + description on the left, control on the right.
pub fn setting_row(
    ui: &mut egui::Ui,
    title: &str,
    desc: &str,
    control: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let p = theme::pal(ui.ctx());
    let mut changed = false;
    ui.horizontal(|ui| {
        let w = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2((w - 220.0).max(160.0), 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    egui::RichText::new(title)
                        .font(theme::strong(13.0))
                        .color(p.text),
                );
                if !desc.is_empty() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(desc).size(11.5).color(p.faint))
                            .wrap(),
                    );
                }
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            changed = control(ui);
        });
    });
    changed
}

/// Thin horizontal divider spanning the available width.
pub fn hdivider(ui: &mut egui::Ui) {
    let p = theme::pal(ui.ctx());
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, p.border));
}

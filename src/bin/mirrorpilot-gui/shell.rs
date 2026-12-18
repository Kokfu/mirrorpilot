//! App shell: left rail (brand, five destinations, agent status + Take over on every
//! page), page top bar, and toasts.

use super::*;
use crate::icons::{self, Icon};
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn, Kind, Tone};
use eframe::egui::{CornerRadius, Margin, Rect, Sense, Stroke, Vec2};

const RAIL_W: f32 = 216.0;
const RAIL_COMPACT_W: f32 = 64.0;
/// Below this window width the rail collapses to icons (labels move into tooltips).
const COMPACT_BELOW: f32 = 860.0;

impl Page {
    pub(super) const ALL: [Page; 5] = [
        Page::Devices,
        Page::Group,
        Page::Automations,
        Page::Agents,
        Page::Settings,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Page::Devices => "Devices",
            Page::Group => "Group Control",
            Page::Automations => "Automations",
            Page::Agents => "AI Agents",
            Page::Settings => "Settings",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::Devices => Icon::Phone,
            Page::Group => Icon::Group,
            Page::Automations => Icon::Flow,
            Page::Agents => Icon::Agent,
            Page::Settings => Icon::Gear,
        }
    }
}

impl MirrorApp {
    pub(super) fn rail(&mut self, ctx: &egui::Context, p: &Palette) {
        let compact = ctx.screen_rect().width() < COMPACT_BELOW;
        let w = if compact { RAIL_COMPACT_W } else { RAIL_W };
        egui::SidePanel::left("rail")
            .resizable(false)
            .exact_width(w)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(p.rail).inner_margin(Margin {
                left: 10,
                right: 10,
                top: 14,
                bottom: 14,
            }))
            .show(ctx, |ui| {
                // Right border (inside the panel so it isn't clipped).
                let r = ui.max_rect();
                ui.painter().with_clip_rect(ctx.screen_rect()).vline(
                    r.right() + 9.5,
                    ctx.screen_rect().y_range(),
                    Stroke::new(1.0_f32, p.border),
                );

                // Agent status pinned to the bottom of the rail.
                egui::TopBottomPanel::bottom("rail_footer")
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| {
                        ui.add_space(8.0);
                        self.agent_card(ui, p, compact);
                    });

                // Brand.
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    let (mr, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                    icons::paint_mark(ui.painter(), mr);
                    if !compact {
                        ui.add_space(2.0);
                        wordmark(ui, p);
                    }
                });
                ui.add_space(16.0);

                let online = self.devices.iter().filter(|d| d.online).count();
                for page in Page::ALL {
                    let count = match page {
                        Page::Devices if online > 0 => Some(online.to_string()),
                        Page::Automations if self.auto_running => Some("running".to_string()),
                        Page::Automations if !self.automations.is_empty() => {
                            Some(self.automations.len().to_string())
                        }
                        Page::Group if self.sync_ctrl.is_enabled() => Some("on".to_string()),
                        _ => None,
                    };
                    if nav_item(ui, p, page, self.page == page, count.as_deref(), compact) {
                        self.page = page;
                    }
                }
            });
    }

    /// Agent status + Take over: visible on every page.
    fn agent_card(&mut self, ui: &mut egui::Ui, p: &Palette, compact: bool) {
        let paused = self.agent_paused;
        let mut toggle = false;
        if compact {
            let (r, resp) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
            let color = if paused { p.amber } else { p.sky };
            ui.painter().rect_filled(
                r,
                CornerRadius::same(theme::R_MD),
                if paused { p.amber_tint } else { p.sky_tint },
            );
            icons::paint(
                ui.painter(),
                Rect::from_center_size(r.center(), Vec2::splat(20.0)),
                Icon::Hand,
                color,
            );
            let tip = if paused {
                "Agents are paused: they can look but not touch. Click to let them continue."
            } else {
                "Agents can control your phones. Click to take over."
            };
            toggle = resp
                .on_hover_text(tip)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked();
        } else {
            egui::Frame::NONE
                .fill(p.sunken)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(CornerRadius::same(theme::R_MD))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if paused {
                        widgets::pill(ui, Tone::Paused, "Agents paused");
                        let text = if self.agent_pause_unreadable {
                            "The pause setting couldn't be read, so agents are held paused to be safe."
                        } else {
                            "You're in control. Agents can look, but can't tap or type."
                        };
                        ui.add(egui::Label::new(egui::RichText::new(text).size(11.5).color(p.muted)).wrap());
                        toggle = full_width(ui, Btn::secondary("Let agents continue").icon(Icon::Play));
                    } else {
                        widgets::pill(ui, Tone::Agent, "Agents can control");
                        let line = self
                            .agents_ui
                            .status_line()
                            .unwrap_or_else(|| "Connected AI apps may use your phones.".to_string());
                        ui.add(egui::Label::new(egui::RichText::new(line).size(11.5).color(p.muted)).wrap());
                        toggle = full_width(ui, Btn::new(Kind::Caution, "Take over").icon(Icon::Hand));
                    }
                    });
                });
        }
        if toggle {
            self.set_agents_paused(!paused);
        }
    }

    pub(super) fn set_agents_paused(&mut self, pause: bool) {
        match set_agent_paused(pause, Some("GUI Human Takeover")) {
            Ok(()) => {
                self.refresh_agent_pause();
                self.set_toast(
                    true,
                    if pause {
                        "You're in control. AI agents are paused."
                    } else {
                        "AI agents can continue."
                    },
                );
            }
            Err(e) => self.set_toast(false, format!("Couldn't change agent access: {e}")),
        }
    }

    pub(super) fn toasts(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(toast) = self.toast.as_ref() else {
            return;
        };
        let lift = if self.page == Page::Devices && !self.selected.is_empty() {
            84.0
        } else {
            0.0
        };
        let mut dismiss = false;
        let mut click = None;
        let mut update_click = None;
        egui::Area::new(egui::Id::new("toast"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-20.0, -20.0 - lift))
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                let (fg, tint) = if toast.ok {
                    (p.accent, p.accent_tint)
                } else {
                    (p.red, p.red_tint)
                };
                egui::Frame::NONE
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border_strong))
                    .corner_radius(CornerRadius::same(theme::R_MD))
                    .inner_margin(Margin {
                        left: 12,
                        right: 8,
                        top: 10,
                        bottom: 10,
                    })
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 6],
                        blur: 20,
                        spread: 0,
                        color: p.shadow,
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 11.0, tint);
                            icons::paint(
                                ui.painter(),
                                r.shrink(4.0),
                                if toast.ok { Icon::Check } else { Icon::Close },
                                fg,
                            );
                            ui.add(
                                egui::Label::new(egui::RichText::new(&toast.message).color(p.text))
                                    .wrap(),
                            );
                            if widgets::icon_button(ui, Icon::Close, "Dismiss").clicked() {
                                dismiss = true;
                            }
                        });
                        if let Some(action) = &toast.action {
                            click = Self::toast_buttons(ui, action);
                        }
                        if let Some(kind) = &toast.update {
                            update_click = Self::update_toast_buttons(ui, kind);
                        }
                    });
            });
        if dismiss {
            self.toast = None;
        }
        if let Some(kind) = update_click {
            self.update_toast_click(ctx, kind);
        }
        if let Some(click) = click {
            self.failure_click(click);
        }
    }
}

fn full_width(ui: &mut egui::Ui, btn: Btn<'_>) -> bool {
    btn.min_width(ui.available_width()).show(ui).clicked()
}

fn wordmark(ui: &mut egui::Ui, p: &Palette) {
    // "Pilot" in teal on dark only; single-color ink on light (brand sheet rule).
    let font = egui::FontId::new(16.5, theme::bold());
    let mut job = egui::text::LayoutJob::default();
    job.append(
        "Mirror",
        0.0,
        egui::TextFormat::simple(font.clone(), p.text),
    );
    job.append(
        "Pilot",
        0.0,
        egui::TextFormat::simple(font, if p.dark { p.accent } else { p.text }),
    );
    ui.label(job);
}

fn nav_item(
    ui: &mut egui::Ui,
    p: &Palette,
    page: Page,
    on: bool,
    count: Option<&str>,
    compact: bool,
) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), Sense::click());
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect, CornerRadius::same(theme::R_SM), p.nav_on);
        painter.rect_filled(
            Rect::from_min_size(rect.left_top(), egui::vec2(2.5, rect.height())),
            CornerRadius {
                nw: 3,
                sw: 3,
                ne: 0,
                se: 0,
            },
            p.accent,
        );
    } else if resp.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::R_SM),
            if p.dark { theme::INK_850 } else { p.raised },
        );
    }
    let fg = if on { p.text } else { p.muted };
    let icon_x = if compact {
        rect.center().x
    } else {
        rect.left() + 21.0
    };
    icons::paint(
        painter,
        Rect::from_center_size(egui::pos2(icon_x, rect.center().y), Vec2::splat(18.0)),
        page.icon(),
        if on { p.accent } else { fg },
    );
    if !compact {
        painter.text(
            egui::pos2(rect.left() + 42.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            page.title(),
            if on {
                theme::strong(13.0)
            } else {
                theme::body(13.0)
            },
            fg,
        );
        if let Some(c) = count {
            painter.text(
                egui::pos2(rect.right() - 10.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                c,
                theme::body(11.0),
                p.faint,
            );
        }
    }
    let resp = if compact {
        resp.on_hover_text(page.title())
    } else {
        resp
    };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Page header: title on the left, controls laid out right-to-left by `right`.
pub(super) fn top_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    right: impl FnOnce(&mut egui::Ui),
) {
    egui::TopBottomPanel::top(egui::Id::new(("top_bar", title)))
        .show_separator_line(false)
        .exact_height(56.0)
        .frame(
            egui::Frame::NONE
                .fill(if p.dark { p.bg } else { p.rail })
                .inner_margin(Margin::symmetric(20, 0)),
        )
        .show_inside(ui, |ui| {
            let r = ui.max_rect();
            ui.painter().hline(
                (r.left() - 20.0)..=(r.right() + 20.0),
                r.bottom(),
                Stroke::new(1.0_f32, p.border),
            );
            ui.horizontal_centered(|ui| {
                ui.label(
                    egui::RichText::new(title)
                        .font(theme::strong(17.0))
                        .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    right(ui);
                });
            });
        });
}

/// Standard padded, scrollable page body.
pub(super) fn page_body(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui)) {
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
                    ui.set_max_width(ui.available_width().min(920.0));
                    add(ui);
                    ui.add_space(12.0);
                });
        });
}

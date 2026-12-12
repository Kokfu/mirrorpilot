//! First-run guide: a four-step checklist that stands in for the empty Devices page
//! until the first phone is mirrored. It advances by itself as tools appear, a phone
//! shows up, the phone is authorized and a mirror window opens.

use super::*;
use crate::icons::{self, Icon};
use crate::shell;
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn};
use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, CornerRadius, Margin, Rect, Sense, Stroke, Vec2};

/// eframe storage key: set once the guide is finished or skipped.
pub(super) const ONBOARDED_KEY: &str = "mirrorpilot.onboarded";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Brand {
    Xiaomi,
    Samsung,
    Oppo,
    Huawei,
    Other,
}

impl Brand {
    const ALL: [(Brand, &'static str); 5] = [
        (Brand::Xiaomi, "Xiaomi / Redmi"),
        (Brand::Samsung, "Samsung"),
        (Brand::Oppo, "OPPO / OnePlus"),
        (Brand::Huawei, "Huawei / Honor"),
        (Brand::Other, "Others"),
    ];

    /// Three how-to cards: unlock developer mode, turn on USB debugging, allow.
    /// `**text**` is shown in bold.
    fn tips(self) -> [&'static str; 3] {
        match self {
            Brand::Xiaomi => [
                "Settings → **About phone** → tap **MIUI version** (or **OS version**) 7 times.",
                "Settings → **Additional settings** → **Developer options** → turn on **USB debugging** and **USB debugging (Security settings)**.",
                "Plug in the cable. Tick **Always allow from this computer**, then tap **Allow**.",
            ],
            Brand::Samsung => [
                "Settings → **About phone** → **Software information** → tap **Build number** 7 times.",
                "Settings → **Developer options** → turn on **USB debugging**.",
                "Plug in the cable. Tick **Always allow from this computer**, then tap **Allow**.",
            ],
            Brand::Oppo => [
                "Settings → **About device** → **Version** → tap **Build number** 7 times.",
                "Settings → **Additional settings** → **Developer options** → turn on **USB debugging**. To type and tap from the PC, also turn off **Disable permission monitoring** if you see it.",
                "Plug in the cable. Tick **Always allow from this computer**, then tap **Allow**.",
            ],
            Brand::Huawei => [
                "Settings → **About phone** → tap **Build number** 7 times.",
                "Settings → **System & updates** → **Developer options** → turn on **USB debugging** and **Allow ADB debugging in charge only mode**.",
                "Plug in the cable. If asked, choose **Transfer files**. Tick **Always allow from this computer**, then tap **Allow**.",
            ],
            Brand::Other => [
                "Settings → **About phone** → tap **Build number** 7 times.",
                "Settings → **System** → **Developer options** → turn on **USB debugging**.",
                "Plug in the cable. Tick **Always allow from this computer**, then tap **Allow**.",
            ],
        }
    }

    /// Best guess from a connected phone's model / maker string.
    fn guess(text: &str) -> Option<Brand> {
        let t = text.to_lowercase();
        if ["xiaomi", "redmi", "poco", "mi "]
            .iter()
            .any(|k| t.contains(k))
        {
            Some(Brand::Xiaomi)
        } else if t.contains("samsung") || t.starts_with("sm-") || t.starts_with("sm_") {
            Some(Brand::Samsung)
        } else if ["oppo", "oneplus", "realme", "cph"]
            .iter()
            .any(|k| t.contains(k))
        {
            Some(Brand::Oppo)
        } else if ["huawei", "honor", "nova"].iter().any(|k| t.contains(k)) {
            Some(Brand::Huawei)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Help {
    Cable,
    Unauthorized,
}

pub(super) struct Onboarding {
    /// Guide is showing (not finished or skipped).
    pub active: bool,
    pub brand: Brand,
    /// Step the user clicked in the checklist; cleared whenever the real step moves.
    pub viewing: Option<u8>,
    pub last_step: u8,
    pub help: Option<Help>,
}

impl Onboarding {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            brand: Brand::Xiaomi,
            viewing: None,
            last_step: 0,
            help: None,
        }
    }
}

/// Should the guide open for this profile? Only when it was never finished and the
/// profile has no sign of earlier use (named phones, saved Wi-Fi hosts or PINs).
pub(super) fn should_start(onboarded: bool, opts: &MirrorOptions) -> bool {
    !onboarded
        && opts.device_aliases.is_empty()
        && opts.saved_wifi_hosts.is_empty()
        && opts.device_notes.is_empty()
}

const STEPS: [(&str, &str); 4] = [
    ("Get the phone tools", "adb and scrcpy, both free"),
    ("Allow USB debugging", "A one-time phone setting"),
    ("Connect your phone", "USB cable. Wi-Fi comes next"),
    ("See your screen", "Your first mirror window"),
];

impl MirrorApp {
    /// The step the setup has actually reached (1–4), or 5 when a phone is mirrored.
    fn onboarding_step(&self) -> u8 {
        if !(self.adb_ready && self.scrcpy_ready) {
            1
        } else if self.devices.is_empty() {
            2
        } else if !self.devices.iter().any(|d| d.online) {
            3
        } else if !self.devices.iter().any(|d| d.mirroring) {
            4
        } else {
            5
        }
    }

    pub(super) fn finish_onboarding(&mut self, toast: bool) {
        self.onboarding.active = false;
        self.onboarded = true;
        if toast {
            self.set_toast(
                true,
                "You're all set. Your phones live on this page from now on.",
            );
        }
    }

    pub(super) fn first_run_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::pal(ctx);
        let step = self.onboarding_step();
        if step >= 5 {
            self.finish_onboarding(true);
            return;
        }
        if step != self.onboarding.last_step {
            // Auto-advance: drop any step the user was looking at, and pre-pick the
            // phone's brand for the tips once one shows up.
            self.onboarding.last_step = step;
            self.onboarding.viewing = None;
            self.onboarding.help = None;
            if let Some(b) = self.devices.iter().find_map(|d| {
                let s = format!(
                    "{} {} {}",
                    d.model.as_deref().unwrap_or(""),
                    d.product.as_deref().unwrap_or(""),
                    d.device_name.as_deref().unwrap_or("")
                );
                Brand::guess(&s)
            }) {
                self.onboarding.brand = b;
            }
        }
        let view = self.onboarding.viewing.unwrap_or(step);

        shell::top_bar(ui, &p, "Set up your first phone", |ui| {
            if Btn::secondary("Skip to Devices").small().show(ui).clicked() {
                self.finish_onboarding(false);
            }
        });

        egui::SidePanel::left("onboard_steps")
            .resizable(false)
            .exact_width(236.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::NONE
                    .fill(p.rail)
                    .inner_margin(Margin::symmetric(16, 20)),
            )
            .show_inside(ui, |ui| {
                let r = ui.max_rect();
                ui.painter().vline(
                    r.right() + 16.0,
                    (r.top() - 20.0)..=(r.bottom() + 20.0),
                    Stroke::new(1.0_f32, p.border),
                );
                for (i, (t, d)) in STEPS.iter().enumerate() {
                    let n = i as u8 + 1;
                    if step_row(ui, &p, n, t, d, n < step, n == view) {
                        self.onboarding.viewing = if n == step { None } else { Some(n) };
                    }
                    ui.add_space(4.0);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    if ui
                        .link(egui::RichText::new("Connect over Wi-Fi instead").color(p.accent))
                        .clicked()
                    {
                        self.add_tab = devices::AddTab::Pair;
                        self.show_add_device = true;
                    }
                    widgets::caption(ui, "No cable at hand?");
                });
            });

        shell::page_body(ui, &p, |ui| {
            ui.label(
                egui::RichText::new(format!("STEP {view} OF 4"))
                    .font(theme::strong(12.0))
                    .color(p.accent),
            );
            ui.add_space(2.0);
            match view {
                1 => self.onboard_tools(ui, &p),
                2 => self.onboard_usb(ui, &p, step),
                3 => self.onboard_connect(ui, &p, step),
                _ => self.onboard_mirror(ui, &p, step),
            }
        });
    }

    fn onboard_tools(&mut self, ui: &mut egui::Ui, p: &Palette) {
        title(ui, p, "Get the phone tools");
        widgets::muted(ui, "MirrorPilot uses two free, widely used tools: Android's own platform tools (to talk to the phone) and scrcpy (to show its screen). Nothing is installed on your phone.");
        ui.add_space(14.0);
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            tool_row(ui, p, "Android platform tools (adb)", self.adb_ready);
            ui.add_space(6.0);
            tool_row(ui, p, "scrcpy", self.scrcpy_ready);
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let missing = !(self.adb_ready && self.scrcpy_ready);
            if missing
                && Btn::primary("Install them for me")
                    .icon(Icon::Package)
                    .show(ui)
                    .on_hover_text("Opens the Windows package manager (WinGet) to install them")
                    .clicked()
            {
                match launch_winget_prereq_install() {
                    Ok(()) => self.set_toast(
                        true,
                        "Installer opened. This page moves on by itself when it finishes.",
                    ),
                    Err(e) => self.set_toast(false, e),
                }
            }
            if Btn::secondary("Check again")
                .icon(Icon::Refresh)
                .show(ui)
                .clicked()
            {
                self.send(WorkerCmd::Refresh);
            }
        });
        if self.adb_ready && self.scrcpy_ready {
            ui.add_space(10.0);
            widgets::muted(ui, "Both tools are ready.");
        }
    }

    fn onboard_usb(&mut self, ui: &mut egui::Ui, p: &Palette, step: u8) {
        title(ui, p, "Let your computer talk to your phone");
        widgets::muted(ui, "Android hides this switch so it isn't turned on by accident. You only do this once per phone. MirrorPilot never installs anything on your phone.");
        ui.add_space(14.0);
        let full = ui.available_width();
        let mut brand = self.onboarding.brand;
        ui.horizontal(|ui| devices::segmented(ui, p, &mut brand, &Brand::ALL));
        self.onboarding.brand = brand;
        ui.add_space(12.0);

        let tips = brand.tips();
        let heads = [
            "1 · UNLOCK DEVELOPER MODE",
            "2 · TURN ON USB DEBUGGING",
            "3 · TAP \"ALLOW\" ON THE PHONE",
        ];
        let gap = 12.0;
        let w = ((full - gap * 2.0) / 3.0).max(150.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for i in 0..3 {
                ui.allocate_ui_with_layout(
                    egui::vec2(w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        widgets::card(p, false).show(ui, |ui| {
                            ui.set_width(w - 28.0);
                            ui.set_min_height(230.0);
                            ui.label(
                                egui::RichText::new(heads[i])
                                    .font(theme::strong(11.5))
                                    .color(p.accent),
                            );
                            ui.add_space(8.0);
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 96.0),
                                Sense::hover(),
                            );
                            phone_illustration(ui.painter(), r, p, i);
                            ui.add_space(8.0);
                            rich(ui, p, tips[i]);
                        });
                    },
                );
            }
        });
        ui.add_space(14.0);
        if step <= 2 {
            self.listening_panel(ui, p);
        }
    }

    fn onboard_connect(&mut self, ui: &mut egui::Ui, p: &Palette, step: u8) {
        if step < 3 {
            title(ui, p, "Plug your phone in");
            widgets::muted(ui, "Use a data cable: charge-only cables won't work. This page moves on as soon as the phone appears.");
            ui.add_space(14.0);
            self.listening_panel(ui, p);
            return;
        }
        let waiting: Vec<DeviceInfo> = self.devices.iter().filter(|d| !d.online).cloned().collect();
        title(ui, p, "Tap Allow on your phone");
        widgets::muted(ui, "Your phone is connected but hasn't trusted this computer yet. Unlock it and look for the \"Allow USB debugging?\" message.");
        ui.add_space(14.0);
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for d in &waiting {
                ui.horizontal(|ui| {
                    icons::show(ui, Icon::Phone, 18.0, p.muted);
                    ui.label(
                        egui::RichText::new(d.display_name())
                            .font(theme::strong(13.0))
                            .color(p.text),
                    );
                    let state = if d.state == "unauthorized" {
                        "waiting for Allow"
                    } else {
                        "not responding yet"
                    };
                    widgets::caption(ui, state);
                });
            }
            ui.add_space(8.0);
            rich(
                ui,
                p,
                "Tick **Always allow from this computer**, then tap **Allow**.",
            );
        });
        ui.add_space(12.0);
        self.help_links(ui, p);
    }

    fn onboard_mirror(&mut self, ui: &mut egui::Ui, p: &Palette, step: u8) {
        title(ui, p, "See your phone on your PC");
        if step < 4 {
            widgets::muted(ui, "Once your phone is connected, one click opens it in a window you can use with your mouse and keyboard.");
            return;
        }
        widgets::muted(ui, "Your phone is ready. Open it in a window: click and scroll with the mouse, type with your keyboard.");
        ui.add_space(14.0);
        let ready: Vec<DeviceInfo> = self.devices.iter().filter(|d| d.online).cloned().collect();
        for d in ready {
            widgets::card(p, false).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::show(ui, Icon::Phone, 22.0, p.accent);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(d.display_name())
                                .font(theme::strong(14.0))
                                .color(p.text),
                        );
                        let meta = [
                            d.model.clone().filter(|m| *m != d.display_name()),
                            d.android_version.as_ref().map(|v| format!("Android {v}")),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ");
                        widgets::caption(ui, &meta);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::primary("Mirror").icon(Icon::Play).show(ui).clicked() {
                            self.send(WorkerCmd::Start {
                                serial: d.serial.clone(),
                                label: d.display_name(),
                                opts: self.options.clone(),
                            });
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
    }

    /// "Waiting for your phone…" with a pulsing ring, help links and the Wi-Fi way out.
    fn listening_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        egui::Frame::NONE
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.border_strong))
            .corner_radius(CornerRadius::same(theme::R_LG))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let t = ui.input(|i| i.time) as f32;
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                    let pulse = (t * 1.6).sin() * 0.5 + 0.5;
                    ui.painter()
                        .circle_filled(r.center(), 16.0 + pulse * 5.0, p.accent_tint);
                    ui.painter()
                        .circle_stroke(r.center(), 15.0, Stroke::new(2.0_f32, p.accent));
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(r.center(), Vec2::splat(16.0)),
                        Icon::Usb,
                        p.accent,
                    );
                    if animating(ui.ctx()) {
                        ui.ctx().request_repaint_after(Duration::from_millis(50));
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Waiting for your phone…")
                                .font(theme::strong(14.0))
                                .color(p.text),
                        );
                        widgets::muted(ui, "This moves on by itself as soon as the phone appears.");
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::secondary("I'll use Wi-Fi instead")
                            .icon(Icon::Wifi)
                            .show(ui)
                            .clicked()
                        {
                            self.add_tab = devices::AddTab::Pair;
                            self.show_add_device = true;
                        }
                    });
                });
                ui.add_space(6.0);
                self.help_links(ui, p);
            });
    }

    fn help_links(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal_wrapped(|ui| {
            widgets::caption(ui, "Nothing showing after a minute?");
            for (h, label) in [
                (Help::Cable, "Try another cable or USB port"),
                (Help::Unauthorized, "Phone says \"unauthorized\""),
            ] {
                if ui
                    .link(egui::RichText::new(label).size(12.0).color(p.accent))
                    .clicked()
                {
                    self.onboarding.help = if self.onboarding.help == Some(h) {
                        None
                    } else {
                        Some(h)
                    };
                }
            }
        });
        if let Some(h) = self.onboarding.help {
            ui.add_space(4.0);
            let text = match h {
                Help::Cable => "Many cables only charge. Try the cable that came with the phone, or another USB port (a port on the back of a desktop PC works best). On the phone, pull down the notifications and pick **File transfer** if USB is set to charge only.",
                Help::Unauthorized => "Unlock the phone and look for the **Allow USB debugging?** message. If it never shows: Developer options → **Revoke USB debugging authorizations**, unplug, plug back in and tap **Allow**.",
            };
            rich(ui, p, text);
        }
    }
}

fn title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(theme::strong(24.0))
            .color(p.text),
    );
    ui.add_space(6.0);
}

fn tool_row(ui: &mut egui::Ui, p: &Palette, name: &str, ok: bool) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
        if ok {
            ui.painter().circle_filled(r.center(), 9.0, p.accent);
            icons::paint(ui.painter(), r.shrink(4.0), Icon::Check, p.on_accent);
        } else {
            ui.painter()
                .circle_stroke(r.center(), 8.5, Stroke::new(1.5_f32, p.amber));
        }
        ui.label(
            egui::RichText::new(name)
                .font(theme::strong(13.0))
                .color(p.text),
        );
        widgets::caption(ui, if ok { "Found" } else { "Not installed yet" });
    });
}

/// One checklist row; returns true when clicked.
fn step_row(
    ui: &mut egui::Ui,
    p: &Palette,
    n: u8,
    t: &str,
    d: &str,
    done: bool,
    current: bool,
) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 58.0), Sense::click());
    let painter = ui.painter();
    if current {
        painter.rect_filled(rect, CornerRadius::same(theme::R_MD), p.accent_tint);
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(theme::R_MD), p.raised);
    }
    let c = egui::pos2(rect.left() + 22.0, rect.top() + 20.0);
    if done {
        painter.circle_filled(c, 11.0, p.accent);
        icons::paint(
            painter,
            Rect::from_center_size(c, Vec2::splat(14.0)),
            Icon::Check,
            p.on_accent,
        );
    } else {
        let col = if current { p.accent } else { p.faint };
        painter.circle_stroke(c, 10.5, Stroke::new(1.5_f32, col));
        painter.text(
            c,
            egui::Align2::CENTER_CENTER,
            n.to_string(),
            theme::strong(12.0),
            col,
        );
    }
    painter.text(
        egui::pos2(rect.left() + 44.0, rect.top() + 12.0),
        egui::Align2::LEFT_TOP,
        t,
        theme::strong(13.5),
        p.text,
    );
    painter.text(
        egui::pos2(rect.left() + 44.0, rect.top() + 32.0),
        egui::Align2::LEFT_TOP,
        d,
        theme::body(12.0),
        p.muted,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Wrapped paragraph where `**…**` runs are semibold.
fn rich(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    for (i, part) in text.split("**").enumerate() {
        let (font, color) = if i % 2 == 1 {
            (theme::strong(13.0), p.text)
        } else {
            (theme::body(13.0), p.muted)
        };
        job.append(
            part,
            0.0,
            egui::TextFormat {
                font_id: font,
                color,
                ..Default::default()
            },
        );
    }
    ui.add(egui::Label::new(job).wrap());
}

/// Simple phone drawings for the three how-to cards.
fn phone_illustration(painter: &egui::Painter, area: Rect, p: &Palette, which: usize) {
    painter.rect_filled(area, CornerRadius::same(theme::R_MD), p.sunken);
    let phone = Rect::from_center_size(area.center(), egui::vec2(44.0, 76.0));
    let line = if p.dark { p.text } else { theme::INK_900 };
    painter.rect_stroke(
        phone,
        CornerRadius::same(8),
        Stroke::new(2.5_f32, line),
        egui::StrokeKind::Inside,
    );
    let bar = |y: f32, w: f32| {
        Rect::from_min_size(
            egui::pos2(phone.left() + 8.0, phone.top() + y),
            egui::vec2(w, 5.0),
        )
    };
    match which {
        0 => {
            painter.rect_filled(bar(16.0, 28.0), CornerRadius::same(2), p.border);
            painter.rect_filled(bar(26.0, 28.0), CornerRadius::same(2), p.accent);
            painter.rect_filled(bar(36.0, 28.0), CornerRadius::same(2), p.border);
        }
        1 => {
            for y in [18.0, 32.0] {
                painter.rect_filled(bar(y, 15.0), CornerRadius::same(2), p.border);
                let knob = Rect::from_min_size(
                    egui::pos2(phone.right() - 19.0, phone.top() + y - 2.0),
                    egui::vec2(12.0, 9.0),
                );
                painter.rect_filled(knob, CornerRadius::same(5), p.accent);
                painter.circle_filled(
                    egui::pos2(knob.right() - 4.5, knob.center().y),
                    3.0,
                    Color32::WHITE,
                );
            }
        }
        _ => {
            let dlg = Rect::from_min_size(
                egui::pos2(phone.left() + 6.0, phone.center().y - 6.0),
                egui::vec2(phone.width() - 12.0, 20.0),
            );
            painter.rect_filled(dlg, CornerRadius::same(3), p.card);
            painter.rect_stroke(
                dlg,
                CornerRadius::same(3),
                Stroke::new(1.0_f32, p.border_strong),
                egui::StrokeKind::Inside,
            );
            let ok = Rect::from_min_size(
                egui::pos2(dlg.right() - 16.0, dlg.bottom() - 8.0),
                egui::vec2(11.0, 4.0),
            );
            painter.rect_filled(ok, CornerRadius::same(2), p.accent);
        }
    }
}

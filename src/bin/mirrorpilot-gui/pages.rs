//! Group Control and Settings screens.
//!
//! They carry every control the old Sync bar and Options drawer had, in plain wording.

use super::*;
use crate::devices::segmented;
use crate::icons::{self, Icon};
use crate::shell;
use crate::theme::{self, ThemeChoice};
use crate::widgets::{self, Btn, Kind, Tone};

impl MirrorApp {
    pub(super) fn group_page(&mut self, ui: &mut egui::Ui) {
        let p = theme::pal(ui.ctx());
        let sync_on = self.sync_ctrl.is_enabled();
        let included: Vec<String> = self.synced_online_serials();
        let mirrored_included = self
            .devices
            .iter()
            .filter(|d| d.online && d.mirroring && !self.sync_excluded.contains(&d.serial))
            .count();

        let mut toggle = false;
        shell::top_bar(ui, &p, "Group Control", |ui| {
            if sync_on {
                toggle = Btn::new(Kind::Danger, "Stop controlling together")
                    .icon(Icon::Stop)
                    .show(ui)
                    .clicked();
                widgets::pill(ui, Tone::Live, &format!("On · {mirrored_included} phones"));
            } else {
                toggle = Btn::primary("Start controlling together")
                    .icon(Icon::Group)
                    .enabled(!included.is_empty())
                    .show(ui)
                    .on_hover_text(
                        "What you do in one phone window happens on every included phone",
                    )
                    .clicked();
            }
        });
        if toggle {
            let next = !sync_on;
            self.push_sync_targets();
            self.sync_ctrl.set_enabled(next);
            if next {
                self.set_toast(true, format!("Controlling {mirrored_included} phones together — what you do on one happens on all."));
            } else {
                self.set_toast(true, "Stopped controlling together.");
            }
        }

        let mut cmds: Vec<WorkerCmd> = Vec::new();
        let mut membership_changed = false;
        shell::page_body(ui, &p, |ui| {
            // Phones included.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::heading(ui, "Phones in the group");
                widgets::muted(ui, "Only mirrored phones follow along. Taps, swipes, scrolling and typing in any of their windows are repeated on the others.");
                ui.add_space(6.0);
                if self.devices.iter().all(|d| !d.online) {
                    widgets::muted(ui, "No phone is connected yet.");
                }
                for d in self.devices.iter().filter(|d| d.online) {
                    ui.horizontal(|ui| {
                        let inc = !self.sync_excluded.contains(&d.serial);
                        if widgets::select_box(ui, inc, "Include in the group").clicked() {
                            if inc {
                                self.sync_excluded.insert(d.serial.clone());
                            } else {
                                self.sync_excluded.remove(&d.serial);
                            }
                            membership_changed = true;
                        }
                        ui.label(egui::RichText::new(d.display_name()).color(p.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if d.mirroring {
                                widgets::pill(ui, Tone::Live, "Mirroring");
                            } else if Btn::secondary("Mirror").icon(Icon::Play).small().enabled(self.scrcpy_ready).show(ui).clicked() {
                                cmds.push(WorkerCmd::Start {
                                    serial: d.serial.clone(),
                                    label: d.display_name(),
                                    opts: self.options.clone(),
                                });
                            }
                        });
                    });
                }
                if sync_on && mirrored_included < 2 {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Mirror at least two included phones to control them together.").size(12.0).color(p.amber));
                }
            });
            ui.add_space(12.0);

            // Quick keys.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::heading(ui, "Quick keys");
                widgets::muted(
                    ui,
                    &format!(
                        "Sent to all {} included phones, mirrored or not.",
                        included.len()
                    ),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let any = !included.is_empty();
                    if Btn::secondary("Unlock")
                        .icon(Icon::Lock)
                        .enabled(any)
                        .show(ui)
                        .on_hover_text("Wake, swipe up and enter each phone's saved PIN")
                        .clicked()
                    {
                        cmds.push(WorkerCmd::BroadcastUnlock(included.clone()));
                    }
                    for (label, key) in [
                        ("Wake", "KEYCODE_WAKEUP"),
                        ("Home", "KEYCODE_HOME"),
                        ("Back", "KEYCODE_BACK"),
                        ("Recent apps", "KEYCODE_APP_SWITCH"),
                    ] {
                        if Btn::secondary(label).enabled(any).show(ui).clicked() {
                            cmds.push(WorkerCmd::BroadcastKey {
                                serials: included.clone(),
                                keycode: key.to_string(),
                            });
                        }
                    }
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Tap a button by its text")
                        .font(theme::strong(13.0))
                        .color(p.text),
                );
                widgets::caption(
                    ui,
                    "Finds the label on each phone's screen and taps it, whatever the screen size.",
                );
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.tap_text_input)
                            .hint_text("e.g. Allow, Next, Settings")
                            .desired_width(260.0),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let ok = !included.is_empty() && !self.tap_text_input.trim().is_empty();
                    if (Btn::primary("Tap on all").enabled(ok).show(ui).clicked() || enter) && ok {
                        cmds.push(WorkerCmd::BroadcastClickText {
                            serials: included.clone(),
                            query: self.tap_text_input.trim().to_string(),
                        });
                    }
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Scroll and turn pages")
                        .font(theme::strong(13.0))
                        .color(p.text),
                );
                ui.horizontal_wrapped(|ui| {
                    for (label, dir) in [
                        ("Scroll up", "down"),
                        ("Scroll down", "up"),
                        ("Previous page", "right"),
                        ("Next page", "left"),
                    ] {
                        if Btn::secondary(label)
                            .small()
                            .enabled(!included.is_empty())
                            .show(ui)
                            .clicked()
                        {
                            cmds.push(WorkerCmd::BroadcastScroll {
                                serials: included.clone(),
                                direction: dir.to_string(),
                            });
                        }
                    }
                });
            });
            ui.add_space(12.0);
            self.game_keys_section(ui, &p);
            ui.add_space(12.0);

            // Window shortcuts.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::heading(ui, "In a mirror window");
                ui.add_space(4.0);
                egui::Grid::new("shortcuts")
                    .num_columns(2)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        for (k, v) in [
                            ("Right-click", "Back"),
                            ("Middle-click", "Home"),
                            ("Alt + S", "Recent apps"),
                            ("Alt + P", "Power button"),
                            (
                                "Alt + O",
                                "Turn the phone's screen off (mirror keeps working)",
                            ),
                            ("Alt + F", "Full screen"),
                            ("Ctrl + V", "Paste your PC clipboard on the phone"),
                            (
                                "Drag a file in",
                                ".apk installs, anything else goes to Downloads",
                            ),
                        ] {
                            ui.label(egui::RichText::new(k).monospace().color(p.text));
                            ui.label(egui::RichText::new(v).color(p.muted));
                            ui.end_row();
                        }
                    });
            });
        });
        if membership_changed {
            self.push_sync_targets();
        }
        for c in cmds {
            self.send(c);
        }
    }

    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let p = theme::pal(ui.ctx());
        shell::top_bar(ui, &p, "Settings", |_| {});
        let mut changed = false;
        let mut restart = false;
        let mut theme_changed = false;
        let mut install_tools = false;
        let mut open_shots = false;
        let mut show_guide = false;
        let mut open_data = false;
        let mirroring = self.devices.iter().any(|d| d.mirroring);
        shell::page_body(ui, &p, |ui| {
            // Appearance.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::heading(ui, "Appearance");
                ui.add_space(4.0);
                widgets::setting_row(
                    ui,
                    "Theme",
                    "Match Windows follows your Windows light or dark app setting.",
                    |ui| {
                        let items: Vec<(ThemeChoice, &str)> =
                            ThemeChoice::ALL.iter().map(|t| (*t, t.label())).collect();
                        theme_changed = segmented(ui, &p, &mut self.theme_choice, &items);
                        theme_changed
                    },
                );
                ui.add_space(2.0);
                if widgets::setting_row(
                    ui,
                    "Live previews on phone cards",
                    "A small picture of each phone's screen on the Devices page, refreshed about every 10 seconds while you're there. Uses a little Wi-Fi and phone battery.",
                    |ui| widgets::switch(ui, &mut self.options.card_previews).changed(),
                ) {
                    self.persist_options();
                }
                ui.add_space(2.0);
                if widgets::setting_row(
                    ui,
                    "All phones in one window",
                    "Show every mirrored phone together in one window instead of a window each. Click a phone to control it. Pop out a phone to give it its own window again.",
                    |ui| widgets::switch(ui, &mut self.options.one_window).changed(),
                ) {
                    self.persist_options();
                    let open = adb_mirror::gridview::is_open();
                    if self.options.one_window != open && (open || mirroring) {
                        self.toggle_one_window();
                    }
                }
            });
            ui.add_space(12.0);

            // Mirroring.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    widgets::heading(ui, "Mirroring");
                    if mirroring {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            restart = Btn::secondary("Apply to open windows")
                                .icon(Icon::Refresh)
                                .small()
                                .show(ui)
                                .on_hover_text("Reopen every mirror window with these settings")
                                .clicked();
                        });
                    }
                });
                widgets::caption(ui, "Applies to mirror windows you open from now on.");
                ui.add_space(6.0);
                let uhid_need = adb_mirror::SCRCPY_FOR_KEYBOARD_UHID;
                let keyboard_desc = if self.scrcpy_version.is_some_and(|v| v < uhid_need) {
                    format!(
                        "Acts as a real keyboard on the phone, even on the lock screen. Needs scrcpy {}.{} or newer.",
                        uhid_need.0, uhid_need.1
                    )
                } else {
                    "Acts as a real keyboard on the phone, even on the lock screen.".to_string()
                };
                let o = &mut self.options;
                let rows: [(&str, &str, &mut bool); 9] = [
                    (
                        "Keep the phone awake",
                        "Stops the phone from sleeping while it's mirrored.",
                        &mut o.stay_awake,
                    ),
                    (
                        "Turn the phone's screen off",
                        "Saves battery; you still see and control it on the PC.",
                        &mut o.turn_screen_off,
                    ),
                    (
                        "Mute phone sound on the PC",
                        "Don't forward audio to this computer.",
                        &mut o.no_audio,
                    ),
                    ("Keep mirror windows on top", "", &mut o.always_on_top),
                    ("Borderless windows", "", &mut o.borderless),
                    (
                        "Type with your PC keyboard",
                        &keyboard_desc,
                        &mut o.keyboard_uhid,
                    ),
                    (
                        "Smoother over Wi-Fi",
                        "Caps Wi-Fi mirrors at 1024 px and 4 Mbit/s, without sound, for low lag.",
                        &mut o.wifi_optimize,
                    ),
                    (
                        "Reconnect automatically",
                        "Reopens a mirror that dropped by accident. Windows you close stay closed.",
                        &mut o.auto_reconnect,
                    ),
                    (
                        "Mirror every phone when MirrorPilot starts",
                        "",
                        &mut o.auto_mirror_on_launch,
                    ),
                ];
                for (title, desc, val) in rows {
                    changed |= widgets::setting_row(ui, title, desc, |ui| {
                        widgets::switch(ui, val).changed()
                    });
                    ui.add_space(2.0);
                }
                widgets::hdivider(ui);
                changed |= self.optional_mirror_settings(ui);
                let o = &mut self.options;
                widgets::hdivider(ui);
                changed |= widgets::setting_row(
                    ui,
                    "Picture size",
                    "Smaller is faster over Wi-Fi.",
                    |ui| {
                        let mut c = false;
                        let label = match o.max_size {
                            None => "Full resolution",
                            Some(1280) => "1280 px",
                            Some(1024) => "1024 px",
                            Some(800) => "800 px",
                            Some(_) => "Custom",
                        };
                        egui::ComboBox::from_id_salt("max_size")
                            .selected_text(label)
                            .width(140.0)
                            .show_ui(ui, |ui| {
                                for (v, l) in [
                                    (None, "Full resolution"),
                                    (Some(1280), "1280 px"),
                                    (Some(1024), "1024 px"),
                                    (Some(800), "800 px"),
                                ] {
                                    c |= ui.selectable_value(&mut o.max_size, v, l).changed();
                                }
                            });
                        c
                    },
                );
                changed |= widgets::setting_row(ui, "Frame rate", "", |ui| {
                    let mut c = false;
                    let label = match o.max_fps {
                        None => "Phone default",
                        Some(60) => "60 fps",
                        Some(30) => "30 fps",
                        Some(_) => "Custom",
                    };
                    egui::ComboBox::from_id_salt("max_fps")
                        .selected_text(label)
                        .width(140.0)
                        .show_ui(ui, |ui| {
                            for (v, l) in [
                                (None, "Phone default"),
                                (Some(60), "60 fps"),
                                (Some(30), "30 fps"),
                            ] {
                                c |= ui.selectable_value(&mut o.max_fps, v, l).changed();
                            }
                        });
                    c
                });
            });
            ui.add_space(12.0);

            // Tools.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::heading(ui, "Phone tools");
                ui.add_space(4.0);
                // Versions come with the device refresh (asked once, then cached), not per frame.
                let recommended = adb_mirror::SCRCPY_RECOMMENDED;
                let scrcpy_old = self.scrcpy_version.is_some_and(|v| v < recommended);
                let scrcpy_desc = if scrcpy_old {
                    format!(
                        "Shows and controls the phone screen. Older than {}.{}: sound and some settings are left out. Update it with: winget upgrade Genymobile.scrcpy",
                        recommended.0, recommended.1
                    )
                } else {
                    "Shows and controls the phone screen.".to_string()
                };
                for (name, desc, ok, version, old) in [
                    (
                        "Android tools (adb)",
                        "Talks to your phones over USB and Wi-Fi.".to_string(),
                        self.adb_ready,
                        self.adb_version.clone(),
                        false,
                    ),
                    (
                        "Screen tool (scrcpy)",
                        scrcpy_desc,
                        self.scrcpy_ready,
                        self.scrcpy_version.map(|(a, b)| format!("{a}.{b}")),
                        scrcpy_old,
                    ),
                ] {
                    widgets::setting_row(ui, name, &desc, |ui| {
                        let tone = if old { Tone::Paused } else { Tone::Live };
                        match (ok, version) {
                            (true, Some(v)) => widgets::pill(ui, tone, &format!("Version {v}")),
                            (true, None) => widgets::pill(ui, tone, "Found"),
                            (false, _) => widgets::pill(ui, Tone::Paused, "Missing"),
                        };
                        false
                    });
                }
                if !(self.adb_ready && self.scrcpy_ready) {
                    ui.add_space(4.0);
                    install_tools = Btn::primary("Install it for me").show(ui).clicked();
                }
                widgets::hdivider(ui);
                let shots_desc = format!(
                    "Saved to Pictures\\{} (the folder keeps its name from before MirrorPilot).",
                    adb_mirror::brand::SCREENSHOTS_DIR_NAME
                );
                widgets::setting_row(ui, "Screenshots", &shots_desc, |ui| {
                    open_shots = Btn::secondary("Open folder")
                        .icon(Icon::Folder)
                        .small()
                        .show(ui)
                        .clicked();
                    false
                });
            });
            ui.add_space(12.0);

            self.backup_section(ui, &p);
            ui.add_space(12.0);
            // Updates and Diagnostics (diagnostics.rs).
            self.updates_section(ui, &p);
            ui.add_space(12.0);
            self.diagnostics_section(ui, &p);
            ui.add_space(12.0);

            // About.
            widgets::section(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::hover());
                    icons::paint_mark(ui.painter(), r);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(egui::RichText::new(format!("{} {}", brand::PRODUCT_NAME, env!("CARGO_PKG_VERSION"))).font(theme::strong(14.0)).color(p.text));
                        widgets::muted(ui, brand::TAGLINE);
                    });
                });
                ui.add_space(6.0);
                widgets::caption(ui, &format!("Formerly ADB Mirror — your settings, names, PINs and automations carry over unchanged. Data folder: {}", app_data_dir().display()));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if Btn::secondary("Show the setup guide").small().show(ui).clicked() {
                        show_guide = true;
                    }
                    if Btn::secondary("Open data folder").icon(Icon::Folder).small().show(ui).clicked() {
                        open_data = true;
                    }
                });
            });
        });
        if show_guide {
            self.onboarding = onboarding::Onboarding::new(true);
            self.page = Page::Devices;
        }
        if open_data {
            let _ = std::process::Command::new("explorer.exe")
                .arg(app_data_dir())
                .spawn();
        }
        if changed {
            self.persist_options();
        }
        if restart {
            let opts = self.options.clone();
            self.send(WorkerCmd::StartAll { opts, force: true });
        }
        if theme_changed {
            self.theme_choice.apply(ui.ctx());
        }
        if install_tools {
            match launch_winget_prereq_install() {
                Ok(()) => self.set_toast(
                    true,
                    "Installer opened. MirrorPilot picks the tools up as soon as it finishes.",
                ),
                Err(e) => self.set_toast(false, e),
            }
        }
        if open_shots {
            match open_screenshots_folder() {
                Ok(p) => self.set_toast(true, format!("Opened {}", p.display())),
                Err(e) => self.set_toast(false, e),
            }
        }
    }
}

impl MirrorApp {
    /// What to show (screen / second screen and its size / camera and which one), H.265 and
    /// lock-on-close. Each says
    /// when the installed scrcpy is too old for it; those are then left out of new mirrors.
    fn optional_mirror_settings(&mut self, ui: &mut egui::Ui) -> bool {
        use adb_mirror::{
            CameraFacing, DisplaySize, VideoSource, SCRCPY_FOR_CAMERA, SCRCPY_FOR_CAMERA_FACING,
            SCRCPY_FOR_H265, SCRCPY_FOR_LOCK_ON_CLOSE, SCRCPY_FOR_NEW_DISPLAY,
        };
        let version = self.scrcpy_version;
        let too_old = |need: (u32, u32)| version.is_some_and(|v| v < need);
        let needs = |need: (u32, u32)| format!("Needs scrcpy {}.{} or newer.", need.0, need.1);
        let o = &mut self.options;
        let mut changed = false;

        let (source_desc, source_need) = match o.video_source {
            VideoSource::Screen => ("The phone's own screen.", None),
            VideoSource::NewDisplay => (
                "A second, empty phone screen just for the PC: open apps there while you keep using the phone.",
                Some(SCRCPY_FOR_NEW_DISPLAY),
            ),
            VideoSource::Camera => (
                "The phone's camera (Android 12 or newer). You can't tap or type in this view.",
                Some(SCRCPY_FOR_CAMERA),
            ),
        };
        let source_desc = match source_need {
            Some(n) if too_old(n) => format!("{source_desc} {}", needs(n)),
            _ => source_desc.to_string(),
        };
        changed |= widgets::setting_row(ui, "Show", &source_desc, |ui| {
            let mut c = false;
            let label = |v: VideoSource| match v {
                VideoSource::Screen => "Phone screen",
                VideoSource::NewDisplay => "Second screen",
                VideoSource::Camera => "Camera",
            };
            egui::ComboBox::from_id_salt("video_source")
                .selected_text(label(o.video_source))
                .width(140.0)
                .show_ui(ui, |ui| {
                    for v in [VideoSource::Screen, VideoSource::NewDisplay, VideoSource::Camera] {
                        c |= ui.selectable_value(&mut o.video_source, v, label(v)).changed();
                    }
                });
            c
        });
        ui.add_space(2.0);
        if o.video_source == VideoSource::Camera {
            let mut desc = "Front or back camera. \"Phone's pick\" uses the first one the phone lists.".to_string();
            if too_old(SCRCPY_FOR_CAMERA_FACING) {
                desc = format!("{desc} {}", needs(SCRCPY_FOR_CAMERA_FACING));
            }
            changed |= widgets::setting_row(ui, "Camera", &desc, |ui| {
                let mut c = false;
                let label = |f: Option<CameraFacing>| match f {
                    None => "Phone's pick",
                    Some(CameraFacing::Front) => "Front",
                    Some(CameraFacing::Back) => "Back",
                };
                egui::ComboBox::from_id_salt("camera_facing")
                    .selected_text(label(o.camera_facing))
                    .width(140.0)
                    .show_ui(ui, |ui| {
                        for f in [None, Some(CameraFacing::Front), Some(CameraFacing::Back)] {
                            c |= ui.selectable_value(&mut o.camera_facing, f, label(f)).changed();
                        }
                    });
                c
            });
            ui.add_space(2.0);
        }
        if o.video_source == VideoSource::NewDisplay {
            let label = |s: Option<DisplaySize>| match s {
                None => "Same as the phone".to_string(),
                Some(s) => format!("{} x {}", s.width, s.height),
            };
            let mut sizes: Vec<Option<DisplaySize>> = [None, Some((1280, 720)), Some((1920, 1080)), Some((2560, 1440))]
                .into_iter()
                .map(|s| s.map(|(width, height)| DisplaySize { width, height }))
                .collect();
            // A size set by hand in config.json stays choosable.
            if !sizes.contains(&o.display_size) {
                sizes.push(o.display_size);
            }
            changed |= widgets::setting_row(
                ui,
                "Second screen size",
                "Pixels of the second screen. Bigger sizes give apps more room, like a tablet.",
                |ui| {
                    let mut c = false;
                    egui::ComboBox::from_id_salt("display_size")
                        .selected_text(label(o.display_size))
                        .width(140.0)
                        .show_ui(ui, |ui| {
                            for s in sizes {
                                c |= ui.selectable_value(&mut o.display_size, s, label(s)).changed();
                            }
                        });
                    c
                },
            );
            ui.add_space(2.0);
        }
        let rows: [(&str, &str, (u32, u32), &mut bool); 2] = [
            (
                "Sharper video (H.265)",
                "Better picture at the same Wi-Fi speed. Turn off if a phone shows a black window.",
                SCRCPY_FOR_H265,
                &mut o.h265,
            ),
            (
                "Lock the phone when its window closes",
                "Turns the phone screen off as you close the mirror.",
                SCRCPY_FOR_LOCK_ON_CLOSE,
                &mut o.lock_on_close,
            ),
        ];
        for (title, desc, need, val) in rows {
            let desc = if too_old(need) {
                format!("{desc} {}", needs(need))
            } else {
                desc.to_string()
            };
            changed |= widgets::setting_row(ui, title, &desc, |ui| widgets::switch(ui, val).changed());
            ui.add_space(2.0);
        }
        changed |= widgets::setting_row(
            ui,
            "If a phone can't do H.265, use H.264",
            "Switches just that phone to H.264 and starts it again, instead of only offering to.",
            |ui| widgets::switch(ui, &mut o.h265_fallback).changed(),
        );
        ui.add_space(2.0);
        if !o.h264_phones.is_empty() {
            let n = o.h264_phones.len();
            let desc = format!(
                "{n} phone{} couldn't do H.265, so {} H.264. Try H.265 on {} again after a phone or scrcpy update.",
                if n == 1 { "" } else { "s" },
                if n == 1 { "it uses" } else { "they use" },
                if n == 1 { "it" } else { "them" },
            );
            changed |= widgets::setting_row(ui, "Phones using H.264", &desc, |ui| {
                let reset = Btn::secondary("Use H.265 again").small().show(ui).clicked();
                if reset {
                    o.h264_phones.clear();
                }
                reset
            });
            ui.add_space(2.0);
        }
        if !o.plain_keyboard_phones.is_empty() {
            let n = o.plain_keyboard_phones.len();
            let desc = format!(
                "{n} device{} couldn't make the virtual keyboard for Type with your PC keyboard, so {} the normal way. Try again after an update.",
                if n == 1 { "" } else { "s" },
                if n == 1 { "it types" } else { "they type" },
            );
            changed |= widgets::setting_row(ui, "Devices typing the normal way", &desc, |ui| {
                let reset = Btn::secondary("Use the PC keyboard again")
                    .small()
                    .show(ui)
                    .clicked();
                if reset {
                    o.plain_keyboard_phones.clear();
                }
                reset
            });
            ui.add_space(2.0);
        }
        changed
    }
}

impl MirrorApp {
    /// Game keys: PC keys that tap a spot on the phone while its mirror window is in front.
    fn game_keys_section(&mut self, ui: &mut egui::Ui, p: &theme::Palette) {
        let mut changed = false;
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::heading(ui, "Game keys");
            widgets::muted(ui, "Press a PC key to tap, hold, swipe or keep tapping a spot on the phone, or steer with a WASD or arrow-key direction pad, while its mirror window is in front. Keys you haven't set keep working as usual; Ctrl and Alt shortcuts are left alone. With controlling together on, the whole group follows.");
            ui.add_space(8.0);

            let mut on = self.sync_ctrl.game_keys_on();
            if widgets::setting_row(ui, "Use game keys", "Starts off each time MirrorPilot opens, so typing is never taken over by surprise.", |ui| widgets::switch(ui, &mut on).changed()) {
                self.sync_ctrl.set_game_keys(on, &self.keymaps.active_profile());
            }
            widgets::hdivider(ui);

            // Key sets (one per game).
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Key set").color(p.muted));
                if let Some(name) = self.renaming_profile.as_mut() {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(160.0));
                    let done = r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if Btn::new(Kind::Secondary, "Done").small().show(ui).clicked() || done {
                        let name = name.trim().to_string();
                        if !name.is_empty() {
                            let i = self.keymaps.active;
                            self.keymaps.profiles[i].name = name;
                            changed = true;
                        }
                        self.renaming_profile = None;
                    }
                } else {
                    let names: Vec<String> = self.keymaps.profiles.iter().map(|k| k.name.clone()).collect();
                    let mut active = self.keymaps.active;
                    egui::ComboBox::from_id_salt("key_set")
                        .selected_text(names.get(active).cloned().unwrap_or_default())
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for (i, n) in names.iter().enumerate() {
                                ui.selectable_value(&mut active, i, n);
                            }
                        });
                    if active != self.keymaps.active {
                        self.keymaps.active = active;
                        changed = true;
                    }
                    if Btn::new(Kind::Ghost, "Rename").small().show(ui).clicked() {
                        self.renaming_profile = Some(names.get(active).cloned().unwrap_or_default());
                    }
                    if Btn::new(Kind::Ghost, "New set").small().icon(Icon::Plus).show(ui).clicked() {
                        let n = self.keymaps.profiles.len() + 1;
                        self.keymaps.profiles.push(adb_mirror::keymap::KeyProfile::new(format!("Game {n}")));
                        self.keymaps.active = self.keymaps.profiles.len() - 1;
                        changed = true;
                    }
                    if self.keymaps.profiles.len() > 1
                        && Btn::new(Kind::Ghost, "Delete set").small().show(ui).on_hover_text("Removes this key set and its keys").clicked()
                    {
                        self.keymaps.profiles.remove(self.keymaps.active);
                        self.keymaps.active = self.keymaps.active.saturating_sub(1);
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);

            // The keys as a list, and the editor (keys drawn on a screenshot) beside it, or
            // under it when the window is narrow.
            const EDITOR_W: f32 = 340.0;
            if ui.available_width() >= 300.0 + 24.0 + EDITOR_W {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - EDITOR_W - 24.0);
                        changed |= self.game_keys_list(ui, p);
                    });
                    ui.add_space(24.0);
                    ui.vertical(|ui| {
                        ui.set_width(EDITOR_W);
                        changed |= self.keys_editor(ui, p);
                    });
                });
            } else {
                changed |= self.game_keys_list(ui, p);
                ui.add_space(12.0);
                changed |= self.keys_editor(ui, p);
            }
        });
        if changed {
            self.keymaps_changed();
        }
    }

    /// The keys of the selected set, and adding a tap key by clicking in a mirror window.
    fn game_keys_list(&mut self, ui: &mut egui::Ui, p: &theme::Palette) -> bool {
        use crate::keys_editor;
        use adb_mirror::keymap::{GestureKind, KeyRef};
        let mut changed = false;
        let i = self.keymaps.active;
        let profile = &mut self.keymaps.profiles[i];
        let refs = profile.all_refs();
        if refs.is_empty() {
            widgets::muted(ui, "No keys yet. Add one here, then click a spot in a phone window and press the key to use. Or place keys on a screenshot with the buttons beside the picture.");
        }
        let selected = keys_editor::selected();
        let mut remove: Option<KeyRef> = None;
        egui::Grid::new("game_keys").num_columns(4).spacing([16.0, 6.0]).show(ui, |ui| {
            for r in refs {
                let name = match r {
                    KeyRef::Gesture(g) if matches!(profile.gestures[g].kind, GestureKind::Pad { .. }) => profile.gestures[g].key_name(),
                    KeyRef::Bind(b) if profile.binds[b].vk == 0 => "?".to_string(),
                    KeyRef::Gesture(g) if profile.gestures[g].vk == 0 => "?".to_string(),
                    KeyRef::Bind(b) => profile.binds[b].label.clone(),
                    KeyRef::Gesture(g) => profile.gestures[g].label.clone(),
                };
                let text = egui::RichText::new(name).monospace().strong().color(p.text);
                if ui.selectable_label(selected == Some(r), text).on_hover_text("Show it in the editor").clicked() {
                    keys_editor::select(r);
                }
                ui.label(egui::RichText::new(keys_editor::describe(profile, r)).color(p.muted));
                if let KeyRef::Bind(b) = r {
                    let bind = &mut profile.binds[b];
                    ui.horizontal(|ui| {
                        if widgets::select_box(ui, bind.hold, "Keep the finger down while the key is held (movement, charging)").clicked() {
                            bind.hold = !bind.hold;
                            changed = true;
                        }
                        ui.label(egui::RichText::new("Hold").color(p.muted));
                    });
                } else {
                    ui.label("");
                }
                if widgets::icon_button(ui, Icon::Close, "Remove this key").clicked() {
                    remove = Some(r);
                }
                ui.end_row();
            }
        });
        if let Some(r) = remove {
            profile.remove(r);
            keys_editor::forget_selection();
            changed = true;
        }
        ui.add_space(8.0);
        let any_window = self.devices.iter().any(|d| d.online && d.mirroring);
        if self.picking_key {
            ui.horizontal(|ui| {
                let msg = match self.sync_ctrl.key_pick_waiting_for_click() {
                    Some(false) => "Now press the key to use. Esc cancels.",
                    _ => "Click the spot in a phone window. Esc cancels.",
                };
                widgets::pill(ui, Tone::Live, msg);
                if Btn::new(Kind::Ghost, "Cancel").small().show(ui).clicked() {
                    self.picking_key = false;
                    self.sync_ctrl.cancel_key_pick();
                }
            });
        } else if Btn::new(Kind::Secondary, "Add key")
            .icon(Icon::Plus)
            .enabled(any_window && !keys_editor::capturing())
            .show(ui)
            .on_hover_text("A tap key: click a spot in a phone's mirror window, then press the key")
            .on_disabled_hover_text("Open a phone's mirror first")
            .clicked()
        {
            self.push_sync_targets();
            self.picking_key = true;
            self.sync_ctrl.start_key_pick();
        }
        ui.add_space(6.0);
        widgets::muted(ui, "One finger at a time: pressing another game key while a hold key or the direction pad is down lifts that finger (the pad comes back when you change direction).");
        changed
    }
}

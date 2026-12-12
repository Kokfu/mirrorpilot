//! Crash notice, Settings › Updates and Settings › Diagnostics, and the guard that ends an
//! automation run in the app when its thread panics.
//!
//! The state lives here (not in `MirrorApp`) so these features don't change how the app
//! is built: background threads write results into [`STATE`] and ask for a repaint, and
//! [`MirrorApp::diagnostics_frame`] picks them up on the UI thread.

use super::*;
use crate::icons::Icon;
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn};
use adb_mirror::applog;
use adb_mirror::updates::{self, UpdateReport, UpdateStatus};
use std::sync::{Mutex, MutexGuard};

struct CrashNotice {
    path: PathBuf,
    /// "2026-12-12 09:05:03 UTC", from the file name.
    when: String,
}

struct DiagState {
    crash_checked: bool,
    crash: Option<CrashNotice>,
    update_running: bool,
    /// The running check was started with "Check now" (always report the result).
    update_manual: bool,
    update_result: Option<UpdateReport>,
    /// A finished check not yet announced.
    update_done: bool,
    report_running: bool,
    /// A copied report (text, toast) not yet put on the clipboard.
    report_ready: Option<(String, &'static str)>,
}

static STATE: Mutex<DiagState> = Mutex::new(DiagState {
    crash_checked: false,
    crash: None,
    update_running: false,
    update_manual: false,
    update_result: None,
    update_done: false,
    report_running: false,
    report_ready: None,
});

fn state() -> MutexGuard<'static, DiagState> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Toast text for a panic the app recovered from.
pub(super) fn panic_toast(message: &str) -> String {
    format!(
        "Something went wrong: {}. A report was saved in the logs folder.",
        message.trim_end_matches('.')
    )
}

/// "crash-20261212-090503.txt" → "2026-12-12 09:05:03 UTC".
fn crash_time(name: &str) -> String {
    let s = name.trim_start_matches(applog::CRASH_PREFIX);
    match (
        s.get(0..4),
        s.get(4..6),
        s.get(6..8),
        s.get(9..11),
        s.get(11..13),
        s.get(13..15),
    ) {
        (Some(y), Some(m), Some(d), Some(h), Some(mi), Some(sec)) => {
            format!("{y}-{m}-{d} {h}:{mi}:{sec} UTC")
        }
        _ => name.to_string(),
    }
}

/// Ends an automation run in the app when its thread panics: the run stops showing as
/// running (the editor unlocks) and an error toast says what happened.
pub(super) struct RunPanicGuard {
    evt_tx: Sender<WorkerEvent>,
    ctx: egui::Context,
    name: String,
}

impl RunPanicGuard {
    pub(super) fn new(evt_tx: &Sender<WorkerEvent>, ctx: &egui::Context, name: &str) -> Self {
        Self {
            evt_tx: evt_tx.clone(),
            ctx: ctx.clone(),
            name: name.to_string(),
        }
    }
}

impl Drop for RunPanicGuard {
    fn drop(&mut self) {
        if !thread::panicking() {
            return;
        }
        let message = applog::recovered_panic(&format!("automation '{}'", self.name));
        let _ = self.evt_tx.send(WorkerEvent::AutomationFinished {
            name: self.name.clone(),
            cancelled: true,
            steps_executed: 0,
            failed_steps: 0,
        });
        let _ = self.evt_tx.send(WorkerEvent::Toast {
            ok: false,
            message: panic_toast(&message),
        });
        self.ctx.request_repaint();
    }
}

/// Runs the update check on a helper thread; the result lands in [`STATE`].
fn start_update_check(ctx: &egui::Context, manual: bool) {
    {
        let mut st = state();
        if st.update_running {
            return;
        }
        st.update_running = true;
        st.update_manual = manual;
    }
    let ctx = ctx.clone();
    thread::spawn(move || {
        let report = updates::check_for_updates();
        {
            let mut st = state();
            st.update_running = false;
            st.update_result = Some(report);
            st.update_done = true;
        }
        ctx.request_repaint();
    });
}

impl MirrorApp {
    /// Once per frame: the crash notice, finished background work, and the daily update
    /// check when it is switched on.
    pub(super) fn diagnostics_frame(&mut self, ctx: &egui::Context) {
        let (report_ready, update_done, manual) = {
            let mut st = state();
            if !st.crash_checked {
                st.crash_checked = true;
                if let Some(path) = applog::unacknowledged_crash() {
                    // Shown once: the next start doesn't bring it back.
                    let _ = applog::acknowledge_crash(&path.display().to_string());
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    st.crash = Some(CrashNotice {
                        when: crash_time(&name),
                        path,
                    });
                }
            }
            let done = std::mem::take(&mut st.update_done);
            let result = if done { st.update_result.clone() } else { None };
            (st.report_ready.take(), result, st.update_manual)
        };

        if let Some((text, toast)) = report_ready {
            ctx.copy_text(text);
            self.set_toast(true, toast);
        }
        if let Some(r) = update_done {
            self.announce_update(&r, manual);
        }

        let now = now_unix();
        if updates::daily_check_due(
            self.options.check_updates,
            self.options.last_update_check,
            now,
        ) && !state().update_running
        {
            self.options.last_update_check = now;
            self.persist_options();
            start_update_check(ctx, false);
        }

        self.crash_notice(ctx);
    }

    fn announce_update(&mut self, r: &UpdateReport, manual: bool) {
        match &r.mirrorpilot {
            UpdateStatus::Available { latest, .. } => self.set_toast(
                true,
                format!(
                    "{} {latest} is available. Settings › Updates has the download page.",
                    brand::PRODUCT_NAME
                ),
            ),
            _ if !manual => {}
            UpdateStatus::Failed { reason } => {
                self.set_toast(false, format!("Couldn't check for updates ({reason})."))
            }
            _ => {
                let scrcpy = match &r.scrcpy {
                    UpdateStatus::Available { latest, .. } => {
                        format!(" scrcpy {latest} is available.")
                    }
                    _ => String::new(),
                };
                self.set_toast(true, format!("You're up to date.{scrcpy}"));
            }
        }
    }

    fn crash_notice(&mut self, ctx: &egui::Context) {
        let Some((path, when)) = state()
            .crash
            .as_ref()
            .map(|c| (c.path.clone(), c.when.clone()))
        else {
            return;
        };
        let p = theme::pal(ctx);
        let (mut open, mut copy, mut dismiss) = (false, false, false);
        egui::Modal::new(egui::Id::new("crash_notice"))
            .frame(
                egui::Frame::NONE
                    .fill(p.card)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .corner_radius(egui::CornerRadius::same(theme::R_LG))
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{} closed unexpectedly last time",
                        brand::PRODUCT_NAME
                    ))
                    .font(theme::strong(17.0))
                    .color(p.text),
                );
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!(
                            "A crash report was saved ({when}). It says where in {} the problem \
                             happened, and nothing about your phones, notes or PINs. Attaching it \
                             to a bug report helps get it fixed.",
                            brand::PRODUCT_NAME
                        ))
                        .color(p.text),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                widgets::caption(ui, &format!("Bug reports: {}/issues", brand::REPO_URL));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    open = Btn::secondary("Open report").show(ui).clicked();
                    copy = Btn::secondary("Copy report").show(ui).clicked();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        dismiss = Btn::primary("Dismiss").show(ui).clicked();
                    });
                });
            });
        if open {
            if let Err(e) = std::process::Command::new("notepad.exe").arg(&path).spawn() {
                self.set_toast(false, format!("Couldn't open the report: {e}"));
            }
        }
        if copy {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    // Phone serials and names come out too, as in the diagnostics report.
                    // That asks adb for the phone list, so not on the UI thread.
                    let ctx = ctx.clone();
                    thread::spawn(move || {
                        let text = adb_mirror::diagnostics::scrub_private(&text);
                        state().report_ready = Some((text, "Crash report copied."));
                        ctx.request_repaint();
                    });
                }
                Err(e) => self.set_toast(false, format!("Couldn't read the report: {e}")),
            }
        }
        if dismiss {
            state().crash = None;
        }
    }

    /// Settings › Updates: the daily check switch, Check now and the last result.
    pub(super) fn updates_section(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (running, result) = {
            let st = state();
            (st.update_running, st.update_result.clone())
        };
        let mut check_now = false;
        let mut open_url: Option<String> = None;
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::heading(ui, "Updates");
            ui.add_space(4.0);
            if widgets::setting_row(
                ui,
                "Check for updates once a day",
                "Asks GitHub for the latest MirrorPilot and scrcpy version numbers while the app is open. Sends nothing about you or your phones, and never downloads or installs anything.",
                |ui| widgets::switch(ui, &mut self.options.check_updates).changed(),
            ) {
                self.persist_options();
            }
            ui.add_space(2.0);
            let last = if self.options.last_update_check > 0 {
                format!(
                    "Last checked {}.",
                    applog::utc_timestamp(self.options.last_update_check)
                        .replace('T', " ")
                        .replace('Z', " UTC")
                )
            } else {
                "Not checked yet.".to_string()
            };
            widgets::setting_row(ui, "Check now", &last, |ui| {
                let label = if running { "Checking…" } else { "Check now" };
                check_now = Btn::secondary(label)
                    .icon(Icon::Refresh)
                    .small()
                    .enabled(!running)
                    .show(ui)
                    .clicked();
                false
            });
            if let Some(r) = &result {
                ui.add_space(4.0);
                for (name, status) in [(brand::PRODUCT_NAME, &r.mirrorpilot), ("scrcpy", &r.scrcpy)] {
                    let line = status.describe(name);
                    widgets::setting_row(ui, name, &line, |ui| {
                        if let Some(url) = status.download_url() {
                            if Btn::secondary("Open download page").small().show(ui).clicked() {
                                open_url = Some(url.to_string());
                            }
                        }
                        false
                    });
                }
            }
        });
        if check_now {
            self.options.last_update_check = now_unix();
            self.persist_options();
            start_update_check(ui.ctx(), true);
        }
        if let Some(url) = open_url {
            if let Err(e) = updates::open_download_page(&url) {
                self.set_toast(false, e);
            }
        }
    }

    /// Settings › Diagnostics: Copy report and Open logs folder.
    pub(super) fn diagnostics_section(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let running = state().report_running;
        let (mut copy, mut open_logs) = (false, false);
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::heading(ui, "Diagnostics");
            ui.add_space(4.0);
            widgets::setting_row(
                ui,
                "Report for a bug report",
                "Versions, Windows version, how many phones, and the last 50 log lines. Phone serials, names and Wi-Fi addresses are replaced; notes, PINs and settings are left out.",
                |ui| {
                    let label = if running { "Preparing…" } else { "Copy report" };
                    copy = Btn::secondary(label).small().enabled(!running).show(ui).clicked();
                    false
                },
            );
            ui.add_space(2.0);
            let logs_desc = format!(
                "The app log (app.log), crash reports and each phone's mirror log, in {}.",
                adb_mirror::logs_dir().display()
            );
            widgets::setting_row(ui, "Logs", &logs_desc, |ui| {
                open_logs = Btn::secondary("Open logs folder")
                    .icon(Icon::Folder)
                    .small()
                    .show(ui)
                    .clicked();
                false
            });
            ui.add_space(2.0);
            self.mirror_logs_rows(ui, p);
        });
        if copy {
            state().report_running = true;
            let ctx = ui.ctx().clone();
            thread::spawn(move || {
                let text = adb_mirror::diagnostics::build_report();
                {
                    let mut st = state();
                    st.report_running = false;
                    st.report_ready = Some((text, "Report copied. Paste it into your bug report."));
                }
                ctx.request_repaint();
            });
        }
        if open_logs {
            if let Err(e) = applog::open_logs_folder() {
                self.set_toast(false, e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_time_reads_the_file_name() {
        assert_eq!(
            crash_time("crash-20261212-090503.txt"),
            "2026-12-12 09:05:03 UTC"
        );
        assert_eq!(
            crash_time("crash-20261212-090503-2.txt"),
            "2026-12-12 09:05:03 UTC"
        );
        assert_eq!(crash_time("odd"), "odd");
    }

    #[test]
    fn panic_toast_reads_well() {
        assert_eq!(
            panic_toast("index out of bounds."),
            "Something went wrong: index out of bounds. A report was saved in the logs folder."
        );
    }
}

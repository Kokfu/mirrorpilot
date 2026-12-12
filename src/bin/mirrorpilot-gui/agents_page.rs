//! AI Agents screen: is an AI app connected, what may it do, how do I stop it.
//!
//! Copy-ready settings per AI app (with the absolute path of the installed CLI, so they
//! work even when PATH isn't refreshed), a connection test, permission switches that the
//! MCP server enforces, and the recent activity it records.

use super::*;
use crate::icons::{self, Icon};
use crate::shell;
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn, Kind, Tone};
use adb_mirror::agents::{self, ActivityEntry, AgentPermissions, ClientSession};
use eframe::egui::{CornerRadius, Margin, Rect, Sense, Stroke, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClientTab {
    ClaudeDesktop,
    ClaudeCode,
    Cursor,
    Codex,
    Antigravity,
    Other,
}

const CLIENT_TABS: [(ClientTab, &str); 6] = [
    (ClientTab::ClaudeDesktop, "Claude Desktop"),
    (ClientTab::ClaudeCode, "Claude Code"),
    (ClientTab::Cursor, "Cursor"),
    (ClientTab::Codex, "Codex"),
    (ClientTab::Antigravity, "Antigravity"),
    (ClientTab::Other, "Other"),
];

pub(super) enum TestState {
    Idle,
    Running,
    Done(Result<(usize, u64), String>),
}

pub(super) struct AgentsUi {
    pub tab: ClientTab,
    pub perms: AgentPermissions,
    pub perms_unreadable: bool,
    pub activity: Vec<ActivityEntry>,
    pub clients: Vec<ClientSession>,
    pub test: TestState,
    pub choosing_phones: bool,
    /// The CLI that serves MCP and whether it exists, worked out on refresh.
    pub cli: PathBuf,
    pub cli_exists: bool,
    /// Size and modified time of the activity file when it was last read.
    activity_stamp: Option<(u64, SystemTime)>,
}

/// Size and modified time of a file; `None` when it is missing or can't be inspected.
fn file_stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

impl AgentsUi {
    pub fn new() -> Self {
        let mut s = Self {
            tab: ClientTab::ClaudeDesktop,
            perms: AgentPermissions::default(),
            perms_unreadable: false,
            activity: Vec::new(),
            clients: Vec::new(),
            test: TestState::Idle,
            choosing_phones: false,
            cli: PathBuf::new(),
            cli_exists: false,
            activity_stamp: None,
        };
        s.refresh();
        s
    }

    /// Re-read permissions, connected apps and activity (small files; every 2 s).
    pub fn refresh(&mut self) {
        let (perms, bad) = agents::load_permissions();
        self.perms = perms;
        self.perms_unreadable = bad;
        self.clients = agents::connected_clients();
        // The activity log (up to 64 KB) is read again only when its size or time
        // changed. A read that found nothing (missing file, failed read) is always
        // repeated.
        let stamp = file_stamp(&agents::activity_file());
        if stamp.is_none() || stamp != self.activity_stamp {
            self.activity = agents::recent_activity(40);
            self.activity_stamp = if self.activity.is_empty() { None } else { stamp };
        }
        self.cli = cli_path();
        self.cli_exists = self.cli.exists();
    }

    /// "Claude Desktop · last action 12 s ago" for the rail card, if any app is connected.
    pub fn status_line(&self) -> Option<String> {
        let c = self.clients.last()?;
        let name = agents::client_display_name(&c.client);
        Some(match self.activity.first() {
            Some(a) => format!("{name} · last action {}", ago(a.t_ms)),
            None => format!("{name} is connected"),
        })
    }
}

/// Path of the CLI that serves MCP: the new name when installed, else the old one.
pub(super) fn cli_path() -> PathBuf {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let new = dir.join(format!("{}.exe", brand::CLI_NAME));
    if new.exists() {
        new
    } else {
        dir.join(format!("{}.exe", brand::legacy::CLI_NAME))
    }
}

fn config_for(tab: ClientTab, exe: &Path) -> (String, String) {
    let exe_s = exe.display().to_string();
    let json_path = serde_json::to_string(&exe_s).unwrap_or_default();
    let json = format!(
        "{{\n  \"mcpServers\": {{\n    \"{}\": {{\n      \"command\": {json_path},\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}",
        brand::MCP_SERVER_NAME
    );
    match tab {
        ClientTab::ClaudeDesktop => (
            "In Claude Desktop: Settings → Developer → Edit Config. This opens %APPDATA%\\Claude\\claude_desktop_config.json. Paste this in (if \"mcpServers\" is already there, add just the inner entry), save, then quit and reopen Claude.".into(),
            json,
        ),
        ClientTab::ClaudeCode => (
            "Run this once in a terminal. It adds MirrorPilot for every project; drop \"--scope user\" to add it to the current project only.".into(),
            format!("claude mcp add --scope user {} -- \"{exe_s}\" mcp", brand::MCP_SERVER_NAME),
        ),
        ClientTab::Cursor => (
            "In Cursor: Settings → MCP → Add new global MCP server. This opens %USERPROFILE%\\.cursor\\mcp.json. Paste this in (or add just the inner entry) and save.".into(),
            json,
        ),
        ClientTab::Codex => (
            "Codex (the app, CLI and editor extension) reads %USERPROFILE%\\.codex\\config.toml. Add these lines and restart Codex. ChatGPT itself can't start tools on your PC; use Codex.".into(),
            format!(
                "[mcp_servers.{}]\ncommand = '{exe_s}'\nargs = [\"mcp\"]",
                brand::MCP_SERVER_NAME
            ),
        ),
        ClientTab::Antigravity => (
            "In Antigravity: open the agent panel's … menu → MCP Servers → Manage MCP Servers → View raw config. Paste this in (or add just the inner entry) and save.".into(),
            json,
        ),
        ClientTab::Other => (
            "Any AI app that can start a local tool server (MCP over stdio) can use MirrorPilot. Give it this command and the single argument mcp:".into(),
            format!("\"{exe_s}\" mcp"),
        ),
    }
}

/// Starts the CLI's MCP server, does the handshake and lists tools.
pub(super) fn run_connection_test(exe: PathBuf) -> Result<(usize, u64), String> {
    use std::io::{BufRead, BufReader, Write};
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let start = Instant::now();
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Couldn't start {}: {e}", exe.display()))?;
    {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let init = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2024-11-05", "capabilities": {},
                        "clientInfo": { "name": agents::TEST_CLIENT_NAME, "version": env!("CARGO_PKG_VERSION") } }
        });
        let list = serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        writeln!(stdin, "{init}\n{list}").map_err(|e| e.to_string())?;
        // Dropping stdin ends the session after both replies.
    }
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut lines = BufReader::new(stdout).lines();
    let first: serde_json::Value = lines
        .next()
        .and_then(|l| l.ok())
        .and_then(|l| serde_json::from_str(&l).ok())
        .ok_or("No answer to the handshake")?;
    if first.pointer("/result/serverInfo").is_none() {
        let _ = child.kill();
        return Err("Unexpected answer to the handshake".into());
    }
    let second: serde_json::Value = lines
        .next()
        .and_then(|l| l.ok())
        .and_then(|l| serde_json::from_str(&l).ok())
        .ok_or("No tool list")?;
    let tools = second
        .pointer("/result/tools")
        .and_then(|t| t.as_array())
        .map(|a| a.len())
        .ok_or("No tool list")?;
    let _ = child.wait();
    Ok((tools, start.elapsed().as_millis() as u64))
}

fn ago(t_ms: u64) -> String {
    let secs = agents::now_ms().saturating_sub(t_ms) / 1000;
    match secs {
        0..=4 => "just now".into(),
        5..=59 => format!("{secs} s ago"),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86_400),
    }
}

impl MirrorApp {
    fn phone_name(&self, serial: &str) -> String {
        self.devices
            .iter()
            .find(|d| d.serial == serial)
            .map(|d| d.display_name())
            .unwrap_or_else(|| serial.to_string())
    }

    fn save_agent_perms(&mut self, perms: AgentPermissions) {
        match agents::save_permissions(&perms) {
            Ok(()) => {
                self.agents_ui.perms = perms;
                self.agents_ui.perms_unreadable = false;
            }
            Err(e) => self.set_toast(false, format!("Couldn't save agent permissions: {e}")),
        }
    }

    pub(super) fn agents_page(&mut self, ui: &mut egui::Ui) {
        let p = theme::pal(ui.ctx());
        let n = self.agents_ui.clients.len();
        shell::top_bar(ui, &p, "AI Agents", |ui| match n {
            0 => {
                widgets::pill(ui, Tone::Idle, "No AI app connected");
            }
            1 => {
                widgets::pill(ui, Tone::Agent, "1 AI app connected");
            }
            _ => {
                widgets::pill(ui, Tone::Agent, &format!("{n} AI apps connected"));
            }
        });
        shell::page_body(ui, &p, |ui| {
            self.agents_banner(ui, &p);
            ui.add_space(12.0);
            let wide = ui.available_width() >= 900.0;
            if wide {
                let gap = 12.0;
                let right_w = (ui.available_width() * 0.38).clamp(300.0, 350.0);
                let left_w = ui.available_width() - right_w - gap;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| self.connect_panel(ui, &p),
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| self.permissions_panel(ui, &p),
                    );
                });
            } else {
                self.connect_panel(ui, &p);
                ui.add_space(12.0);
                self.permissions_panel(ui, &p);
            }
        });
    }

    fn agents_banner(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let paused = self.agent_paused;
        let clients = self.agents_ui.clients.clone();
        let (tint, edge, title, body) = if paused {
            let body = if self.agent_pause_unreadable {
                "The pause setting couldn't be read, so agents are held paused to be safe. AI apps can still look at your phones but every tap, key, install or automation is refused.".to_string()
            } else {
                "You're in control. AI apps can still look at your phones and read their status, but every tap, key, install or automation is refused until you let them continue.".to_string()
            };
            (p.amber_tint, p.amber, "Agents are paused".to_string(), body)
        } else if let Some(c) = clients.last() {
            let name = agents::client_display_name(&c.client);
            let title = if clients.len() > 1 {
                format!("{name} and {} more can use your phones", clients.len() - 1)
            } else {
                format!("{name} can use your phones")
            };
            let body = match self.agents_ui.activity.first() {
                Some(a) => format!(
                    "Last: {} {} · {}. You can take over at any time; the agent is told it was paused.",
                    a.tool,
                    self.pretty_target(&a.target),
                    ago(a.t_ms)
                ),
                None => "Nothing done yet. You can take over at any time; the agent is told it was paused.".into(),
            };
            (p.sky_tint, p.sky, title, body)
        } else {
            (
                p.sky_tint,
                p.sky,
                "Agents may control your phones".to_string(),
                "When an AI app connects it can tap, type and open apps within the limits on the right. Take over pauses it at once.".to_string(),
            )
        };
        let mut toggle = false;
        egui::Frame::NONE
            .fill(tint)
            .stroke(Stroke::new(1.0_f32, edge.gamma_multiply(0.6)))
            .corner_radius(CornerRadius::same(theme::R_LG))
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icons::show(
                        ui,
                        if paused { Icon::Hand } else { Icon::Agent },
                        22.0,
                        edge,
                    );
                    ui.add_space(4.0);
                    let text_w = (ui.available_width() - 200.0).max(160.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(text_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(
                                egui::RichText::new(title)
                                    .font(theme::strong(14.5))
                                    .color(p.text),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(body).size(12.5).color(p.muted),
                                )
                                .wrap(),
                            );
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        toggle = if paused {
                            Btn::primary("Let agents continue")
                                .icon(Icon::Play)
                                .show(ui)
                                .clicked()
                        } else {
                            Btn::new(Kind::Caution, "Take over now")
                                .icon(Icon::Hand)
                                .show(ui)
                                .clicked()
                        };
                    });
                });
            });
        if toggle {
            self.set_agents_paused(!paused);
        }
    }

    /// Replace serials in an activity target with phone names.
    fn pretty_target(&self, target: &str) -> String {
        let mut out = target.to_string();
        for d in &self.devices {
            if out.contains(&d.serial) {
                out = out.replace(&d.serial, &d.display_name());
            }
        }
        out
    }

    fn connect_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let exe = self.agents_ui.cli.clone();
        let mut copy: Option<String> = None;
        let mut test = false;
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::heading(ui, "Connect an AI app");
            ui.add_space(6.0);
            let mut tab = self.agents_ui.tab;
            ui.horizontal_wrapped(|ui| devices::segmented(ui, p, &mut tab, &CLIENT_TABS));
            self.agents_ui.tab = tab;
            ui.add_space(8.0);
            let (hint, snippet) = config_for(tab, &exe);
            ui.add(egui::Label::new(egui::RichText::new(hint).size(12.5).color(p.muted)).wrap());
            ui.add_space(8.0);
            egui::Frame::NONE
                .fill(p.sunken)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(CornerRadius::same(theme::R_MD))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let w = ui.available_width() - 70.0;
                        ui.allocate_ui_with_layout(
                            egui::vec2(w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&snippet)
                                            .font(egui::FontId::monospace(12.0))
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if Btn::secondary("Copy").small().show(ui).clicked() {
                                copy = Some(snippet.clone());
                            }
                        });
                    });
                });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let running = matches!(self.agents_ui.test, TestState::Running);
                test = Btn::secondary(if running { "Testing…" } else { "Test connection" })
                    .icon(Icon::Bolt)
                    .small()
                    .enabled(!running)
                    .show(ui)
                    .on_hover_text("Starts MirrorPilot's tool server the way an AI app would and checks it answers")
                    .clicked();
                match &self.agents_ui.test {
                    TestState::Done(Ok((tools, ms))) => {
                        widgets::pill(ui, Tone::Live, &format!("Works · {tools} tools · {ms} ms"));
                    }
                    TestState::Done(Err(e)) => {
                        widgets::pill(ui, Tone::Error, "Didn't answer").on_hover_text(e);
                    }
                    _ => {}
                }
            });
            if !self.agents_ui.cli_exists {
                ui.add_space(6.0);
                widgets::caption(ui, &format!("Not found: {}. Reinstall MirrorPilot to fix this.", exe.display()));
            }
        });
        if let Some(c) = copy {
            ui.ctx().copy_text(c);
            self.set_toast(true, "Copied. Paste it where the note above says.");
        }
        if test {
            self.agents_ui.test = TestState::Running;
            let tx = self.evt_tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(WorkerEvent::McpTest(run_connection_test(exe)));
            });
        }
    }

    fn permissions_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mut perms = self.agents_ui.perms.clone();
        let mut changed = false;
        widgets::section(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::heading(ui, "What agents may do");
            if self.agents_ui.perms_unreadable {
                ui.add_space(4.0);
                widgets::pill(
                    ui,
                    Tone::Paused,
                    "Settings unreadable: agents can only look",
                );
            }
            ui.add_space(8.0);
            perm_row(
                ui,
                p,
                "See phones & screens",
                "List, status, screenshots, screen contents, logs",
                None,
            );
            widgets::hdivider(ui);
            changed |= perm_row(
                ui,
                p,
                "Control phones",
                "Tap, type, swipe, keys, open apps & links, unlock, mirror",
                Some(&mut perms.control),
            );
            widgets::hdivider(ui);
            changed |= perm_row(
                ui,
                p,
                "Install apps & run automations",
                "Install APK files, run your saved automations (running them also needs Control phones)",
                Some(&mut perms.install_and_automations),
            );
            widgets::hdivider(ui);
            let summary = if perms.only_serials.is_empty() {
                "All phones".to_string()
            } else {
                perms
                    .only_serials
                    .iter()
                    .map(|s| self.phone_name(s))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut choose = false;
            widgets::setting_row(ui, "Which phones", &summary, |ui| {
                choose = Btn::secondary(if self.agents_ui.choosing_phones {
                    "Done"
                } else {
                    "Choose…"
                })
                .small()
                .show(ui)
                .clicked();
                false
            });
            if choose {
                self.agents_ui.choosing_phones = !self.agents_ui.choosing_phones;
            }
            if self.agents_ui.choosing_phones {
                ui.add_space(4.0);
                let mut all = perms.only_serials.is_empty();
                if ui
                    .checkbox(&mut all, "All phones, including new ones")
                    .changed()
                    && all
                {
                    perms.only_serials.clear();
                    changed = true;
                }
                let mut serials: Vec<(String, String)> = self
                    .devices
                    .iter()
                    .map(|d| (d.serial.clone(), d.display_name()))
                    .collect();
                for s in &perms.only_serials {
                    if !serials.iter().any(|(x, _)| x == s) {
                        serials.push((s.clone(), format!("{s} (not connected)")));
                    }
                }
                // An empty list means "all phones", so the last phone can't be unticked.
                const LAST_PHONE_HINT: &str = "To block every phone, use Pause or turn off Control phones. To allow every phone, tick All phones.";
                for (serial, name) in serials {
                    let mut on = perms.only_serials.contains(&serial);
                    let last = on && perms.only_serials.len() == 1;
                    if ui
                        .add_enabled(!last, egui::Checkbox::new(&mut on, name))
                        .on_disabled_hover_text(LAST_PHONE_HINT)
                        .changed()
                    {
                        if on {
                            perms.only_serials.push(serial);
                        } else {
                            perms.only_serials.retain(|s| *s != serial);
                        }
                        changed = true;
                    }
                }
                if perms.only_serials.len() == 1 {
                    widgets::caption(ui, LAST_PHONE_HINT);
                }
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                widgets::heading(ui, "Recent activity");
                if !self.agents_ui.activity.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            let _ = agents::clear_activity();
                            self.agents_ui.activity.clear();
                        }
                    });
                }
            });
            ui.add_space(4.0);
            if self.agents_ui.activity.is_empty() {
                widgets::caption(
                    ui,
                    "Nothing yet. Every action an AI app takes shows up here.",
                );
            }
            let entries: Vec<ActivityEntry> =
                self.agents_ui.activity.iter().take(12).cloned().collect();
            for a in entries {
                let target = self.pretty_target(&a.target);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    if a.ok {
                        icons::paint(ui.painter(), r, Icon::Check, p.accent);
                    } else {
                        ui.painter().rect_filled(
                            Rect::from_center_size(r.center(), Vec2::splat(7.0)),
                            CornerRadius::same(1),
                            p.amber,
                        );
                    }
                    let mut text = a.tool.clone();
                    if !target.is_empty() {
                        text.push_str(&format!(" · {target}"));
                    }
                    if !a.ok {
                        let why = match a.note.as_str() {
                            "PAUSED_BY_HUMAN" => "refused, paused",
                            "NOT_PERMITTED" => "blocked, switched off",
                            "PHONE_NOT_ALLOWED" => "blocked, phone not allowed",
                            _ => "failed",
                        };
                        text.push_str(&format!(" · {why}"));
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(egui::FontId::monospace(11.5))
                                .color(p.text),
                        )
                        .truncate(),
                    )
                    .on_hover_text(format!(
                        "{} · {}",
                        agents::client_display_name(&a.client),
                        ago(a.t_ms)
                    ));
                });
            }
        });
        if changed {
            self.save_agent_perms(perms);
        }
    }
}

/// Permission row with a switch; `None` draws a locked, always-on switch.
fn perm_row(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    desc: &str,
    value: Option<&mut bool>,
) -> bool {
    widgets::setting_row(ui, title, desc, |ui| match value {
        Some(v) => widgets::switch(ui, v).changed(),
        None => {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(36.0, 20.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), p.accent.gamma_multiply(0.45));
            ui.painter().circle_filled(
                egui::pos2(rect.right() - 10.0, rect.center().y),
                7.0,
                egui::Color32::WHITE,
            );
            resp.on_hover_text("Always on: agents can always look");
            false
        }
    })
}

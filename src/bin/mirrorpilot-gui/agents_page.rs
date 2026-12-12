//! AI Agents screen: is an AI app connected, what may it do, how do I stop it.
//!
//! Copy-ready settings per AI app (with the absolute path of the installed CLI, so they
//! work even when PATH isn't refreshed), a connection test, permission switches that the
//! MCP server enforces, "Ask me first" with its Allow/Deny prompt, and the recent
//! activity it records.

use super::*;
use crate::icons::{self, Icon};
use crate::shell;
use crate::theme::{self, Palette};
use crate::widgets::{self, Btn, Kind, Tone};
use adb_mirror::agents::approvals::{self, Decision, Grant, Request};
use adb_mirror::agents::{self, ActivityEntry, AgentPermissions, AskFirst, ClientSession};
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
    /// "Ask me first" requests waiting for an answer, oldest first.
    pub approvals: Vec<Request>,
    /// "Allow for 5 minutes" answers that still apply.
    pub grants: Vec<Grant>,
    /// Ready to answer requests: exists only while "Ask me first" is on.
    watcher: Option<approvals::Watcher>,
    /// Set by the watcher thread when the approvals folder changed.
    approvals_changed: Arc<AtomicBool>,
    /// When each request was first shown; its buttons work only after a short moment,
    /// so a click meant for something else can't answer a prompt that just appeared.
    shown_at: HashMap<String, Instant>,
    /// The request on the prompt card, and since when it has been the one shown. A queued
    /// request that moves onto the card waits again, so a double-click can't answer it.
    front: Option<(String, Instant)>,
    /// The waiting list's order on the AI Agents page, and when it last changed (rows move
    /// up under the pointer when one is answered).
    list_order: (Vec<String>, Instant),
    /// When the window last came to the front: the click that brings it forward mustn't
    /// also answer.
    focused_at: Option<Instant>,
    was_focused: bool,
    /// The prompt card's and the waiting list's buttons in the last frame, so keyboard
    /// focus can be taken off them when another request takes their place.
    card_buttons: Vec<egui::Id>,
    list_buttons: Vec<egui::Id>,
    /// Some widget had keyboard focus when this frame began.
    focused_at_start: bool,
    ctx: egui::Context,
}

/// How long a new prompt's buttons stay disabled.
const ARM_DELAY: Duration = Duration::from_millis(700);

/// How long until buttons shown since `moments` (the latest counts) start to work;
/// `Duration::ZERO` when they already do.
fn arm_wait(moments: &[Option<Instant>]) -> Duration {
    moments
        .iter()
        .flatten()
        .max()
        .map(|latest| ARM_DELAY.saturating_sub(latest.elapsed()))
        .unwrap_or(ARM_DELAY)
}

/// Size and modified time of a file; `None` when it is missing or can't be inspected.
fn file_stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// Takes keyboard focus off `buttons` (they now stand for another request), so a Space
/// or Enter meant for the old request can't answer the new one.
fn drop_focus_from(ctx: &egui::Context, buttons: &[egui::Id]) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused().filter(|id| buttons.contains(id)) {
            m.surrender_focus(id);
        }
    });
}

/// Whether Tab and Shift+Tab may reach the prompt card's buttons: only while keyboard
/// focus is on some widget (`focused_at_start`: when the frame began; a Tab clears it
/// while moving it). With nothing focused (as after a request was answered or ran out
/// of time), Shift+Tab would otherwise jump straight to the card's last button, Deny,
/// the last thing in the tab order.
fn card_takes_keys(focused_at_start: bool, ctx: &egui::Context) -> bool {
    focused_at_start || ctx.memory(|m| m.focused().is_some())
}

/// Where the prompt card floats: over every page, top centre. Clicks on the card stay
/// on it, but the card itself isn't a stop for Tab (egui's default would make it one).
fn prompt_area() -> egui::Area {
    egui::Area::new(egui::Id::new("agent-approval"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 18.0))
        .order(egui::Order::Foreground)
        .interactable(true)
        .sense(Sense::CLICK)
}

/// The app the rail card and the AI Agents banner name, and its last action: the newest
/// action by an app that is still connected, else the app that connected last, with no
/// action. `activity` is newest first, `clients` oldest first.
fn status_subject<'a>(
    clients: &'a [ClientSession],
    activity: &'a [ActivityEntry],
) -> Option<(&'a str, Option<&'a ActivityEntry>)> {
    let last = clients.last()?;
    Some(
        match activity
            .iter()
            .find(|a| clients.iter().any(|c| c.client == a.client))
        {
            Some(a) => (a.client.as_str(), Some(a)),
            None => (last.client.as_str(), None),
        },
    )
}

/// The banner's title: the app `status_subject` names, and how many others are connected.
fn banner_title(name: &str, connected: usize) -> String {
    if connected > 1 {
        format!("{name} and {} more can use your phones", connected - 1)
    } else {
        format!("{name} can use your phones")
    }
}

impl AgentsUi {
    /// Call first thing each frame, before any widget.
    pub fn frame_start(&mut self, ctx: &egui::Context) {
        self.focused_at_start = ctx.memory(|m| m.focused().is_some());
    }

    /// Notes when the window comes to the front (call once a frame).
    fn note_focus(&mut self, focused: bool) {
        if focused && !self.was_focused {
            self.focused_at = Some(Instant::now());
        }
        self.was_focused = focused;
    }

    /// When `id` became the request on the prompt card.
    fn front_since(&mut self, id: &str) -> Instant {
        match &self.front {
            Some((front, since)) if front == id => *since,
            _ => {
                let now = Instant::now();
                self.front = Some((id.to_string(), now));
                now
            }
        }
    }

    /// When the waiting list last changed order.
    fn list_order_since(&mut self, ids: Vec<String>) -> Instant {
        if self.list_order.0 != ids {
            self.list_order = (ids, Instant::now());
        }
        self.list_order.1
    }

    pub fn new(ctx: &egui::Context) -> Self {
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
            approvals: Vec::new(),
            grants: Vec::new(),
            watcher: None,
            approvals_changed: Arc::new(AtomicBool::new(false)),
            shown_at: HashMap::new(),
            front: None,
            list_order: (Vec::new(), Instant::now()),
            focused_at: None,
            was_focused: false,
            card_buttons: Vec::new(),
            list_buttons: Vec::new(),
            focused_at_start: false,
            ctx: ctx.clone(),
        };
        s.refresh();
        s
    }

    /// Starts or stops answering requests to match the "Ask me first" setting. Nothing
    /// runs while it is off.
    fn sync_watcher(&mut self) {
        let want = self.perms.ask.enabled() && !self.perms_unreadable;
        if want && self.watcher.is_none() {
            let changed = self.approvals_changed.clone();
            let ctx = self.ctx.clone();
            match approvals::Watcher::start(move || {
                changed.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }) {
                Ok(w) => {
                    self.watcher = Some(w);
                    self.approvals_changed.store(true, Ordering::Relaxed);
                }
                Err(e) => adb_mirror::applog::log(
                    adb_mirror::applog::Level::Warn,
                    &format!("Ask me first: couldn't get ready to answer: {e}"),
                ),
            }
        } else if !want && self.watcher.is_some() {
            self.watcher = None;
            self.approvals.clear();
            self.shown_at.clear();
            // Turning asking off and on again starts afresh.
            let _ = approvals::end_grants();
            self.grants.clear();
        }
    }

    /// Re-reads waiting requests and grants. True when a request appeared that wasn't
    /// shown before.
    fn scan_approvals(&mut self) -> bool {
        if self.watcher.is_none() {
            self.approvals.clear();
            self.grants.clear();
            return false;
        }
        self.approvals = approvals::pending();
        self.grants = approvals::active_grants();
        let now = Instant::now();
        let mut new = false;
        self.shown_at
            .retain(|id, _| self.approvals.iter().any(|r| &r.id == id));
        for r in &self.approvals {
            self.shown_at.entry(r.id.clone()).or_insert_with(|| {
                new = true;
                now
            });
        }
        new
    }

    /// Re-read permissions, connected apps and activity (small files; every 2 s).
    pub fn refresh(&mut self) {
        let (perms, bad) = agents::load_permissions();
        self.perms = perms;
        self.perms_unreadable = bad;
        self.sync_watcher();
        if self.watcher.is_some() {
            // A safety net beside the watcher; a tiny folder, read only while asking is on.
            self.approvals_changed.store(true, Ordering::Relaxed);
        }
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
        let (client, last) = status_subject(&self.clients, &self.activity)?;
        let name = agents::client_display_name(client);
        Some(match last {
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
                self.agents_ui.sync_watcher();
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
        let subject = status_subject(&self.agents_ui.clients, &self.agents_ui.activity)
            .map(|(client, last)| (client.to_string(), last.cloned()));
        let (tint, edge, title, body) = if paused {
            let body = if self.agent_pause_unreadable {
                "The pause setting couldn't be read, so agents are held paused to be safe. AI apps can still look at your phones but every tap, key, install or automation is refused.".to_string()
            } else {
                "You're in control. AI apps can still look at your phones and read their status, but every tap, key, install or automation is refused until you let them continue.".to_string()
            };
            (p.amber_tint, p.amber, "Agents are paused".to_string(), body)
        } else if let Some((client, last)) = subject {
            let name = agents::client_display_name(&client);
            let title = banner_title(&name, self.agents_ui.clients.len());
            let body = match last {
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
            changed |= self.ask_first_section(ui, p, &mut perms);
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
                    if let Some(how) = approval_words(&a.approval) {
                        text.push_str(&format!(" · {how}"));
                    }
                    if !a.ok {
                        text.push_str(&format!(" · {}", refusal_words(&a.note)));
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

/// "type text", "open a link": what a tool does, to finish "<App> wants to …".
fn action_words(tool: &str) -> String {
    match tool {
        "tap_text" => "tap".into(),
        "tap_position" => "tap the screen".into(),
        "scroll" => "scroll".into(),
        "type_text" => "type text".into(),
        "press_key" => "press a key".into(),
        "unlock_devices" => "unlock phones".into(),
        "install_apk" => "install an app".into(),
        "run_automation" => "run an automation".into(),
        "open_url" => "open a link".into(),
        "launch_app" => "open an app".into(),
        "start_mirror" => "open a mirror window".into(),
        "stop_mirror" => "close a mirror window".into(),
        other => format!("use {other}"),
    }
}

/// Why a call was refused, in plain words, for Recent activity.
fn refusal_words(note: &str) -> &'static str {
    match note {
        "PAUSED_BY_HUMAN" => "refused, paused",
        "NOT_PERMITTED" => "blocked, switched off",
        "PHONE_NOT_ALLOWED" => "blocked, phone not allowed",
        "DENIED_BY_HUMAN" => "you said no",
        "APPROVAL_TIMEOUT" => "no answer in time",
        "APPROVAL_UNAVAILABLE" => "not asked, MirrorPilot was closed",
        "FAILED_ON_ALL_PHONES" => "failed on every phone",
        _ => "failed",
    }
}

fn approval_words(approval: &str) -> Option<&'static str> {
    match approval {
        "allowed" => Some("you allowed"),
        "allowed_for_a_while" => Some("allowed for 5 min"),
        _ => None,
    }
}

const TIMEOUT_CHOICES: [(u32, &str); 6] = [
    (15, "15 s"),
    (30, "30 s"),
    (45, "45 s"),
    (60, "1 min"),
    (120, "2 min"),
    (300, "5 min"),
];

impl MirrorApp {
    /// Each frame: pick up new "Ask me first" requests, get the person's attention when
    /// the window isn't in front, and draw the prompt above every page.
    pub(super) fn approvals_frame(&mut self, ctx: &egui::Context) {
        if self
            .agents_ui
            .approvals_changed
            .swap(false, Ordering::Relaxed)
            && self.agents_ui.scan_approvals()
            && !ctx.input(|i| i.focused)
        {
            // Flashes the taskbar button until the window is brought to the front.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Critical,
            ));
        }
        self.agents_ui.note_focus(ctx.input(|i| i.focused));
        let now = agents::now_ms();
        self.agents_ui.approvals.retain(|r| r.expires_ms > now);
        let Some(req) = self.agents_ui.approvals.first().cloned() else {
            self.agents_ui.front = None;
            drop_focus_from(ctx, &std::mem::take(&mut self.agents_ui.card_buttons));
            return;
        };
        let p = theme::pal(ctx);
        let more = self.agents_ui.approvals.len() - 1;
        let changed = !matches!(&self.agents_ui.front, Some((id, _)) if *id == req.id);
        if changed {
            // Answered, ran out of time or gone: nothing on the next card is focused
            // until the person clicks it or tabs to it.
            drop_focus_from(ctx, &self.agents_ui.card_buttons);
        }
        let front = self.agents_ui.front_since(&req.id);
        let wait = arm_wait(&[
            self.agents_ui.shown_at.get(&req.id).copied(),
            Some(front),
            self.agents_ui.focused_at,
        ]);
        let armed = wait.is_zero();
        let keys = card_takes_keys(self.agents_ui.focused_at_start, ctx);
        let mut decision = None;
        let mut buttons = Vec::new();
        prompt_area().show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.card)
                .stroke(Stroke::new(1.5_f32, p.sky))
                .corner_radius(CornerRadius::same(theme::R_LG))
                .inner_margin(Margin::symmetric(16, 14))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 28,
                    spread: 0,
                    color: p.shadow,
                })
                .show(ui, |ui| {
                    ui.set_width(440.0);
                    // Buttons get their ids from the request, so focus left on
                    // one can't carry over to the same button of the next request.
                    decision = ui
                        .push_id(&req.id, |ui| {
                            self.approval_card(ui, &p, &req, armed, keys, more, &mut buttons)
                        })
                        .inner;
                });
        });
        self.agents_ui.card_buttons = buttons;
        if let Some(d) = decision {
            self.answer_approval(&req, d);
        }
        // Count down, and arm the buttons, without waiting for the next heartbeat.
        ctx.request_repaint_after(if armed {
            Duration::from_secs(1)
        } else {
            wait + Duration::from_millis(20)
        });
    }

    fn answer_approval(&mut self, req: &Request, decision: Decision) {
        match approvals::answer(req, decision) {
            Ok(()) => {
                self.agents_ui.approvals.retain(|r| r.id != req.id);
                self.agents_ui.shown_at.remove(&req.id);
                if decision == Decision::AllowFor5Minutes {
                    self.agents_ui.grants = approvals::active_grants();
                }
            }
            Err(e) => self.set_toast(false, format!("Couldn't send your answer: {e}")),
        }
    }

    /// One request with its three answers. Returns the answer clicked, if any; the
    /// buttons' ids go into `buttons`. `keys`: Tab and Shift+Tab may reach the buttons.
    #[allow(clippy::too_many_arguments)]
    fn approval_card(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        req: &Request,
        armed: bool,
        keys: bool,
        more: usize,
        buttons: &mut Vec<egui::Id>,
    ) -> Option<Decision> {
        let app = agents::client_display_name(&req.client);
        let mut decision = None;
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            icons::show(ui, Icon::Agent, 18.0, p.sky);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("{app} wants to {}", action_words(&req.tool)))
                        .font(theme::strong(14.0))
                        .color(p.text),
                )
                .wrap(),
            );
        });
        if !req.detail.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.pretty_target(&req.detail))
                        .font(egui::FontId::monospace(12.0))
                        .color(p.text),
                )
                .wrap(),
            );
        }
        let phones = if req.all_phones {
            "On every phone it may use".to_string()
        } else {
            let mut names: Vec<String> = req.phones.iter().map(|s| self.phone_name(s)).collect();
            if req.more_phones > 0 {
                names.push(format!("{} more", req.more_phones));
            }
            format!("On {}", names.join(", "))
        };
        ui.add(egui::Label::new(egui::RichText::new(phones).size(12.5).color(p.muted)).wrap());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let allow = Btn::primary("Allow")
                .enabled(armed)
                .focusable(keys)
                .show(ui);
            buttons.push(allow.id);
            if allow.clicked() {
                decision = Some(Decision::Allow);
            }
            let for_a_while = Btn::secondary("Allow for 5 minutes")
                .enabled(armed)
                .focusable(keys)
                .show(ui)
                .on_hover_text(format!(
                    "Also allow \u{201c}{}\u{201d} from {app} without asking, for {} minutes",
                    req.group.label(),
                    approvals::GRANT_MINUTES
                ));
            buttons.push(for_a_while.id);
            if for_a_while.clicked() {
                decision = Some(Decision::AllowFor5Minutes);
            }
            let deny = Btn::new(Kind::Danger, "Deny")
                .enabled(armed)
                .focusable(keys)
                .show(ui);
            buttons.push(deny.id);
            if deny.clicked() {
                decision = Some(Decision::Deny);
            }
        });
        let left = req
            .expires_ms
            .saturating_sub(agents::now_ms())
            .div_ceil(1000);
        let mut note = format!("No answer in {left} s means no.");
        if more > 0 {
            note.push_str(&format!(" {more} more waiting."));
        }
        widgets::caption(ui, &note);
        decision
    }

    /// "Ask me first" settings, requests waiting and "Allow for 5 minutes" in force.
    /// Returns true when `perms` changed.
    fn ask_first_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        perms: &mut AgentPermissions,
    ) -> bool {
        let mut changed = false;
        let mut on = perms.ask.enabled();
        widgets::hdivider(ui);
        if perm_row(
            ui,
            p,
            "Ask me first",
            "Show each action and wait for Allow or Deny. Looking is never asked.",
            Some(&mut on),
        ) {
            perms.ask = AskFirst {
                every: on,
                timeout_secs: perms.ask.timeout_secs,
                ..AskFirst::default()
            };
            changed = true;
        }
        if !perms.ask.enabled() {
            return changed;
        }
        let ask = &mut perms.ask;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if ui.radio(ask.every, "Before every action").clicked() && !ask.every {
                ask.every = true;
                changed = true;
            }
            if ui.radio(!ask.every, "Only for:").clicked() && ask.every {
                ask.every = false;
                if !(ask.control || ask.install_and_automations || ask.open_and_launch) {
                    ask.control = true;
                }
                changed = true;
            }
        });
        if !ask.every {
            ui.indent("ask-groups", |ui| {
                let picked = [
                    ask.control,
                    ask.install_and_automations,
                    ask.open_and_launch,
                ];
                let last = picked.iter().filter(|b| **b).count() == 1;
                for (value, label, hint) in [
                    (
                        &mut ask.control,
                        "Control phones",
                        "Tap, type, swipe, keys, unlock, and running automations",
                    ),
                    (
                        &mut ask.install_and_automations,
                        "Install apps & run automations",
                        "Install APK files, run saved automations",
                    ),
                    (
                        &mut ask.open_and_launch,
                        "Open links & apps",
                        "Open a web link, open an app, and running automations",
                    ),
                ] {
                    let lone = last && *value;
                    if ui
                        .add_enabled(!lone, egui::Checkbox::new(value, label))
                        .on_hover_text(hint)
                        .on_disabled_hover_text("To stop asking, turn off Ask me first.")
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            widgets::muted(ui, "Wait for an answer");
            let current = TIMEOUT_CHOICES
                .iter()
                .find(|(s, _)| *s == ask.timeout_secs)
                .map(|(_, l)| l.to_string())
                .unwrap_or_else(|| format!("{} s", ask.timeout().as_secs()));
            egui::ComboBox::from_id_salt("ask-timeout")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (secs, label) in TIMEOUT_CHOICES {
                        if ui
                            .selectable_value(&mut ask.timeout_secs, secs, label)
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
        })
        .response
        .on_hover_text("Then the agent is told you didn't answer. Many AI apps give up on their own after 1 minute.");
        widgets::caption(
            ui,
            "Keep MirrorPilot open: while it's closed, agents are told to ask you to open it.",
        );

        // Requests waiting (the same ones the prompt shows, one at a time).
        let waiting = self.agents_ui.approvals.clone();
        let ids: Vec<String> = waiting.iter().map(|r| r.id.clone()).collect();
        if ids != self.agents_ui.list_order.0 {
            // A row was answered, ran out of time or moved: take focus off the rows.
            drop_focus_from(ui.ctx(), &self.agents_ui.list_buttons);
        }
        let order_since = self.agents_ui.list_order_since(ids);
        let mut answer: Option<(Request, Decision)> = None;
        let mut buttons = Vec::new();
        if !waiting.is_empty() {
            ui.add_space(6.0);
            widgets::pill(
                ui,
                Tone::Agent,
                &format!("{} waiting for you", waiting.len()),
            );
            for req in &waiting {
                let armed = arm_wait(&[
                    self.agents_ui.shown_at.get(&req.id).copied(),
                    Some(order_since),
                    self.agents_ui.focused_at,
                ])
                .is_zero();
                // Ids from the request, so a row's focus doesn't pass to the row below.
                ui.push_id(&req.id, |ui| {
                    ui.horizontal(|ui| {
                        let mut text = format!(
                            "{}: {}",
                            agents::client_display_name(&req.client),
                            action_words(&req.tool)
                        );
                        if !req.detail.is_empty() {
                            text.push_str(&format!(" \u{b7} {}", self.pretty_target(&req.detail)));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let deny = Btn::new(Kind::Danger, "Deny")
                                .small()
                                .enabled(armed)
                                .show(ui);
                            buttons.push(deny.id);
                            if deny.clicked() {
                                answer = Some((req.clone(), Decision::Deny));
                            }
                            let allow = Btn::primary("Allow").small().enabled(armed).show(ui);
                            buttons.push(allow.id);
                            if allow.clicked() {
                                answer = Some((req.clone(), Decision::Allow));
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(text).size(12.0).color(p.text),
                                )
                                .truncate(),
                            );
                        });
                    })
                });
            }
        }
        self.agents_ui.list_buttons = buttons;
        // "Allow for 5 minutes" still in force.
        let now = agents::now_ms();
        let grants: Vec<Grant> = self
            .agents_ui
            .grants
            .iter()
            .filter(|g| g.until_ms > now)
            .cloned()
            .collect();
        let mut end = false;
        if !grants.is_empty() {
            ui.add_space(4.0);
            for g in &grants {
                let mins = g.until_ms.saturating_sub(now).div_ceil(60_000);
                widgets::caption(
                    ui,
                    &format!(
                        "Not asking {} about {} for {mins} more min.",
                        agents::client_display_name(&g.client),
                        g.group.label().to_lowercase()
                    ),
                );
            }
            end = Btn::secondary("Ask again now").small().show(ui).clicked();
        }
        if let Some((req, d)) = answer {
            self.answer_approval(&req, d);
        }
        if end {
            match approvals::end_grants() {
                Ok(()) => self.agents_ui.grants.clear(),
                Err(e) => self.set_toast(false, format!("Couldn't end the 5 minutes: {e}")),
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_wait_from_the_latest_moment() {
        let long_ago = Instant::now() - Duration::from_secs(5);
        assert!(arm_wait(&[Some(long_ago)]).is_zero(), "seen long ago: works");
        // A request seen long ago that only just moved onto the card, or a window that
        // only just came to the front, waits again.
        let just_now = Instant::now();
        assert!(arm_wait(&[Some(long_ago), Some(just_now)]) > Duration::from_millis(500));
        assert!(arm_wait(&[Some(long_ago), None, Some(just_now)]) > Duration::from_millis(500));
        assert_eq!(arm_wait(&[None, None]), ARM_DELAY, "nothing known: wait the full delay");
    }

    fn client(name: &str, started_ms: u64) -> ClientSession {
        ClientSession {
            pid: 1,
            client: name.into(),
            started_ms,
        }
    }

    fn action(name: &str, t_ms: u64) -> ActivityEntry {
        ActivityEntry {
            t_ms,
            client: name.into(),
            tool: "press_key".into(),
            target: String::new(),
            ok: true,
            note: String::new(),
            approval: String::new(),
        }
    }

    fn subject_time<'a>(
        clients: &'a [ClientSession],
        activity: &'a [ActivityEntry],
    ) -> Option<(&'a str, Option<u64>)> {
        status_subject(clients, activity).map(|(c, a)| (c, a.map(|a| a.t_ms)))
    }

    #[test]
    fn banner_names_the_app_whose_action_it_shows() {
        // X acted, Y connected later without acting: title and "Last:" are both X's.
        let clients = [client("agent-x", 1), client("agent-y", 5)];
        let mut x_action = action("agent-x", 3);
        x_action.tool = "tap_text".into();
        let activity = [x_action, action("agent-gone", 9)];
        let (name, last) = status_subject(&clients, &activity).unwrap();
        assert_eq!(banner_title(name, clients.len()), "agent-x and 1 more can use your phones");
        assert_eq!(last.map(|a| a.tool.as_str()), Some("tap_text"));
        assert_eq!(banner_title("agent-x", 1), "agent-x can use your phones");
    }

    #[test]
    fn status_names_the_app_that_acted() {
        // X connected and acted, then Y connected and did nothing: the card is about X.
        let clients = [client("agent-x", 1), client("agent-y", 5)];
        let activity = [action("agent-x", 3), action("agent-x", 2)];
        assert_eq!(
            subject_time(&clients, &activity),
            Some(("agent-x", Some(3)))
        );
        // Y's action is newer: now it's Y, with Y's time.
        let activity = [action("agent-y", 6), action("agent-x", 3)];
        assert_eq!(
            subject_time(&clients, &activity),
            Some(("agent-y", Some(6)))
        );
    }

    #[test]
    fn status_without_actions_names_who_is_connected() {
        let clients = [client("agent-x", 1), client("agent-y", 5)];
        assert_eq!(subject_time(&clients, &[]), Some(("agent-y", None)));
        // Actions by an app that has since gone away don't count.
        let activity = [action("agent-gone", 9)];
        assert_eq!(subject_time(&clients, &activity), Some(("agent-y", None)));
        let activity = [action("agent-gone", 9), action("agent-x", 3)];
        assert_eq!(
            subject_time(&clients, &activity),
            Some(("agent-x", Some(3)))
        );
        assert_eq!(subject_time(&[], &activity), None, "nobody connected");
    }

    /// A page with two buttons and, above it, a card with three, drawn like the prompt
    /// card (last in the tab order). Returns (page ids, card ids, focused).
    fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        rule: bool,
    ) -> (Vec<egui::Id>, Vec<egui::Id>, Option<egui::Id>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let (mut page, mut card) = (Vec::new(), Vec::new());
        let _ = ctx.run(input, |ctx| {
            let at_start = ctx.memory(|m| m.focused().is_some());
            egui::CentralPanel::default().show(ctx, |ui| {
                page.push(Btn::secondary("Page A").show(ui).id);
                page.push(Btn::secondary("Page B").show(ui).id);
            });
            let keys = !rule || card_takes_keys(at_start, ctx);
            prompt_area().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for label in ["Allow", "Allow for 5 minutes", "Deny"] {
                        card.push(Btn::secondary(label).focusable(keys).show(ui).id);
                    }
                });
            });
        });
        (page, card, ctx.memory(|m| m.focused()))
    }

    /// A window-less context with the fonts the app's buttons use.
    fn test_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        let plain = fonts.families[&egui::FontFamily::Proportional].clone();
        fonts.families.insert(theme::semibold(), plain);
        ctx.set_fonts(fonts);
        ctx
    }

    fn tab(shift: bool) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if shift {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            },
        }]
    }

    /// Shift+Tab with nothing focused, then a quiet frame; where focus ends up.
    fn shift_tab_from_nothing(rule: bool) -> (Vec<egui::Id>, Vec<egui::Id>, Option<egui::Id>) {
        let ctx = test_ctx();
        frame(&ctx, vec![], rule);
        frame(&ctx, vec![], rule);
        frame(&ctx, tab(true), rule);
        frame(&ctx, vec![], rule)
    }

    #[test]
    fn shift_tab_from_nothing_skips_the_card() {
        // Without the rule, egui wraps to the last button there is: the card's Deny.
        let (_, card, focused) = shift_tab_from_nothing(false);
        assert_eq!(focused, Some(card[2]));
        // With it, focus goes to the page's last button instead.
        let (page, _, focused) = shift_tab_from_nothing(true);
        assert_eq!(focused, Some(page[1]));
    }

    #[test]
    fn the_card_can_still_be_tabbed_to_and_left() {
        let ctx = test_ctx();
        let (page, card, _) = frame(&ctx, vec![], true);
        ctx.memory_mut(|m| m.request_focus(page[1]));
        frame(&ctx, vec![], true);
        // Tab from the page's last button reaches the card's first.
        frame(&ctx, tab(false), true);
        let (_, _, focused) = frame(&ctx, vec![], true);
        assert_eq!(focused, Some(card[0]));
        frame(&ctx, tab(false), true);
        let (_, _, focused) = frame(&ctx, vec![], true);
        assert_eq!(focused, Some(card[1]));
        // Taking focus off the card's buttons leaves nothing focused, and the next
        // Shift+Tab doesn't land on the card.
        drop_focus_from(&ctx, &card);
        assert_eq!(ctx.memory(|m| m.focused()), None);
        frame(&ctx, vec![], true);
        frame(&ctx, tab(true), true);
        let (_, _, focused) = frame(&ctx, vec![], true);
        assert_eq!(focused, Some(page[1]));
        // Focus elsewhere is left alone.
        drop_focus_from(&ctx, &card);
        assert_eq!(ctx.memory(|m| m.focused()), Some(page[1]));
    }
}

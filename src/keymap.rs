//! Game keys: PC keys that tap (or hold) a spot on the phone screen while a mirror window is
//! in front. Profiles are saved in `keymaps.json` in the data folder; the hooks that use them
//! live in `sync.rs`. [`KeyPlayer`] turns key presses into touches (one finger), without
//! any Windows or adb parts, so it can be tested on its own.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// One PC key bound to a spot on the phone screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyBind {
    /// Windows virtual-key code (0 = no key chosen yet).
    pub vk: u16,
    /// Key name as Windows shows it ("W", "Space", "Left").
    pub label: String,
    /// Spot, as a fraction of the phone's picture in the mirror window (0.0..=1.0; black
    /// bars around the picture don't count).
    pub nx: f32,
    pub ny: f32,
    /// Hold the finger down for as long as the key is held (movement pads, charge buttons)
    /// instead of one tap per key press.
    #[serde(default)]
    pub hold: bool,
    /// The window was wider than tall when the spot was picked (only used to draw the preview).
    #[serde(default)]
    pub landscape: bool,
}

/// Swipe keys run over this many milliseconds unless set otherwise.
pub const DEFAULT_SWIPE_MS: u32 = 200;
/// Turbo keys tap this often (milliseconds) unless set otherwise.
pub const DEFAULT_TURBO_MS: u32 = 100;
/// Turbo keys never tap more often than this (milliseconds).
pub const MIN_TURBO_MS: u32 = 50;
/// A new direction pad reaches this far from its centre (fraction of the picture's width).
pub const DEFAULT_PAD_RADIUS: f32 = 0.08;

fn default_swipe_ms() -> u32 {
    DEFAULT_SWIPE_MS
}
fn default_turbo_ms() -> u32 {
    DEFAULT_TURBO_MS
}
fn default_pad_radius() -> f32 {
    DEFAULT_PAD_RADIUS
}

/// Key kinds beyond tap and hold. They are kept in their own list (`gestures`) so
/// MirrorPilot 0.8, which only knows `binds`, still reads the file (it leaves them out).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gesture {
    /// Windows virtual-key code (0 = no key chosen yet). Direction pads use [`PadKeys`].
    #[serde(default)]
    pub vk: u16,
    #[serde(default)]
    pub label: String,
    /// Where a swipe starts, a pad's centre or the spot a turbo key taps, as a fraction of
    /// the phone's picture (like [`KeyBind::nx`]).
    pub nx: f32,
    pub ny: f32,
    /// The picture was wider than tall when it was placed (only used to draw the preview).
    #[serde(default)]
    pub landscape: bool,
    #[serde(flatten)]
    pub kind: GestureKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GestureKind {
    /// A press swipes from (`nx`, `ny`) to (`to_nx`, `to_ny`) over `ms` milliseconds.
    Swipe {
        to_nx: f32,
        to_ny: f32,
        #[serde(default = "default_swipe_ms")]
        ms: u32,
    },
    /// Holding direction keys puts a finger down at the centre and moves it `radius`
    /// (a fraction of the picture's width) toward the keys held, diagonals included.
    Pad {
        #[serde(default)]
        keys: PadKeys,
        #[serde(default = "default_pad_radius")]
        radius: f32,
    },
    /// While the key is held, the spot is tapped every `every_ms` milliseconds.
    Turbo {
        #[serde(default = "default_turbo_ms")]
        every_ms: u32,
    },
}

/// Which four keys steer a direction pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadKeys {
    #[default]
    Wasd,
    Arrows,
}

impl PadKeys {
    /// Virtual-key codes for up, left, down, right.
    pub fn vks(self) -> [u16; 4] {
        match self {
            PadKeys::Wasd => [0x57, 0x41, 0x53, 0x44],
            PadKeys::Arrows => [0x26, 0x25, 0x28, 0x27],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PadKeys::Wasd => "WASD",
            PadKeys::Arrows => "Arrows",
        }
    }

    /// Short names for up, left, down, right (drawn around the pad).
    pub fn short(self) -> [&'static str; 4] {
        match self {
            PadKeys::Wasd => ["W", "A", "S", "D"],
            PadKeys::Arrows => ["\u{2191}", "\u{2190}", "\u{2193}", "\u{2192}"],
        }
    }
}

impl Gesture {
    /// The keys this uses (four for a pad, none when no key is chosen yet).
    pub fn vks(&self) -> Vec<u16> {
        match &self.kind {
            GestureKind::Pad { keys, .. } => keys.vks().to_vec(),
            _ if self.vk == 0 => Vec::new(),
            _ => vec![self.vk],
        }
    }

    /// The key's name, or the pad's key set.
    pub fn key_name(&self) -> String {
        match &self.kind {
            GestureKind::Pad { keys, .. } => keys.label().to_string(),
            _ => self.label.clone(),
        }
    }
}

/// Every kind of game key, for choosing one in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Tap,
    Hold,
    Swipe,
    Pad,
    Turbo,
}

impl KeyKind {
    pub const ALL: [KeyKind; 5] = [KeyKind::Tap, KeyKind::Hold, KeyKind::Swipe, KeyKind::Pad, KeyKind::Turbo];

    pub fn name(self) -> &'static str {
        match self {
            KeyKind::Tap => "Tap",
            KeyKind::Hold => "Hold",
            KeyKind::Swipe => "Swipe",
            KeyKind::Pad => "Direction pad",
            KeyKind::Turbo => "Turbo",
        }
    }
}

/// One key of a profile: an entry in `binds` or in `gestures`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyRef {
    Bind(usize),
    Gesture(usize),
}

/// A named set of keys, usually one per game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyProfile {
    pub name: String,
    #[serde(default)]
    pub binds: Vec<KeyBind>,
    /// Swipe keys, direction pads and turbo keys (new after 0.8; 0.8 ignores this list).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gestures: Vec<Gesture>,
}

impl KeyProfile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            binds: Vec::new(),
            gestures: Vec::new(),
        }
    }

    pub fn kind_of(&self, r: KeyRef) -> Option<KeyKind> {
        match r {
            KeyRef::Bind(i) => self.binds.get(i).map(|b| if b.hold { KeyKind::Hold } else { KeyKind::Tap }),
            KeyRef::Gesture(i) => self.gestures.get(i).map(|g| match g.kind {
                GestureKind::Swipe { .. } => KeyKind::Swipe,
                GestureKind::Pad { .. } => KeyKind::Pad,
                GestureKind::Turbo { .. } => KeyKind::Turbo,
            }),
        }
    }

    /// The key's spot (a swipe's start, a pad's centre).
    pub fn point(&self, r: KeyRef) -> Option<(f32, f32)> {
        match r {
            KeyRef::Bind(i) => self.binds.get(i).map(|b| (b.nx, b.ny)),
            KeyRef::Gesture(i) => self.gestures.get(i).map(|g| (g.nx, g.ny)),
        }
    }

    pub fn set_point(&mut self, r: KeyRef, nx: f32, ny: f32) {
        let (nx, ny) = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
        match r {
            KeyRef::Bind(i) => {
                if let Some(b) = self.binds.get_mut(i) {
                    (b.nx, b.ny) = (nx, ny);
                }
            }
            KeyRef::Gesture(i) => {
                if let Some(g) = self.gestures.get_mut(i) {
                    (g.nx, g.ny) = (nx, ny);
                }
            }
        }
    }

    /// The keys an entry uses.
    pub fn vks_of(&self, r: KeyRef) -> Vec<u16> {
        match r {
            KeyRef::Bind(i) => self.binds.get(i).filter(|b| b.vk != 0).map(|b| vec![b.vk]).unwrap_or_default(),
            KeyRef::Gesture(i) => self.gestures.get(i).map(|g| g.vks()).unwrap_or_default(),
        }
    }

    /// Sets the key of a tap, hold, swipe or turbo entry (pads choose [`PadKeys`] instead).
    pub fn set_key(&mut self, r: KeyRef, vk: u16, label: String) {
        match r {
            KeyRef::Bind(i) => {
                if let Some(b) = self.binds.get_mut(i) {
                    (b.vk, b.label) = (vk, label);
                }
            }
            KeyRef::Gesture(i) => {
                if let Some(g) = self.gestures.get_mut(i) {
                    (g.vk, g.label) = (vk, label);
                }
            }
        }
    }

    /// Other entries that use one of `r`'s keys (only the first one found plays).
    pub fn clashes(&self, r: KeyRef) -> Vec<KeyRef> {
        let mine = self.vks_of(r);
        self.all_refs()
            .into_iter()
            .filter(|&o| o != r && self.vks_of(o).iter().any(|v| mine.contains(v)))
            .collect()
    }

    pub fn all_refs(&self) -> Vec<KeyRef> {
        (0..self.binds.len())
            .map(KeyRef::Bind)
            .chain((0..self.gestures.len()).map(KeyRef::Gesture))
            .collect()
    }

    /// Adds a key of `kind` at (`nx`, `ny`); `to` is where a swipe ends (a little above
    /// the start when not given).
    pub fn add(&mut self, kind: KeyKind, nx: f32, ny: f32, to: Option<(f32, f32)>, landscape: bool) -> KeyRef {
        let (nx, ny) = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
        let gesture = |kind| Gesture {
            vk: 0,
            label: String::new(),
            nx,
            ny,
            landscape,
            kind,
        };
        match kind {
            KeyKind::Tap | KeyKind::Hold => {
                self.binds.push(KeyBind {
                    vk: 0,
                    label: String::new(),
                    nx,
                    ny,
                    hold: kind == KeyKind::Hold,
                    landscape,
                });
                KeyRef::Bind(self.binds.len() - 1)
            }
            KeyKind::Swipe => {
                let (to_nx, to_ny) = to.unwrap_or((nx, (ny - 0.2).max(0.0)));
                self.gestures.push(gesture(GestureKind::Swipe {
                    to_nx: to_nx.clamp(0.0, 1.0),
                    to_ny: to_ny.clamp(0.0, 1.0),
                    ms: DEFAULT_SWIPE_MS,
                }));
                KeyRef::Gesture(self.gestures.len() - 1)
            }
            KeyKind::Pad => {
                // Arrows when another key already uses W, A, S or D.
                let wasd = PadKeys::Wasd.vks();
                let wasd_used = self.all_refs().into_iter().any(|r| self.vks_of(r).iter().any(|v| wasd.contains(v)));
                self.gestures.push(gesture(GestureKind::Pad {
                    keys: if wasd_used { PadKeys::Arrows } else { PadKeys::Wasd },
                    radius: DEFAULT_PAD_RADIUS,
                }));
                KeyRef::Gesture(self.gestures.len() - 1)
            }
            KeyKind::Turbo => {
                self.gestures.push(gesture(GestureKind::Turbo {
                    every_ms: DEFAULT_TURBO_MS,
                }));
                KeyRef::Gesture(self.gestures.len() - 1)
            }
        }
    }

    pub fn remove(&mut self, r: KeyRef) {
        match r {
            KeyRef::Bind(i) if i < self.binds.len() => {
                self.binds.remove(i);
            }
            KeyRef::Gesture(i) if i < self.gestures.len() => {
                self.gestures.remove(i);
            }
            _ => {}
        }
    }

    /// Turns an entry into another kind, keeping its spot and key where they still apply.
    /// Returns where it is now (it moves between `binds` and `gestures`).
    pub fn set_kind(&mut self, r: KeyRef, kind: KeyKind) -> KeyRef {
        let Some(old) = self.kind_of(r) else {
            return r;
        };
        if old == kind {
            return r;
        }
        if let (KeyRef::Bind(i), KeyKind::Tap | KeyKind::Hold) = (r, kind) {
            self.binds[i].hold = kind == KeyKind::Hold;
            return r;
        }
        let (nx, ny) = self.point(r).unwrap_or((0.5, 0.5));
        let (vk, label, landscape) = match r {
            KeyRef::Bind(i) => {
                let b = &self.binds[i];
                (b.vk, b.label.clone(), b.landscape)
            }
            KeyRef::Gesture(i) => {
                let g = &self.gestures[i];
                match g.kind {
                    GestureKind::Pad { .. } => (0, String::new(), g.landscape),
                    _ => (g.vk, g.label.clone(), g.landscape),
                }
            }
        };
        let swipe_end = match r {
            KeyRef::Gesture(i) => match self.gestures[i].kind {
                GestureKind::Swipe { to_nx, to_ny, .. } => Some((to_nx, to_ny)),
                _ => None,
            },
            _ => None,
        };
        // A gesture changing into another gesture keeps its place in the list.
        if let KeyRef::Gesture(i) = r {
            if kind != KeyKind::Tap && kind != KeyKind::Hold {
                let mut tmp = KeyProfile::new("");
                tmp.add(kind, nx, ny, swipe_end, landscape);
                if kind == KeyKind::Pad {
                    // Pick the pad's keys against the other pads of this set.
                    let others = self.gestures.iter().enumerate().any(|(j, g)| {
                        j != i && matches!(g.kind, GestureKind::Pad { keys: PadKeys::Wasd, .. })
                    });
                    if let GestureKind::Pad { keys, .. } = &mut tmp.gestures[0].kind {
                        *keys = if others { PadKeys::Arrows } else { PadKeys::Wasd };
                    }
                }
                let mut g = tmp.gestures.remove(0);
                if kind != KeyKind::Pad {
                    (g.vk, g.label) = (vk, label);
                }
                self.gestures[i] = g;
                return r;
            }
        }
        self.remove(r);
        let new = self.add(kind, nx, ny, swipe_end, landscape);
        if kind != KeyKind::Pad {
            self.set_key(new, vk, label);
        }
        new
    }
}

/// Everything saved in `keymaps.json`. Whether game keys are switched on is not saved:
/// they start off each time, so a key is never swallowed by surprise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyMaps {
    #[serde(default)]
    pub active: usize,
    #[serde(default)]
    pub profiles: Vec<KeyProfile>,
}

impl Default for KeyMaps {
    fn default() -> Self {
        Self {
            active: 0,
            profiles: vec![KeyProfile::new("Game 1")],
        }
    }
}

impl KeyMaps {
    /// The keys of the selected profile.
    pub fn active_binds(&self) -> &[KeyBind] {
        self.profiles
            .get(self.active)
            .map(|p| p.binds.as_slice())
            .unwrap_or(&[])
    }

    /// The selected profile (an empty one when there is none).
    pub fn active_profile(&self) -> KeyProfile {
        self.profiles
            .get(self.active)
            .cloned()
            .unwrap_or_else(|| KeyProfile::new(""))
    }

    /// Adds or replaces the binding for `bind.vk` in the selected profile.
    pub fn set_bind(&mut self, bind: KeyBind) {
        self.ensure_profile();
        let binds = &mut self.profiles[self.active].binds;
        match binds.iter_mut().find(|b| b.vk == bind.vk) {
            Some(existing) => *existing = bind,
            None => binds.push(bind),
        }
    }

    /// Keeps `active` pointing at a real profile, creating one if the list is empty.
    pub fn ensure_profile(&mut self) {
        if self.profiles.is_empty() {
            *self = Self::default();
        }
        if self.active >= self.profiles.len() {
            self.active = self.profiles.len() - 1;
        }
    }
}

// ── Playing game keys ─────────────────────────────────────────────────────────────────
//
// There is one finger. A key that touches takes it: if another key was holding it down,
// that finger is lifted first. A hold key or pad that lost the finger this way doesn't
// touch again until it is pressed again (a pad: until its direction keys change).

/// A spot on the phone picture: (`nx`, `ny`) as fractions of it, moved by (`dx`, `dy`)
/// picture widths (a direction pad's push, the same distance across and down on any phone).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub nx: f32,
    pub ny: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Spot {
    pub fn at(nx: f32, ny: f32) -> Self {
        Self { nx, ny, dx: 0.0, dy: 0.0 }
    }

    /// Phone pixels for a `width`×`height` phone (either way round) turned as `landscape`.
    pub fn to_px(&self, width: u32, height: u32, landscape: bool) -> (u32, u32) {
        let (x, y) = crate::map_normalized_coords(width, height, self.nx, self.ny, landscape);
        if self.dx == 0.0 && self.dy == 0.0 {
            return (x, y);
        }
        let (w, h) = if landscape {
            (width.max(height), width.min(height))
        } else {
            (width.min(height), width.max(height))
        };
        let x = (x as f32 + self.dx * w as f32).round().clamp(0.0, w.saturating_sub(1) as f32);
        let y = (y as f32 + self.dy * w as f32).round().clamp(0.0, h.saturating_sub(1) as f32);
        (x as u32, y as u32)
    }
}

/// What a game key does to the phone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touch {
    Tap(Spot),
    Down(Spot),
    Move(Spot),
    Up(Spot),
    Swipe { from: Spot, to: Spot, ms: u32 },
}

/// Who holds the finger down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Key(u16),
    Pad(usize),
}

#[derive(Debug, Clone)]
struct Finger<C> {
    owner: Owner,
    at: Spot,
    ctx: C,
}

/// What a key press does, found from the key sets.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Tap(Spot),
    Hold(Spot),
    Swipe { from: Spot, to: Spot, ms: u32 },
    Turbo { at: Spot, every: Duration },
    Pad(usize),
}

/// Where a direction pad's finger goes for the keys held: its centre moved `radius` toward
/// them (diagonals as far as straight lines; opposite keys cancel out).
pub fn pad_offset(radius: f32, up: bool, left: bool, down: bool, right: bool) -> (f32, f32) {
    let x = f32::from(u8::from(right)) - f32::from(u8::from(left));
    let y = f32::from(u8::from(down)) - f32::from(u8::from(up));
    let scale = if x != 0.0 && y != 0.0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
    (x * radius * scale, y * radius * scale)
}

/// Turns game key presses into [`Touch`]es for one finger. `C` is what the caller needs to
/// send them (which phones, which way round); each touch comes back with the `C` of the
/// press it belongs to, so a release reaches the phones the press went to.
#[derive(Debug)]
pub struct KeyPlayer<C> {
    binds: Vec<KeyBind>,
    gestures: Vec<Gesture>,
    held: HashMap<u16, C>,
    finger: Option<Finger<C>>,
    /// Turbo keys held: key, spot, interval, next tap.
    turbos: Vec<(u16, Spot, Duration, Instant)>,
}

impl<C> Default for KeyPlayer<C> {
    fn default() -> Self {
        Self {
            binds: Vec::new(),
            gestures: Vec::new(),
            held: HashMap::new(),
            finger: None,
            turbos: Vec::new(),
        }
    }
}

impl<C: Clone> KeyPlayer<C> {
    /// Uses `profile`'s keys from now on. Lifts the finger and forgets keys held.
    pub fn set_keys(&mut self, profile: &KeyProfile) -> Vec<(Touch, C)> {
        let out = self.release_all();
        self.binds = profile.binds.clone();
        self.gestures = profile.gestures.clone();
        out
    }

    /// Lifts the finger and forgets every key held.
    pub fn release_all(&mut self) -> Vec<(Touch, C)> {
        let mut out = Vec::new();
        self.lift(&mut out);
        self.held.clear();
        self.turbos.clear();
        out
    }

    /// True when `vk` is a game key in the current set.
    pub fn handles(&self, vk: u16) -> bool {
        self.action(vk).is_some()
    }

    /// The first entry that uses `vk`: tap and hold keys, then swipe and turbo keys, then pads.
    fn action(&self, vk: u16) -> Option<Action> {
        if vk == 0 {
            return None;
        }
        if let Some(b) = self.binds.iter().find(|b| b.vk == vk) {
            let at = Spot::at(b.nx, b.ny);
            return Some(if b.hold { Action::Hold(at) } else { Action::Tap(at) });
        }
        for g in &self.gestures {
            let at = Spot::at(g.nx, g.ny);
            match g.kind {
                GestureKind::Swipe { to_nx, to_ny, ms } if g.vk == vk => {
                    return Some(Action::Swipe {
                        from: at,
                        to: Spot::at(to_nx, to_ny),
                        ms: ms.clamp(1, 10_000),
                    })
                }
                GestureKind::Turbo { every_ms } if g.vk == vk => {
                    let every = Duration::from_millis(u64::from(every_ms.max(MIN_TURBO_MS)));
                    return Some(Action::Turbo { at, every });
                }
                _ => {}
            }
        }
        self.gestures
            .iter()
            .position(|g| matches!(g.kind, GestureKind::Pad { keys, .. } if keys.vks().contains(&vk)))
            .map(Action::Pad)
    }

    /// Where pad `i`'s finger goes for the keys held now, or `None` when none of its keys are.
    fn pad_spot(&self, i: usize) -> Option<Spot> {
        let g = self.gestures.get(i)?;
        let GestureKind::Pad { keys, radius } = g.kind else {
            return None;
        };
        let [u, l, d, r] = keys.vks().map(|vk| self.held.contains_key(&vk) && self.action(vk) == Some(Action::Pad(i)));
        if !(u || l || d || r) {
            return None;
        }
        let (dx, dy) = pad_offset(radius, u, l, d, r);
        Some(Spot { nx: g.nx, ny: g.ny, dx, dy })
    }

    fn lift(&mut self, out: &mut Vec<(Touch, C)>) {
        if let Some(f) = self.finger.take() {
            out.push((Touch::Up(f.at), f.ctx));
        }
    }

    /// A key went down. `None` when it isn't a game key (let it through); otherwise the
    /// touches to send (none for the key's auto-repeat).
    pub fn key_down(&mut self, vk: u16, ctx: C, now: Instant) -> Option<Vec<(Touch, C)>> {
        let action = self.action(vk)?;
        if self.held.contains_key(&vk) {
            return Some(Vec::new());
        }
        self.held.insert(vk, ctx.clone());
        let mut out = Vec::new();
        match action {
            Action::Tap(at) => {
                self.lift(&mut out);
                out.push((Touch::Tap(at), ctx));
            }
            Action::Hold(at) => {
                self.lift(&mut out);
                out.push((Touch::Down(at), ctx.clone()));
                self.finger = Some(Finger { owner: Owner::Key(vk), at, ctx });
            }
            Action::Swipe { from, to, ms } => {
                self.lift(&mut out);
                out.push((Touch::Swipe { from, to, ms }, ctx));
            }
            Action::Turbo { at, every } => {
                self.lift(&mut out);
                out.push((Touch::Tap(at), ctx));
                self.turbos.push((vk, at, every, now + every));
            }
            Action::Pad(i) => {
                let Some(to) = self.pad_spot(i) else {
                    return Some(out);
                };
                match &mut self.finger {
                    Some(f) if f.owner == Owner::Pad(i) => {
                        if f.at != to {
                            f.at = to;
                            out.push((Touch::Move(to), f.ctx.clone()));
                        }
                    }
                    _ => {
                        self.lift(&mut out);
                        let centre = Spot { dx: 0.0, dy: 0.0, ..to };
                        out.push((Touch::Down(centre), ctx.clone()));
                        if to != centre {
                            out.push((Touch::Move(to), ctx.clone()));
                        }
                        self.finger = Some(Finger { owner: Owner::Pad(i), at: to, ctx });
                    }
                }
            }
        }
        Some(out)
    }

    /// A key came up. `None` when it wasn't pressed as a game key (let it through).
    pub fn key_up(&mut self, vk: u16) -> Option<Vec<(Touch, C)>> {
        self.held.remove(&vk)?;
        self.turbos.retain(|t| t.0 != vk);
        let mut out = Vec::new();
        let Some(owner) = self.finger.as_ref().map(|f| f.owner) else {
            return Some(out);
        };
        match owner {
            Owner::Key(k) if k == vk => self.lift(&mut out),
            Owner::Pad(i) if self.action(vk) == Some(Action::Pad(i)) => match self.pad_spot(i) {
                None => self.lift(&mut out),
                Some(to) => {
                    if let Some(f) = &mut self.finger {
                        if f.at != to {
                            f.at = to;
                            out.push((Touch::Move(to), f.ctx.clone()));
                        }
                    }
                }
            },
            _ => {}
        }
        Some(out)
    }

    /// Turbo taps that are due by `now`. A late tap is not made up for: the next one is
    /// a full interval after it.
    pub fn tick(&mut self, now: Instant) -> Vec<(Touch, C)> {
        let mut out = Vec::new();
        for n in 0..self.turbos.len() {
            let (vk, at, every, next) = self.turbos[n];
            if next > now {
                continue;
            }
            let Some(ctx) = self.held.get(&vk).cloned() else {
                continue;
            };
            self.lift(&mut out);
            out.push((Touch::Tap(at), ctx));
            let mut due = next + every;
            if due <= now {
                due = now + every;
            }
            self.turbos[n].3 = due;
        }
        out
    }

    /// When the next turbo tap is due, if a turbo key is held.
    pub fn next_due(&self) -> Option<Instant> {
        self.turbos.iter().map(|t| t.3).min()
    }
}

const FILE_NAME: &str = "keymaps.json";

/// Loads key profiles; a missing file gives one empty profile. A file that can't be read
/// is moved aside (see [`crate::read_data_file`]) so the next save can't overwrite the
/// key sets in it, and one empty profile is used, with a warning.
pub fn load_keymaps() -> KeyMaps {
    load_keymaps_in(&crate::app_data_dir())
}

pub fn load_keymaps_in(dir: &Path) -> KeyMaps {
    let mut maps = match crate::read_data_file::<KeyMaps>(
        &dir.join(FILE_NAME),
        "Game keys",
        "an empty key set is in use",
    ) {
        crate::DataFile::Loaded(maps) => maps,
        crate::DataFile::Missing | crate::DataFile::SetAside { .. } => KeyMaps::default(),
    };
    maps.ensure_profile();
    maps
}

pub fn save_keymaps(maps: &KeyMaps) -> Result<(), String> {
    save_keymaps_in(&crate::app_data_dir(), maps)
}

pub fn save_keymaps_in(dir: &Path, maps: &KeyMaps) -> Result<(), String> {
    let json = serde_json::to_string_pretty(maps).map_err(|e| e.to_string())?;
    let path = dir.join(FILE_NAME);
    crate::check_before_overwrite::<KeyMaps>(&path, "Game keys")?;
    crate::atomic_write(&path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data_warnings_snapshot, set_aside_data_files_in_for_tests as set_aside_in};
    use std::fs;

    fn bind(vk: u16, nx: f32) -> KeyBind {
        KeyBind {
            vk,
            label: format!("K{vk}"),
            nx,
            ny: 0.5,
            hold: false,
            landscape: false,
        }
    }

    #[test]
    fn a_key_has_one_spot_per_profile() {
        let mut m = KeyMaps::default();
        m.set_bind(bind(0x57, 0.2));
        m.set_bind(bind(0x41, 0.3));
        m.set_bind(bind(0x57, 0.9));
        assert_eq!(m.active_binds().len(), 2);
        assert_eq!(m.active_binds()[0].nx, 0.9);
    }

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mirrorpilot-keymap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saves_and_loads() {
        let dir = test_dir("io");
        assert_eq!(load_keymaps_in(&dir), KeyMaps::default());
        let mut m = KeyMaps::default();
        m.set_bind(KeyBind { hold: true, ..bind(0x20, 0.1) });
        m.profiles.push(KeyProfile::new("Racing"));
        m.profiles[1].add(KeyKind::Pad, 0.2, 0.7, None, true);
        m.profiles[1].add(KeyKind::Swipe, 0.5, 0.5, Some((0.5, 0.1)), true);
        m.profiles[1].add(KeyKind::Turbo, 0.9, 0.8, None, true);
        m.active = 1;
        save_keymaps_in(&dir, &m).unwrap();
        assert_eq!(load_keymaps_in(&dir), m);
        // An out-of-range selection is pulled back to the last profile.
        fs::write(dir.join(FILE_NAME), r#"{"active":7,"profiles":[{"name":"A"}]}"#).unwrap();
        assert_eq!(load_keymaps_in(&dir).active, 0);
        assert!(set_aside_in(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_keymaps_are_set_aside_not_overwritten() {
        let dir = test_dir("bad");
        let bad = r#"{"active":0,"profiles":[{"name":"Mine","binds":[{"vk":"oops"}]}]}"#;
        fs::write(dir.join(FILE_NAME), bad).unwrap();
        assert_eq!(load_keymaps_in(&dir), KeyMaps::default());
        let kept = set_aside_in(&dir);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(kept[0].starts_with("keymaps.json.unreadable-"), "{kept:?}");
        assert_eq!(fs::read_to_string(dir.join(&kept[0])).unwrap(), bad);
        assert!(
            data_warnings_snapshot().iter().any(|w| w.kept_as.as_deref() == Some(kept[0].as_str())
                && w.message.contains("Game keys file keymaps.json")),
            "a warning names the kept file"
        );
        // Saving now writes a fresh file and leaves the kept one alone.
        save_keymaps_in(&dir, &KeyMaps::default()).unwrap();
        assert_eq!(set_aside_in(&dir), kept);
        assert_eq!(fs::read_to_string(dir.join(&kept[0])).unwrap(), bad);

        // A file that turns bad after loading is moved aside before a save replaces it.
        fs::write(dir.join(FILE_NAME), "{not json").unwrap();
        save_keymaps_in(&dir, &KeyMaps::default()).unwrap();
        assert_eq!(set_aside_in(&dir).len(), 2);
        assert_eq!(load_keymaps_in(&dir), KeyMaps::default());
        let _ = fs::remove_dir_all(&dir);
    }

    /// keymaps.json as MirrorPilot 0.8.0 writes it.
    const V080_KEYMAPS: &str = r#"{
  "active": 0,
  "profiles": [
    {
      "name": "Game 1",
      "binds": [
        { "vk": 87, "label": "W", "nx": 0.2, "ny": 0.7, "hold": true, "landscape": true },
        { "vk": 32, "label": "Space", "nx": 0.85, "ny": 0.75, "hold": false, "landscape": true }
      ]
    }
  ]
}"#;

    /// What 0.8.0's types read (they don't know `gestures`), to check it still reads ours.
    #[derive(Deserialize)]
    struct V080Maps {
        #[allow(dead_code)]
        active: usize,
        profiles: Vec<V080Profile>,
    }
    #[derive(Deserialize)]
    struct V080Profile {
        #[allow(dead_code)]
        name: String,
        #[serde(default)]
        binds: Vec<KeyBind>,
    }

    #[test]
    fn reads_080_files_and_080_reads_ours() {
        let m: KeyMaps = serde_json::from_str(V080_KEYMAPS).unwrap();
        assert_eq!(m.profiles[0].binds.len(), 2);
        assert!(m.profiles[0].gestures.is_empty());
        // Without new kinds the file is written exactly as 0.8 wrote it.
        let again: serde_json::Value = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(again, serde_json::from_str::<serde_json::Value>(V080_KEYMAPS).unwrap());

        let mut m = m;
        m.profiles[0].add(KeyKind::Turbo, 0.9, 0.9, None, true);
        let json = serde_json::to_string(&m).unwrap();
        assert!(json.contains(r#""kind":"turbo""#), "{json}");
        let old: V080Maps = serde_json::from_str(&json).unwrap();
        assert_eq!(old.profiles[0].binds, m.profiles[0].binds);
    }

    #[test]
    fn gesture_defaults_fill_in() {
        let g: Gesture = serde_json::from_str(r#"{"vk":70,"label":"F","nx":0.5,"ny":0.5,"kind":"turbo"}"#).unwrap();
        assert_eq!(g.kind, GestureKind::Turbo { every_ms: DEFAULT_TURBO_MS });
        let g: Gesture = serde_json::from_str(r#"{"nx":0.5,"ny":0.5,"kind":"pad"}"#).unwrap();
        assert_eq!(g.kind, GestureKind::Pad { keys: PadKeys::Wasd, radius: DEFAULT_PAD_RADIUS });
        assert_eq!(g.vks(), vec![0x57, 0x41, 0x53, 0x44]);
        let g: Gesture = serde_json::from_str(r#"{"vk":69,"nx":0.1,"ny":0.2,"kind":"swipe","to_nx":0.3,"to_ny":0.4}"#).unwrap();
        assert_eq!(g.kind, GestureKind::Swipe { to_nx: 0.3, to_ny: 0.4, ms: DEFAULT_SWIPE_MS });
    }

    #[test]
    fn changing_kind_keeps_spot_and_key() {
        let mut p = KeyProfile::new("t");
        let r = p.add(KeyKind::Tap, 0.3, 0.4, None, false);
        p.set_key(r, 0x46, "F".into());
        let r = p.set_kind(r, KeyKind::Hold);
        assert_eq!(r, KeyRef::Bind(0));
        assert!(p.binds[0].hold);
        let r = p.set_kind(r, KeyKind::Turbo);
        assert_eq!(r, KeyRef::Gesture(0));
        assert!(p.binds.is_empty());
        assert_eq!((p.gestures[0].vk, p.gestures[0].nx, p.gestures[0].ny), (0x46, 0.3, 0.4));
        let r = p.set_kind(r, KeyKind::Swipe);
        assert_eq!(r, KeyRef::Gesture(0));
        assert_eq!(p.gestures[0].vk, 0x46);
        let r = p.set_kind(r, KeyKind::Pad);
        assert_eq!(p.vks_of(r), PadKeys::Wasd.vks().to_vec());
        // A second pad takes the arrow keys.
        let r2 = p.add(KeyKind::Pad, 0.8, 0.8, None, false);
        assert_eq!(p.vks_of(r2), PadKeys::Arrows.vks().to_vec());
        let r = p.set_kind(r, KeyKind::Tap);
        assert_eq!(r, KeyRef::Bind(0));
        assert_eq!((p.binds[0].vk, p.binds[0].nx), (0, 0.3));
        assert_eq!(p.gestures.len(), 1);
    }

    #[test]
    fn clashes_are_found() {
        let mut p = KeyProfile::new("t");
        let pad = p.add(KeyKind::Pad, 0.2, 0.7, None, false);
        let a = p.add(KeyKind::Tap, 0.1, 0.1, None, false);
        p.set_key(a, 0x57, "W".into());
        let b = p.add(KeyKind::Tap, 0.5, 0.5, None, false);
        assert_eq!(p.clashes(pad), vec![a]);
        assert_eq!(p.clashes(a), vec![pad]);
        assert!(p.clashes(b).is_empty(), "no key yet clashes with nothing");
    }

    #[test]
    fn new_pad_avoids_keys_in_use() {
        let mut p = KeyProfile::new("t");
        let pad = p.add(KeyKind::Pad, 0.2, 0.7, None, false);
        assert_eq!(p.vks_of(pad), PadKeys::Wasd.vks().to_vec(), "WASD when free");
        let mut q = KeyProfile::new("t");
        let a = q.add(KeyKind::Hold, 0.1, 0.8, None, false);
        q.set_key(a, 0x41, "A".into());
        let pad = q.add(KeyKind::Pad, 0.2, 0.7, None, false);
        assert_eq!(q.vks_of(pad), PadKeys::Arrows.vks().to_vec(), "arrows when A is taken");
        assert!(q.clashes(pad).is_empty());
    }

    #[test]
    fn pad_offsets() {
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5;
        assert!(near(pad_offset(0.1, true, false, false, false), (0.0, -0.1)));
        assert!(near(pad_offset(0.1, false, false, false, true), (0.1, 0.0)));
        let d = 0.1 * std::f32::consts::FRAC_1_SQRT_2;
        assert!(near(pad_offset(0.1, true, true, false, false), (-d, -d)));
        assert!(near(pad_offset(0.1, false, false, true, true), (d, d)));
        assert!(near(pad_offset(0.1, true, false, true, false), (0.0, 0.0)), "opposites cancel");
        assert!(near(pad_offset(0.1, true, true, true, false), (-0.1, 0.0)));
    }

    #[test]
    fn spot_to_pixels() {
        // 1080x2400 phone upright: a pad push of 0.1 picture widths is 108 px either way.
        let s = Spot { nx: 0.5, ny: 0.5, dx: 0.1, dy: -0.1 };
        assert_eq!(s.to_px(1080, 2400, false), (648, 1092));
        assert_eq!(Spot::at(0.5, 0.5).to_px(1080, 2400, true), (1200, 540));
        // Pushed past the edge: kept on the screen.
        let s = Spot { nx: 0.95, ny: 0.0, dx: 0.2, dy: -0.2 };
        assert_eq!(s.to_px(1080, 2400, false), (1079, 0));
    }

    fn profile_with_all() -> KeyProfile {
        let mut p = KeyProfile::new("t");
        let tap = p.add(KeyKind::Tap, 0.9, 0.9, None, false);
        p.set_key(tap, 0x20, "Space".into());
        let hold = p.add(KeyKind::Hold, 0.8, 0.8, None, false);
        p.set_key(hold, 0x51, "Q".into());
        p.add(KeyKind::Pad, 0.25, 0.75, None, false);
        let sw = p.add(KeyKind::Swipe, 0.5, 0.6, Some((0.5, 0.2)), false);
        p.set_key(sw, 0x45, "E".into());
        let tb = p.add(KeyKind::Turbo, 0.7, 0.7, None, false);
        p.set_key(tb, 0x46, "F".into());
        p
    }

    const W: u16 = 0x57;
    const A: u16 = 0x41;
    const D: u16 = 0x44;

    fn touches(out: Option<Vec<(Touch, u8)>>) -> Vec<Touch> {
        out.expect("a game key").into_iter().map(|(t, _)| t).collect()
    }

    #[test]
    fn pad_puts_a_finger_down_moves_it_and_lifts_it() {
        let mut k: KeyPlayer<u8> = KeyPlayer::default();
        k.set_keys(&profile_with_all());
        let now = Instant::now();
        let r = DEFAULT_PAD_RADIUS;
        let c = Spot::at(0.25, 0.75);
        let at = |dx, dy| Spot { dx, dy, ..c };
        assert_eq!(touches(k.key_down(W, 1, now)), vec![Touch::Down(c), Touch::Move(at(0.0, -r))]);
        assert_eq!(touches(k.key_down(W, 1, now)), vec![], "auto-repeat does nothing");
        let d = r * std::f32::consts::FRAC_1_SQRT_2;
        assert_eq!(touches(k.key_down(D, 1, now)), vec![Touch::Move(at(d, -d))]);
        assert_eq!(touches(k.key_up(W)), vec![Touch::Move(at(r, 0.0))]);
        assert_eq!(touches(k.key_down(A, 1, now)), vec![Touch::Move(at(0.0, 0.0))], "left + right cancel");
        assert_eq!(touches(k.key_up(D)), vec![Touch::Move(at(-r, 0.0))]);
        assert_eq!(touches(k.key_up(A)), vec![Touch::Up(at(-r, 0.0))]);
        assert_eq!(k.key_up(A), None, "already up: not ours any more");
        assert_eq!(k.key_down(0x5A, 1, now), None, "Z is not a game key");
    }

    #[test]
    fn another_key_takes_the_finger() {
        let mut k: KeyPlayer<u8> = KeyPlayer::default();
        k.set_keys(&profile_with_all());
        let now = Instant::now();
        let r = DEFAULT_PAD_RADIUS;
        let c = Spot::at(0.25, 0.75);
        let pad_up = Spot { dx: 0.0, dy: -r, ..c };
        k.key_down(W, 1, now);
        // Space taps: the pad's finger is lifted first (one finger).
        assert_eq!(touches(k.key_down(0x20, 2, now)), vec![Touch::Up(pad_up), Touch::Tap(Spot::at(0.9, 0.9))]);
        // The pad takes the finger back when its keys change.
        let d = r * std::f32::consts::FRAC_1_SQRT_2;
        let diag = Spot { dx: d, dy: -d, ..c };
        assert_eq!(touches(k.key_down(D, 1, now)), vec![Touch::Down(c), Touch::Move(diag)]);
        // A hold key takes it; releasing the pad keys then sends nothing.
        let q = Spot::at(0.8, 0.8);
        assert_eq!(touches(k.key_down(0x51, 3, now)), vec![Touch::Up(diag), Touch::Down(q)]);
        assert_eq!(touches(k.key_up(W)), vec![]);
        assert_eq!(touches(k.key_up(D)), vec![]);
        // A swipe lifts the hold key's finger.
        let swipe = Touch::Swipe { from: Spot::at(0.5, 0.6), to: Spot::at(0.5, 0.2), ms: DEFAULT_SWIPE_MS };
        assert_eq!(touches(k.key_down(0x45, 4, now)), vec![Touch::Up(q), swipe]);
        assert_eq!(touches(k.key_up(0x51)), vec![]);
        assert_eq!(touches(k.key_up(0x45)), vec![]);
    }

    #[test]
    fn release_reaches_the_phones_of_the_press() {
        let mut k: KeyPlayer<u8> = KeyPlayer::default();
        k.set_keys(&profile_with_all());
        let now = Instant::now();
        k.key_down(0x51, 7, now);
        assert_eq!(k.key_up(0x51).unwrap(), vec![(Touch::Up(Spot::at(0.8, 0.8)), 7)]);
        k.key_down(W, 8, now);
        k.key_down(A, 9, now);
        let out = k.key_up(W).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1, 8, "moves go where the pad's finger went down");
        // Switching key sets lifts the finger.
        let lifted = k.set_keys(&KeyProfile::new("empty"));
        assert!(matches!(lifted.as_slice(), [(Touch::Up(_), 8)]));
        assert_eq!(k.key_up(A), None);
    }

    #[test]
    fn turbo_taps_while_held() {
        let mut k: KeyPlayer<u8> = KeyPlayer::default();
        let mut p = profile_with_all();
        if let GestureKind::Turbo { every_ms } = &mut p.gestures[2].kind {
            *every_ms = 10; // below the minimum: 50 ms is used
        }
        k.set_keys(&p);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let f = Spot::at(0.7, 0.7);
        assert_eq!(touches(k.key_down(0x46, 1, t0)), vec![Touch::Tap(f)]);
        assert_eq!(k.next_due(), Some(ms(50)));
        assert!(k.tick(ms(49)).is_empty());
        assert_eq!(k.tick(ms(50)), vec![(Touch::Tap(f), 1)]);
        assert_eq!(k.next_due(), Some(ms(100)));
        // Late by more than an interval: one tap, then a full interval.
        assert_eq!(k.tick(ms(230)), vec![(Touch::Tap(f), 1)]);
        assert_eq!(k.next_due(), Some(ms(280)));
        // Holding the pad meanwhile: each turbo tap lifts the pad's finger.
        k.key_down(W, 1, ms(240));
        let out: Vec<Touch> = k.tick(ms(280)).into_iter().map(|t| t.0).collect();
        assert!(matches!(out.as_slice(), [Touch::Up(_), Touch::Tap(_)]), "{out:?}");
        assert_eq!(touches(k.key_up(0x46)), vec![]);
        assert_eq!(k.next_due(), None);
        assert!(k.tick(ms(1000)).is_empty());
    }

    #[test]
    fn first_entry_for_a_key_wins() {
        let mut p = profile_with_all();
        let extra = p.add(KeyKind::Tap, 0.1, 0.1, None, false);
        p.set_key(extra, W, "W".into());
        let mut k: KeyPlayer<u8> = KeyPlayer::default();
        k.set_keys(&p);
        let now = Instant::now();
        // W is a tap key now; the pad still answers to A, S, D.
        assert_eq!(touches(k.key_down(W, 1, now)), vec![Touch::Tap(Spot::at(0.1, 0.1))]);
        let out = touches(k.key_down(D, 1, now));
        assert_eq!(out[0], Touch::Down(Spot::at(0.25, 0.75)));
        assert!(!k.handles(0), "keys not chosen yet never play");
    }
}

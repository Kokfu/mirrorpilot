//! Real-time multi-device Sync Control via Windows low-level mouse & keyboard hooks.
//!
//! Architecture designed for smooth, reliable control across mixed phone models & screen sizes:
//! - Mouse release coordinates are clamped to the source window client rect so fast swipes that
//!   cross the edge of a `scrcpy` window NEVER collapse into accidental taps.
//! - Each target device runs on its own dedicated serial worker thread with a persistent
//!   `adb -s <serial> shell` pipe synchronized via an end-of-command sentinel (`echo __OK__`),
//!   eliminating overlapping `input` processes that corrupt swipes into taps or dropped scrolls.
//! - Rapid mouse-wheel ticks are coalesced into a single clean, smooth scroll gesture per device.

pub use imp::shutdown;

/// Where the point (`x`, `y`) inside a `cw`×`ch` mirror window falls on the phone's picture,
/// as `(nx, ny)` fractions of the picture. scrcpy keeps the phone's shape and centres the
/// picture, with black bars filling the rest when the window has another shape. `phone` is
/// the phone's screen size in pixels, either way round (the window's shape says whether it
/// is turned sideways, as the hooks' `landscape` does); without it the whole window counts
/// as the picture. A point on a bar or outside the window gives `None`, unless `clamp` is
/// set: then it is pulled to the nearest edge of the picture.
#[cfg_attr(not(windows), allow(dead_code))]
fn picture_point(
    cw: i32,
    ch: i32,
    phone: Option<(u32, u32)>,
    x: i32,
    y: i32,
    clamp: bool,
) -> Option<(f32, f32)> {
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let (cw_f, ch_f) = (cw as f32, ch as f32);
    let (mut left, mut top, mut w, mut h) = (0.0, 0.0, cw_f, ch_f);
    if let Some((a, b)) = phone.filter(|&(a, b)| a > 0 && b > 0) {
        let (long, short) = (a.max(b) as f32, a.min(b) as f32);
        let (pw, ph) = if cw > ch { (long, short) } else { (short, long) };
        let scale = (cw_f / pw).min(ch_f / ph);
        w = (pw * scale).min(cw_f);
        h = (ph * scale).min(ch_f);
        left = (cw_f - w) / 2.0;
        top = (ch_f - h) / 2.0;
    }
    let (px, py) = (x as f32 - left, y as f32 - top);
    // One pixel of slack: scrcpy rounds the picture to whole pixels.
    if !clamp && (px < -1.0 || py < -1.0 || px > w + 1.0 || py > h + 1.0) {
        return None;
    }
    Some(((px / w).clamp(0.0, 1.0), (py / h).clamp(0.0, 1.0)))
}

#[cfg(test)]
mod picture_point_tests {
    use super::picture_point;

    fn near(a: Option<(f32, f32)>, b: (f32, f32)) -> bool {
        a.is_some_and(|(x, y)| (x - b.0).abs() < 0.01 && (y - b.1).abs() < 0.01)
    }

    #[test]
    fn whole_window_without_phone_size() {
        assert!(near(picture_point(500, 1000, None, 250, 500, false), (0.5, 0.5)));
        assert!(near(picture_point(500, 1000, None, 0, 1000, false), (0.0, 1.0)));
        assert_eq!(picture_point(500, 1000, None, -5, 500, false), None);
        assert_eq!(picture_point(0, 1000, None, 0, 0, true), None);
    }

    #[test]
    fn exact_fit_matches_whole_window() {
        assert!(near(picture_point(540, 1200, Some((1080, 2400)), 135, 900, false), (0.25, 0.75)));
    }

    #[test]
    fn bars_left_and_right() {
        // A phone standing up in a square window: the picture is 450 wide, 275 from the left.
        let phone = Some((1080, 2400));
        assert!(near(picture_point(1000, 1000, phone, 500, 500, false), (0.5, 0.5)));
        assert!(near(picture_point(1000, 1000, phone, 275, 0, false), (0.0, 0.0)));
        assert!(near(picture_point(1000, 1000, phone, 725, 1000, false), (1.0, 1.0)));
        assert!(near(picture_point(1000, 1000, phone, 387, 250, false), (0.249, 0.25)));
        assert_eq!(picture_point(1000, 1000, phone, 100, 500, false), None);
        assert_eq!(picture_point(1000, 1000, phone, 900, 500, false), None);
        assert!(near(picture_point(1000, 1000, phone, 100, 500, true), (0.0, 0.5)));
        assert!(near(picture_point(1000, 1000, phone, 1200, 500, true), (1.0, 0.5)));
    }

    #[test]
    fn bars_top_and_bottom() {
        // Turned sideways in a 1000x900 window: the picture is 1000x450, 225 from the top.
        let phone = Some((1080, 2400));
        assert!(near(picture_point(1000, 900, phone, 500, 450, false), (0.5, 0.5)));
        assert!(near(picture_point(1000, 900, phone, 500, 225, false), (0.5, 0.0)));
        assert!(near(picture_point(1000, 900, phone, 250, 675, false), (0.25, 1.0)));
        assert_eq!(picture_point(1000, 900, phone, 500, 100, false), None);
        assert_eq!(picture_point(1000, 900, phone, 500, 800, false), None);
        assert!(near(picture_point(1000, 900, phone, 500, 100, true), (0.5, 0.0)));
        assert!(near(picture_point(1000, 900, phone, 500, -50, true), (0.5, 0.0)));
        // Standing up in a tall window: bars above and below.
        assert!(near(picture_point(600, 2000, Some((2400, 1080)), 300, 1000, false), (0.5, 0.5)));
        assert_eq!(picture_point(600, 2000, Some((2400, 1080)), 300, 200, false), None);
    }
}

#[cfg(windows)]
mod imp {
    use crate::automation::AutomationStep;
    use crate::keymap::{KeyBind, KeyPlayer, KeyProfile, Touch};
    use crate::{escape_adb_input_text, find_adb, map_normalized_coords, new_hidden_command};
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::process::{Child, ChildStdin, ChildStdout, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU,
        VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetAncestor, GetClientRect, GetForegroundWindow, GetGUIThreadInfo, GetMessageW,
        GetWindowThreadProcessId, GA_ROOT, GUITHREADINFO,
        PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WindowFromPoint, HHOOK,
        KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONUP,
        WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    const SENTINEL: &str = "__ADB_MIRROR_SYNC_DONE__";
    /// Ends `monkey` on the phone. Its process is named only `com.android.commands.monkey`
    /// (no arguments), and the anchored pattern keeps `pkill` from matching the shell
    /// running it.
    const STOP_MONKEY: &str = "pkill -f '^com[.]android[.]commands[.]monkey' 2>/dev/null; true";

    #[derive(Debug, Clone)]
    pub struct SyncTarget {
        pub serial: String,
        pub pid: u32,
        /// The size of what the mirror shows (its second screen's, if it shows one).
        pub width: u32,
        pub height: u32,
        /// The second screen the mirror shows (Android's display number), if any: input
        /// goes there with `input -d`, as `monkey --port` can't pick a display.
        pub display: Option<u32>,
    }

    #[derive(Debug, Clone)]
    enum SyncEvent {
        Tap {
            source_serial: String,
            nx: f32,
            ny: f32,
            landscape: bool,
        },
        Swipe {
            source_serial: String,
            nx1: f32,
            ny1: f32,
            nx2: f32,
            ny2: f32,
            duration_ms: u32,
            landscape: bool,
        },
        Wheel {
            source_serial: String,
            /// +1 = scroll up (finger moves down), -1 = scroll down (finger moves up)
            dir: i32,
            landscape: bool,
        },
        Key {
            source_serial: String,
            keycode: String,
        },
        Text {
            source_serial: String,
            text: String,
        },
    }

    #[derive(Debug, Clone)]
    enum DeviceJob {
        Tap {
            width: u32,
            height: u32,
            nx: f32,
            ny: f32,
            landscape: bool,
        },
        Swipe {
            width: u32,
            height: u32,
            nx1: f32,
            ny1: f32,
            nx2: f32,
            ny2: f32,
            duration_ms: u32,
            landscape: bool,
        },
        Wheel {
            width: u32,
            height: u32,
            dir: i32,
            landscape: bool,
        },
        Key(String),
        Text(String),
        /// A tap at a spot in phone pixels (screen as it's turned now), for automations.
        TapPx { x: u32, y: u32 },
        /// A game key: a tap, a swipe, or a finger going down, moving or lifting.
        Touch {
            width: u32,
            height: u32,
            landscape: bool,
            touch: Touch,
        },
    }

    /// Choosing a spot and key for a new game key.
    #[derive(Debug, Clone)]
    enum Pick {
        Idle,
        WaitClick,
        WaitKey { nx: f32, ny: f32, landscape: bool },
        Done(KeyBind),
    }

    /// Where a game key press goes: the phones and which way round the window was. Kept with
    /// the key while it is held, so its release reaches the same phones even if another
    /// window came to the front meanwhile.
    #[derive(Clone)]
    struct KeyCtx {
        targets: Vec<SyncTarget>,
        landscape: bool,
    }

    struct DragState {
        source_serial: String,
        hwnd: isize,
        start_nx: f32,
        start_ny: f32,
        landscape: bool,
        started_at: Instant,
    }

    struct RecorderState {
        steps: Vec<AutomationStep>,
        last_action: Option<Instant>,
    }

    struct GlobalSyncState {
        targets: Mutex<Vec<SyncTarget>>,
        sender: Mutex<Option<Sender<SyncEvent>>>,
        drag: Mutex<Option<DragState>>,
        recorder: Mutex<RecorderState>,
        enabled: AtomicBool,
        recording: AtomicBool,
        hook_thread_id: AtomicU32,
        synced_actions: AtomicU64,
        /// Every mirrored phone (Group Control's `targets` leaves some out); used by game keys.
        windows: Mutex<Vec<SyncTarget>>,
        game_keys_on: AtomicBool,
        /// The selected key set and the keys held now (one finger; see `keymap`).
        keys: Mutex<KeyPlayer<KeyCtx>>,
        /// A thread is making turbo taps.
        turbo_ticking: AtomicBool,
        picking: AtomicBool,
        pick: Mutex<Pick>,
        swallow_lbutton_up: AtomicBool,
        /// One input connection per phone and display, shared by Group Control and game
        /// keys (two `monkey --port` sessions on one phone would knock each other out; only
        /// the phone's own screen uses monkey).
        workers: Mutex<HashMap<WorkerKey, Sender<DeviceJob>>>,
    }

    /// A phone and the display its input goes to (`None`: Android's default).
    type WorkerKey = (String, Option<u32>);

    fn global_state() -> &'static GlobalSyncState {
        static STATE: OnceLock<GlobalSyncState> = OnceLock::new();
        STATE.get_or_init(|| GlobalSyncState {
            targets: Mutex::new(Vec::new()),
            sender: Mutex::new(None),
            drag: Mutex::new(None),
            recorder: Mutex::new(RecorderState {
                steps: Vec::new(),
                last_action: None,
            }),
            enabled: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            hook_thread_id: AtomicU32::new(0),
            synced_actions: AtomicU64::new(0),
            windows: Mutex::new(Vec::new()),
            game_keys_on: AtomicBool::new(false),
            keys: Mutex::new(KeyPlayer::default()),
            turbo_ticking: AtomicBool::new(false),
            picking: AtomicBool::new(false),
            pick: Mutex::new(Pick::Idle),
            swallow_lbutton_up: AtomicBool::new(false),
            workers: Mutex::new(HashMap::new()),
        })
    }

    /// Phones whose fast input (`monkey --port`) was already taken by another client.
    /// They use the slower `input` commands until MirrorPilot restarts.
    static FAST_INPUT_TAKEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// Messages for the user, shown by the app as notices.
    static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn fast_input_taken(serial: &str) -> bool {
        FAST_INPUT_TAKEN
            .lock()
            .map(|l| l.iter().any(|s| s == serial))
            .unwrap_or(false)
    }

    fn mark_fast_input_taken(serial: &str) {
        let Ok(mut list) = FAST_INPUT_TAKEN.lock() else {
            return;
        };
        if list.iter().any(|s| s == serial) {
            return;
        }
        list.push(serial.to_string());
        if let Ok(mut w) = WARNINGS.lock() {
            w.push(format!(
                "Another app on {serial} tried to use MirrorPilot's fast input. It was shut out, and this phone now uses the slower, safer input until you restart MirrorPilot. Check the phone for apps you don't recognise."
            ));
        }
    }

    fn hooks_should_run() -> bool {
        let s = global_state();
        s.enabled.load(Ordering::Relaxed)
            || s.recording.load(Ordering::Relaxed)
            || s.game_keys_on.load(Ordering::Relaxed)
            || s.picking.load(Ordering::Relaxed)
    }

    fn spawn_worker(serial: &str, display: Option<u32>) -> Sender<DeviceJob> {
        let (dtx, drx) = mpsc::channel::<DeviceJob>();
        let serial_clone = serial.to_string();
        thread::spawn(move || run_device_worker(serial_clone, display, drx));
        dtx
    }

    /// Queues `job` on the input worker for the phone's `display`, starting it on first use.
    fn send_job(serial: &str, display: Option<u32>, job: DeviceJob) {
        let Ok(mut workers) = global_state().workers.lock() else {
            return;
        };
        let key = (serial.to_string(), display);
        let tx = workers
            .entry(key.clone())
            .or_insert_with(|| spawn_worker(serial, display));
        if tx.send(job.clone()).is_err() {
            // The worker ended (its phone went away); start a fresh one next time.
            workers.remove(&key);
        }
    }

    /// Phones an automation step is using fast input on right now (once per [`FastInput`]).
    static HELD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// Fast taps for automation steps, through the same input connection Group Control and
    /// game keys use (one `monkey --port` session per phone). The connection starts when the
    /// hold is taken, so it is ready by the first tap, and stays while the hold lasts.
    pub struct FastInput {
        serial: String,
        display: Option<u32>,
    }

    impl FastInput {
        /// Holds the input for where `serial`'s actions go now (see `display`).
        pub fn hold(serial: &str) -> Self {
            let display = crate::display::target(serial)
                .ok()
                .and_then(|t| t.display_id());
            Self::hold_on(serial, display)
        }

        /// Holds the input for `display` (`None`: Android's default display).
        pub fn hold_on(serial: &str, display: Option<u32>) -> Self {
            if let Ok(mut h) = HELD.lock() {
                h.push(serial.to_string());
            }
            if let Ok(mut workers) = global_state().workers.lock() {
                workers
                    .entry((serial.to_string(), display))
                    .or_insert_with(|| spawn_worker(serial, display));
            }
            Self {
                serial: serial.to_string(),
                display,
            }
        }

        /// Queues a tap at (`x`, `y`) phone pixels; returns at once.
        pub fn tap(&self, x: u32, y: u32) {
            send_job(&self.serial, self.display, DeviceJob::TapPx { x, y });
        }
    }

    impl Drop for FastInput {
        fn drop(&mut self) {
            if let Ok(mut h) = HELD.lock() {
                if let Some(i) = h.iter().position(|s| *s == self.serial) {
                    h.remove(i);
                }
            }
            prune_workers();
        }
    }

    /// Ends input workers for phones that are no longer mirrored, or all of them when
    /// neither Group Control nor game keys need them. Phones an automation step holds
    /// with [`FastInput`] keep theirs.
    fn prune_workers() {
        let s = global_state();
        let keep_any = s.enabled.load(Ordering::Relaxed) || s.game_keys_on.load(Ordering::Relaxed);
        let mut live: Vec<String> = Vec::new();
        if let Ok(t) = s.targets.lock() {
            live.extend(t.iter().map(|t| t.serial.clone()));
        }
        if let Ok(w) = s.windows.lock() {
            live.extend(w.iter().map(|t| t.serial.clone()));
        }
        let held: Vec<String> = HELD.lock().map(|h| h.clone()).unwrap_or_default();
        if let Ok(mut workers) = s.workers.lock() {
            workers.retain(|(serial, _), _| held.contains(serial) || (keep_any && live.contains(serial)));
        }
    }

    fn record_event(ev: &SyncEvent) {
        let Ok(mut rec) = global_state().recorder.try_lock() else {
            return;
        };
        let now = Instant::now();
        let insert_wait = if let Some(prev) = rec.last_action {
            let gap = now.duration_since(prev).as_millis() as u64;
            if gap >= 350 {
                Some(((gap / 100) * 100).clamp(400, 5000))
            } else {
                None
            }
        } else {
            None
        };
        rec.last_action = Some(now);

        // Merge rapid consecutive characters into one clean TypeText block
        if let SyncEvent::Text { text, .. } = ev {
            if insert_wait.is_none() {
                if let Some(AutomationStep::TypeText { text: existing }) = rec.steps.last_mut() {
                    existing.push_str(text);
                    return;
                }
            }
        }

        // Skip adding wait between rapid wheel ticks of the same direction
        if let SyncEvent::Wheel { dir, .. } = ev {
            let expected_dir = if *dir > 0 { "down" } else { "up" };
            if insert_wait.is_none() {
                if let Some(AutomationStep::Scroll { direction }) = rec.steps.last() {
                    if direction == expected_dir {
                        return;
                    }
                }
            }
        }

        if let Some(ms) = insert_wait {
            rec.steps.push(AutomationStep::Wait { ms });
        }

        let step = match ev {
            SyncEvent::Tap { nx, ny, .. } => AutomationStep::TapPos {
                nx: (*nx * 1000.0).round() / 1000.0,
                ny: (*ny * 1000.0).round() / 1000.0,
            },
            SyncEvent::Swipe {
                nx1,
                ny1,
                nx2,
                ny2,
                duration_ms,
                ..
            } => AutomationStep::SwipePos {
                nx1: (*nx1 * 1000.0).round() / 1000.0,
                ny1: (*ny1 * 1000.0).round() / 1000.0,
                nx2: (*nx2 * 1000.0).round() / 1000.0,
                ny2: (*ny2 * 1000.0).round() / 1000.0,
                duration_ms: *duration_ms,
            },
            SyncEvent::Wheel { dir, .. } => AutomationStep::Scroll {
                direction: if *dir > 0 {
                    "down".to_string()
                } else {
                    "up".to_string()
                },
            },
            SyncEvent::Key { keycode, .. } => AutomationStep::PressKey {
                keycode: keycode
                    .strip_prefix("KEYCODE_")
                    .unwrap_or(keycode)
                    .to_string(),
            },
            SyncEvent::Text { text, .. } => AutomationStep::TypeText { text: text.clone() },
        };
        rec.steps.push(step);
    }

    fn hwnd_to_target(hwnd: HWND) -> Option<SyncTarget> {
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return None;
        }
        let guard = global_state().targets.try_lock().ok()?;
        guard.iter().find(|t| t.pid == pid).cloned()
    }

    /// Any mirrored phone's window (not only the ones in the Group Control group).
    fn hwnd_to_window(hwnd: HWND) -> Option<SyncTarget> {
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return None;
        }
        let s = global_state();
        let found = s
            .windows
            .try_lock()
            .ok()
            .and_then(|g| g.iter().find(|t| t.pid == pid).cloned());
        found.or_else(|| hwnd_to_target(hwnd))
    }

    /// The window typed keys go to: the one with keyboard focus inside the foreground window,
    /// so a phone shown in the all-phones window (a child window there) counts as itself.
    fn key_window() -> HWND {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return fg;
            }
            let thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            if GetGUIThreadInfo(thread, &mut info) != 0
                && !info.hwndFocus.is_null()
                && GetAncestor(info.hwndFocus, GA_ROOT) == fg
            {
                return info.hwndFocus;
            }
            fg
        }
    }

    /// True when the window's client area is wider than tall (phone turned sideways).
    fn is_landscape(hwnd: HWND) -> bool {
        unsafe {
            let mut rect: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect) != 0 && (rect.right - rect.left) > (rect.bottom - rect.top)
        }
    }

    /// Computes normalized `(nx, ny, landscape)` relative to the phone's picture inside the
    /// window's client rect (scrcpy's black bars are not part of it; see `picture_point`).
    /// When `allow_outside` is false (used on press), points outside the picture (such as the
    /// title bar or a black bar) return `None`. When `allow_outside` is true (used on drag
    /// release), points that crossed past the picture's edge clamp cleanly to `0.0..=1.0` so
    /// fast swipes never turn into taps.
    fn client_norm_coords(hwnd: HWND, screen_pt: POINT, allow_outside: bool) -> Option<(f32, f32, bool)> {
        unsafe {
            let mut rect: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut rect) == 0 {
                return None;
            }
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            if width <= 20 || height <= 20 {
                return None;
            }
            let mut top_left = POINT { x: 0, y: 0 };
            if ClientToScreen(hwnd, &mut top_left) == 0 {
                return None;
            }
            let local_x = screen_pt.x - top_left.x;
            let local_y = screen_pt.y - top_left.y;
            let phone = hwnd_to_window(hwnd).map(|t| (t.width, t.height));
            let (nx, ny) = super::picture_point(width, height, phone, local_x, local_y, allow_outside)?;
            Some((nx, ny, width > height))
        }
    }

    fn emit_event(ev: SyncEvent) {
        if global_state().recording.load(Ordering::Relaxed) {
            record_event(&ev);
        }
        if global_state().enabled.load(Ordering::Relaxed) {
            if let Ok(guard) = global_state().sender.try_lock() {
                if let Some(ref tx) = *guard {
                    let _ = tx.send(ev);
                }
            }
        }
    }

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let msg = wparam as u32;
            let state = global_state();
            // Choosing a spot for a game key: the click picks the spot and never reaches the phone.
            if msg == WM_LBUTTONUP && state.swallow_lbutton_up.swap(false, Ordering::SeqCst) {
                return 1;
            }
            if msg == WM_LBUTTONDOWN && state.picking.load(Ordering::Relaxed) {
                let ms = &*(lparam as *const MSLLHOOKSTRUCT);
                let hwnd = WindowFromPoint(ms.pt);
                if hwnd_to_window(hwnd).is_some() {
                    if let Some((nx, ny, landscape)) = client_norm_coords(hwnd, ms.pt, false) {
                        if let Ok(mut pick) = state.pick.try_lock() {
                            if matches!(*pick, Pick::WaitClick | Pick::WaitKey { .. }) {
                                *pick = Pick::WaitKey { nx, ny, landscape };
                                state.swallow_lbutton_up.store(true, Ordering::SeqCst);
                                return 1;
                            }
                        }
                    }
                }
            }
        }
        if code >= 0 && hooks_should_run() {
            let msg = wparam as u32;
            let ms = &*(lparam as *const MSLLHOOKSTRUCT);
            let pt = ms.pt;

            match msg {
                WM_LBUTTONDOWN => {
                    let hwnd = WindowFromPoint(pt);
                    if let Some(target) = hwnd_to_target(hwnd) {
                        if let Some((nx, ny, landscape)) = client_norm_coords(hwnd, pt, false) {
                            if let Ok(mut drag) = global_state().drag.try_lock() {
                                *drag = Some(DragState {
                                    source_serial: target.serial,
                                    hwnd: hwnd as isize,
                                    start_nx: nx,
                                    start_ny: ny,
                                    landscape,
                                    started_at: Instant::now(),
                                });
                            }
                        }
                    }
                }
                WM_LBUTTONUP => {
                    let active = global_state()
                        .drag
                        .try_lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some(drag) = active {
                        let hwnd = drag.hwnd as HWND;
                        // IMPORTANT: allow_outside = true so fast swipes crossing the window border
                        // clamp to 0.0 / 1.0 instead of collapsing into a tap on start_nx/start_ny!
                        let (end_nx, end_ny, landscape) = client_norm_coords(hwnd, pt, true)
                            .unwrap_or((drag.start_nx, drag.start_ny, drag.landscape));
                        let dx = (end_nx - drag.start_nx).abs();
                        let dy = (end_ny - drag.start_ny).abs();
                        let dist = (dx * dx + dy * dy).sqrt();
                        let dur_ms = drag.started_at.elapsed().as_millis() as u32;

                        if dist < 0.012 && dur_ms >= 650 {
                            emit_event(SyncEvent::Swipe {
                                source_serial: drag.source_serial,
                                nx1: drag.start_nx,
                                ny1: drag.start_ny,
                                nx2: drag.start_nx,
                                ny2: drag.start_ny,
                                duration_ms: dur_ms.clamp(650, 2000),
                                landscape,
                            });
                        } else if dist < 0.028 {
                            emit_event(SyncEvent::Tap {
                                source_serial: drag.source_serial,
                                nx: drag.start_nx,
                                ny: drag.start_ny,
                                landscape,
                            });
                        } else {
                            // 220..320ms produces ~14 smooth touch samples on Android — fast enough
                            // to never trigger long-press/uninstall, smooth enough that ColorOS,
                            // EMUI, and HyperOS all reliably register every page-flip & scroll.
                            emit_event(SyncEvent::Swipe {
                                source_serial: drag.source_serial,
                                nx1: drag.start_nx,
                                ny1: drag.start_ny,
                                nx2: end_nx,
                                ny2: end_ny,
                                duration_ms: dur_ms.clamp(220, 320),
                                landscape,
                            });
                        }
                    }
                }
                WM_RBUTTONUP => {
                    let hwnd = WindowFromPoint(pt);
                    if let Some(target) = hwnd_to_target(hwnd) {
                        if client_norm_coords(hwnd, pt, false).is_some() {
                            emit_event(SyncEvent::Key {
                                source_serial: target.serial,
                                keycode: "KEYCODE_BACK".to_string(),
                            });
                        }
                    }
                }
                WM_MBUTTONUP => {
                    let hwnd = WindowFromPoint(pt);
                    if let Some(target) = hwnd_to_target(hwnd) {
                        if client_norm_coords(hwnd, pt, false).is_some() {
                            emit_event(SyncEvent::Key {
                                source_serial: target.serial,
                                keycode: "KEYCODE_HOME".to_string(),
                            });
                        }
                    }
                }
                WM_MOUSEWHEEL => {
                    let hwnd = WindowFromPoint(pt);
                    if let Some(target) = hwnd_to_target(hwnd) {
                        if let Some((_nx, _ny, landscape)) = client_norm_coords(hwnd, pt, false) {
                            let delta = (ms.mouseData >> 16) as i16;
                            if delta != 0 {
                                emit_event(SyncEvent::Wheel {
                                    source_serial: target.serial,
                                    dir: if delta > 0 { 1 } else { -1 },
                                    landscape,
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    unsafe fn is_key_down(vk: u16) -> bool {
        (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0
    }

    /// Windows' name for a key ("W", "Space", "Left"), from its scan code.
    unsafe fn key_label(kb: &KBDLLHOOKSTRUCT) -> String {
        const LLKHF_EXTENDED: u32 = 0x01;
        // Keys sent by other programs may carry no scan code; look it up from the key.
        let scan = if kb.scanCode != 0 {
            kb.scanCode
        } else {
            MapVirtualKeyW(kb.vkCode, MAPVK_VK_TO_VSC)
        };
        let mut lp = (scan as i32) << 16;
        if kb.flags & LLKHF_EXTENDED != 0 {
            lp |= 1 << 24;
        }
        let mut buf = [0u16; 32];
        let n = GetKeyNameTextW(lp, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            format!("Key {}", kb.vkCode)
        }
    }

    /// Handles a key for picking a game key or playing one. Returns true to swallow it.
    unsafe fn game_key_event(msg: u32, kb: &KBDLLHOOKSTRUCT) -> bool {
        let state = global_state();
        let vk = kb.vkCode as u16;
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

        if state.picking.load(Ordering::Relaxed) && down {
            if let Ok(mut pick) = state.pick.try_lock() {
                if vk == VK_ESCAPE {
                    *pick = Pick::Idle;
                    state.picking.store(false, Ordering::SeqCst);
                    return true;
                }
                if let Pick::WaitKey { nx, ny, landscape } = *pick {
                    *pick = Pick::Done(KeyBind {
                        vk,
                        label: key_label(kb),
                        nx,
                        ny,
                        hold: false,
                        landscape,
                    });
                    state.picking.store(false, Ordering::SeqCst);
                    return true;
                }
            }
            return false;
        }

        if up {
            // Release what was pressed, wherever the focus is now.
            let out = state.keys.lock().ok().and_then(|mut k| k.key_up(vk));
            if let Some(out) = out {
                play_touches(out);
                return true;
            }
            return false;
        }
        if !down || !state.game_keys_on.load(Ordering::Relaxed) {
            return false;
        }
        // Ctrl / Alt combinations stay with scrcpy (its own shortcuts).
        if is_key_down(VK_CONTROL) || is_key_down(VK_MENU) {
            return false;
        }
        let fg = key_window();
        let Some(window) = hwnd_to_window(fg) else {
            return false;
        };
        if !state.keys.lock().is_ok_and(|k| k.handles(vk)) {
            return false;
        }
        // With Group Control on, the other phones in the group follow along.
        let mut targets = vec![window.clone()];
        if state.enabled.load(Ordering::Relaxed) {
            if let Ok(group) = state.targets.try_lock() {
                targets.extend(group.iter().filter(|t| t.serial != window.serial).cloned());
            }
        }
        let ctx = KeyCtx { targets, landscape: is_landscape(fg) };
        let (out, turbo) = match state.keys.lock() {
            Ok(mut k) => (k.key_down(vk, ctx, Instant::now()), k.next_due().is_some()),
            Err(_) => (None, false),
        };
        let Some(out) = out else {
            return false;
        };
        play_touches(out);
        if turbo {
            ensure_turbo_thread();
        }
        true
    }

    /// Sends game key touches to their phones.
    fn play_touches(out: Vec<(Touch, KeyCtx)>) {
        for (touch, ctx) in out {
            for t in &ctx.targets {
                send_job(
                    &t.serial,
                    t.display,
                    DeviceJob::Touch {
                        width: t.width,
                        height: t.height,
                        landscape: ctx.landscape,
                        touch,
                    },
                );
            }
        }
    }

    /// Makes turbo taps while a turbo key is held (one thread for all of them).
    fn ensure_turbo_thread() {
        let state = global_state();
        if state.turbo_ticking.swap(true, Ordering::SeqCst) {
            return;
        }
        thread::spawn(|| {
            let state = global_state();
            loop {
                let (out, next) = match state.keys.lock() {
                    Ok(mut k) => (k.tick(Instant::now()), k.next_due()),
                    Err(_) => (Vec::new(), None),
                };
                play_touches(out);
                match next {
                    // Short naps, so a faster turbo key pressed meanwhile isn't kept waiting.
                    Some(at) => thread::sleep(at.saturating_duration_since(Instant::now()).min(Duration::from_millis(20))),
                    None => {
                        state.turbo_ticking.store(false, Ordering::SeqCst);
                        // A turbo key pressed just now may have seen this thread still running.
                        let again = state.keys.lock().is_ok_and(|k| k.next_due().is_some());
                        if !again || state.turbo_ticking.swap(true, Ordering::SeqCst) {
                            return;
                        }
                    }
                }
            }
        });
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            if game_key_event(wparam as u32, kb) {
                return 1;
            }
        }
        if code >= 0 && wparam as u32 == WM_KEYDOWN && hooks_should_run() {
            let fg = key_window();
            if let Some(target) = hwnd_to_target(fg) {
                if !is_key_down(VK_CONTROL) && !is_key_down(VK_MENU) {
                    let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
                    let vk = kb.vkCode as u16;
                    let shift = is_key_down(VK_SHIFT);

                    let mapped_key = match vk {
                        x if x == VK_RETURN => Some("KEYCODE_ENTER"),
                        x if x == VK_BACK => Some("KEYCODE_DEL"),
                        x if x == VK_DELETE => Some("KEYCODE_FORWARD_DEL"),
                        x if x == VK_ESCAPE => Some("KEYCODE_BACK"),
                        x if x == VK_TAB => Some("KEYCODE_TAB"),
                        x if x == VK_SPACE => Some("KEYCODE_SPACE"),
                        x if x == VK_LEFT => Some("KEYCODE_DPAD_LEFT"),
                        x if x == VK_RIGHT => Some("KEYCODE_DPAD_RIGHT"),
                        x if x == VK_UP => Some("KEYCODE_DPAD_UP"),
                        x if x == VK_DOWN => Some("KEYCODE_DPAD_DOWN"),
                        _ => None,
                    };

                    if let Some(kc) = mapped_key {
                        emit_event(SyncEvent::Key {
                            source_serial: target.serial,
                            keycode: kc.to_string(),
                        });
                    } else if let Some(ch) = vk_to_ascii(vk, shift) {
                        emit_event(SyncEvent::Text {
                            source_serial: target.serial,
                            text: ch.to_string(),
                        });
                    }
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    fn vk_to_ascii(vk: u16, shift: bool) -> Option<char> {
        match vk {
            0x30..=0x39 => {
                let idx = (vk - 0x30) as usize;
                let normal = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
                let shifted = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
                Some(if shift { shifted[idx] } else { normal[idx] })
            }
            0x41..=0x5A => {
                let base = (b'a' + (vk - 0x41) as u8) as char;
                Some(if shift {
                    base.to_ascii_uppercase()
                } else {
                    base
                })
            }
            0x60..=0x69 => Some((b'0' + (vk - 0x60) as u8) as char),
            0xBD => Some(if shift { '_' } else { '-' }),
            0xBB => Some(if shift { '+' } else { '=' }),
            0xBE => Some(if shift { '>' } else { '.' }),
            0xBC => Some(if shift { '<' } else { ',' }),
            0xBF => Some(if shift { '?' } else { '/' }),
            0xBA => Some(if shift { ':' } else { ';' }),
            _ => None,
        }
    }

    struct SyncShellConn {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
        /// `input`, or `input -d <id>` for a second screen.
        input: String,
    }

    impl SyncShellConn {
        fn spawn(serial: &str, display: Option<u32>) -> Option<Self> {
            let adb = find_adb()?;
            let mut child = new_hidden_command(&adb)
                .args(["-s", serial, "shell"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdin = child.stdin.take()?;
            let stdout = BufReader::new(child.stdout.take()?);
            Some(Self {
                child,
                stdin,
                stdout,
                input: match display {
                    Some(id) => format!("input -d {id}"),
                    None => "input".to_string(),
                },
            })
        }

        /// Runs an `input` command (`tap 10 20`) on this connection's display.
        fn input(&mut self, args: &str) -> bool {
            let cmd = format!("{} {args}", self.input);
            self.exec_sync(&cmd)
        }

        /// Executes one command synchronously inside the persistent `adb shell` and waits for
        /// Android to finish before returning, guaranteeing zero overlapping touch injections.
        fn exec_sync(&mut self, cmd: &str) -> bool {
            // One write per command: `writeln!` would hand the pipe several pieces.
            let line_out = format!("{cmd}; echo {SENTINEL}\n");
            if self.stdin.write_all(line_out.as_bytes()).is_err() {
                return false;
            }
            if self.stdin.flush().is_err() {
                return false;
            }
            let mut line = String::new();
            loop {
                line.clear();
                match self.stdout.read_line(&mut line) {
                    Ok(0) | Err(_) => return false,
                    Ok(_) => {
                        if line.trim() == SENTINEL {
                            return true;
                        }
                    }
                }
            }
        }
    }

    impl Drop for SyncShellConn {
        fn drop(&mut self) {
            let _ = writeln!(self.stdin, "exit");
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Ultra-fast Android `monkey --port` TCP backend (~15–25ms taps/swipes vs ~200ms `/system/bin/input`).
    /// Falls back transparently to `SyncShellConn` if an OEM device blocks `monkey --port`.
    struct MonkeyConn {
        serial: String,
        local_port: u16,
        child: Child,
        writer: TcpStream,
        reader: BufReader<TcpStream>,
    }

    impl MonkeyConn {
        /// A free local port in MirrorPilot's range, starting the search at a random spot so
        /// the port can't be guessed. `None` when every port is busy: never reuse one.
        fn allocate_local_port(serial: &str) -> Option<u16> {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write(serial.as_bytes());
            h.write_u32(std::process::id());
            if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                h.write_u128(t.as_nanos());
            }
            let start = (h.finish() % FAST_PORT_COUNT as u64) as u16;
            (0..FAST_PORT_COUNT)
                .map(|offset| FAST_PORT_FIRST + (start + offset) % FAST_PORT_COUNT)
                .find(|&candidate| std::net::TcpListener::bind(("127.0.0.1", candidate)).is_ok())
        }

        fn try_connect(serial: &str) -> Option<Self> {
            let adb = find_adb()?;
            let local_port = Self::allocate_local_port(serial)?;

            // Kill any stale monkey listener on the phone first
            let _ = new_hidden_command(&adb)
                .args([
                    "-s",
                    serial,
                    "shell",
                    STOP_MONKEY,
                ])
                .output();

            let mut child = new_hidden_command(&adb)
                .args(["-s", serial, "shell", "monkey", "--port", "1080"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;

            let fwd = new_hidden_command(&adb)
                .args([
                    "-s",
                    serial,
                    "forward",
                    // Never move a forward someone else (or another phone) already owns.
                    "--no-rebind",
                    &format!("tcp:{local_port}"),
                    "tcp:1080",
                ])
                .output()
                .ok()?;
            if !fwd.status.success() {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }

            let addr: SocketAddr = format!("127.0.0.1:{local_port}").parse().ok()?;
            // `monkey --port` listens on the phone's 127.0.0.1 and serves exactly one client
            // until it disconnects, without any password. Any app on the phone can connect
            // to it, so we must be its first client. Poll often so we connect as soon as it
            // listens (allow ~2.4s for app_process to boot over Wi-Fi).
            let mut taken = false;
            for _ in 0..48 {
                thread::sleep(Duration::from_millis(50));
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
                let Ok(read_clone) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(read_clone);
                let mut line = String::new();
                if writeln!(stream, "getvar build.model").is_err() || stream.flush().is_err() {
                    continue;
                }
                match reader.read_line(&mut line) {
                    Ok(n) if n > 0 && line.starts_with("OK") => {
                        return Some(Self {
                            serial: serial.to_string(),
                            local_port,
                            child,
                            writer: stream,
                            reader,
                        });
                    }
                    // adb closes the forwarded connection at once while nothing listens on
                    // the phone yet: try again.
                    Ok(_) => continue,
                    // Connected, but nobody answers: monkey is already serving another
                    // client (another app on the phone got there first).
                    Err(_) => {
                        taken = true;
                        break;
                    }
                }
            }
            if taken {
                mark_fast_input_taken(serial);
            }
            let _ = child.kill();
            let _ = child.wait();
            // End the monkey process on the phone too, so whoever else is connected to it
            // loses the session.
            let _ = new_hidden_command(&adb)
                .args(["-s", serial, "shell", STOP_MONKEY])
                .output();
            let _ = new_hidden_command(&adb)
                .args([
                    "-s",
                    serial,
                    "forward",
                    "--remove",
                    &format!("tcp:{local_port}"),
                ])
                .output();
            None
        }

        fn send_cmd(&mut self, cmd: &str) -> bool {
            // One write per command, so the whole line goes out in one TCP segment.
            // `writeln!` writes the command and the newline separately, and Nagle then
            // holds the second piece until the first is acknowledged.
            let mut line_out = String::with_capacity(cmd.len() + 1);
            line_out.push_str(cmd);
            line_out.push('\n');
            if self.writer.write_all(line_out.as_bytes()).is_err() || self.writer.flush().is_err() {
                return false;
            }
            let mut line = String::new();
            match self.reader.read_line(&mut line) {
                Ok(n) if n > 0 => line.starts_with("OK"),
                _ => false,
            }
        }

        fn tap(&mut self, x: u32, y: u32) -> bool {
            self.send_cmd(&format!("tap {x} {y}"))
        }

        fn swipe(&mut self, x1: u32, y1: u32, x2: u32, y2: u32, duration_ms: u32) -> bool {
            let steps = (duration_ms / 24).clamp(6, 14);
            let started = Instant::now();
            let total = Duration::from_millis(duration_ms as u64);
            if !self.send_cmd(&format!("touch down {x1} {y1}")) {
                return false;
            }
            for i in 1..steps {
                let target_elapsed = total.mul_f32(i as f32 / steps as f32);
                if let Some(rem) = target_elapsed.checked_sub(started.elapsed()) {
                    if !rem.is_zero() {
                        thread::sleep(rem);
                    }
                }
                let t = i as f32 / steps as f32;
                let xi = (x1 as f32 + (x2 as f32 - x1 as f32) * t).round() as u32;
                let yi = (y1 as f32 + (y2 as f32 - y1 as f32) * t).round() as u32;
                if !self.send_cmd(&format!("touch move {xi} {yi}")) {
                    return false;
                }
            }
            if let Some(rem) = total.checked_sub(started.elapsed()) {
                if !rem.is_zero() {
                    thread::sleep(rem);
                }
            }
            self.send_cmd(&format!("touch up {x2} {y2}"))
        }

        fn press_key(&mut self, keycode: &str) -> bool {
            self.send_cmd(&format!("press {keycode}"))
        }

        fn type_text(&mut self, text: &str) -> bool {
            let cleaned: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
            if cleaned.is_empty() {
                return true;
            }
            self.send_cmd(&format!("type {cleaned}"))
        }
    }

    /// Ends `monkey` on the phone (same command as the connect path uses), so no app on the
    /// phone can take over the listener once MirrorPilot lets go of it.
    const END_MONKEY_ON_PHONE: &str = "pkill -f '^com[.]android[.]commands[.]monkey' 2>/dev/null; true";

    impl Drop for MonkeyConn {
        fn drop(&mut self) {
            let _ = writeln!(self.writer, "quit");
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(adb) = find_adb() {
                let _ = new_hidden_command(&adb)
                    .args([
                        "-s",
                        &self.serial,
                        "forward",
                        "--remove",
                        &format!("tcp:{}", self.local_port),
                    ])
                    .output();
                let _ = new_hidden_command(&adb)
                    .args(["-s", &self.serial, "shell", END_MONKEY_ON_PHONE])
                    .output();
            }
        }
    }

    fn compute_swipe_coords(
        size: (u32, u32),
        from: (f32, f32),
        to: (f32, f32),
        landscape: bool,
    ) -> (u32, u32, u32, u32) {
        let (width, height) = size;
        let (nx1, ny1) = from;
        let (nx2, ny2) = to;
        let (mut x1, mut y1) = map_normalized_coords(width, height, nx1, ny1, landscape);
        let (mut x2, mut y2) = map_normalized_coords(width, height, nx2, ny2, landscape);

        let is_directional = (nx1 - nx2).abs() > 0.001 || (ny1 - ny2).abs() > 0.001;
        if is_directional {
            let dx = x2 as f32 - x1 as f32;
            let dy = y2 as f32 - y1 as f32;
            let px_dist = (dx * dx + dy * dy).sqrt();
            if px_dist > 1.0 && px_dist < 140.0 {
                let scale = 140.0 / px_dist;
                let (max_w, max_h) = if landscape {
                    (
                        width.max(height) as f32 - 1.0,
                        width.min(height) as f32 - 1.0,
                    )
                } else {
                    (
                        width.min(height) as f32 - 1.0,
                        width.max(height) as f32 - 1.0,
                    )
                };
                let mx = (x1 as f32 + x2 as f32) * 0.5;
                let my = (y1 as f32 + y2 as f32) * 0.5;
                x1 = (mx - dx * 0.5 * scale).clamp(0.0, max_w).round() as u32;
                y1 = (my - dy * 0.5 * scale).clamp(0.0, max_h).round() as u32;
                x2 = (mx + dx * 0.5 * scale).clamp(0.0, max_w).round() as u32;
                y2 = (my + dy * 0.5 * scale).clamp(0.0, max_h).round() as u32;
            }
        }
        (x1, y1, x2, y2)
    }

    enum FastOrShell {
        Monkey(MonkeyConn),
        Shell(SyncShellConn),
    }

    impl FastOrShell {
        /// Fast input (`monkey --port`) for the phone's own screen; `input -d` for a second
        /// screen (`display`), as monkey can't pick a display.
        fn connect(serial: &str, display: Option<u32>) -> Option<Self> {
            if display.is_none() && !fast_input_taken(serial) {
                if let Some(m) = MonkeyConn::try_connect(serial) {
                    return Some(Self::Monkey(m));
                }
            }
            SyncShellConn::spawn(serial, display).map(Self::Shell)
        }

        fn execute(&mut self, job: &DeviceJob, wheel_notches: i32) -> bool {
            match job {
                DeviceJob::Tap {
                    width,
                    height,
                    nx,
                    ny,
                    landscape,
                } => {
                    let (x, y) = map_normalized_coords(*width, *height, *nx, *ny, *landscape);
                    match self {
                        Self::Monkey(m) => m.tap(x, y),
                        Self::Shell(s) => s.input(&format!("tap {x} {y}")),
                    }
                }
                DeviceJob::Swipe {
                    width,
                    height,
                    nx1,
                    ny1,
                    nx2,
                    ny2,
                    duration_ms,
                    landscape,
                } => {
                    let (x1, y1, x2, y2) =
                        compute_swipe_coords((*width, *height), (*nx1, *ny1), (*nx2, *ny2), *landscape);
                    match self {
                        Self::Monkey(m) => m.swipe(x1, y1, x2, y2, *duration_ms),
                        Self::Shell(s) => {
                            s.input(&format!("swipe {x1} {y1} {x2} {y2} {duration_ms}"))
                        }
                    }
                }
                DeviceJob::Wheel {
                    width,
                    height,
                    dir,
                    landscape,
                } => {
                    let span = (0.34 + (wheel_notches - 1).max(0) as f32 * 0.08).min(0.58);
                    let half = span * 0.5;
                    let (ny1, ny2) = if *dir > 0 {
                        (0.50 - half, 0.50 + half)
                    } else {
                        (0.50 + half, 0.50 - half)
                    };
                    let (x1, y1, x2, y2) =
                        compute_swipe_coords((*width, *height), (0.50, ny1), (0.50, ny2), *landscape);
                    match self {
                        Self::Monkey(m) => m.swipe(x1, y1, x2, y2, 260),
                        Self::Shell(s) => s.input(&format!("swipe {x1} {y1} {x2} {y2} 260")),
                    }
                }
                DeviceJob::TapPx { x, y } => match self {
                    Self::Monkey(m) => m.tap(*x, *y),
                    Self::Shell(s) => s.input(&format!("tap {x} {y}")),
                },
                DeviceJob::Key(kc) => match self {
                    Self::Monkey(m) => m.press_key(kc),
                    Self::Shell(s) => s.input(&format!("keyevent {kc}")),
                },
                DeviceJob::Text(txt) => match self {
                    Self::Monkey(m) => m.type_text(txt),
                    Self::Shell(s) => s.input(&format!("text {}", escape_adb_input_text(txt))),
                },
                DeviceJob::Touch {
                    width,
                    height,
                    landscape,
                    touch,
                } => {
                    let px = |s: &crate::keymap::Spot| s.to_px(*width, *height, *landscape);
                    let (verb, (x, y)) = match touch {
                        Touch::Swipe { from, to, ms } => {
                            let ((x1, y1), (x2, y2)) = (px(from), px(to));
                            return match self {
                                Self::Monkey(m) => m.swipe(x1, y1, x2, y2, *ms),
                                Self::Shell(s) => s.input(&format!("swipe {x1} {y1} {x2} {y2} {ms}")),
                            };
                        }
                        Touch::Tap(s) => ("tap", px(s)),
                        Touch::Down(s) => ("down", px(s)),
                        Touch::Move(s) => ("move", px(s)),
                        Touch::Up(s) => ("up", px(s)),
                    };
                    // monkey: `touch down|move|up x y`; the shell fallback: `input motionevent`.
                    match (self, verb) {
                        (Self::Monkey(m), "tap") => m.tap(x, y),
                        (Self::Monkey(m), _) => m.send_cmd(&format!("touch {verb} {x} {y}")),
                        (Self::Shell(s), "tap") => s.input(&format!("tap {x} {y}")),
                        (Self::Shell(s), _) => s.input(&format!(
                            "motionevent {} {x} {y}",
                            verb.to_ascii_uppercase()
                        )),
                    }
                }
            }
        }
    }

    /// Local ports MirrorPilot forwards to monkey's `tcp:1080` on the phone
    /// (`FAST_PORT_FIRST` up to, not including, `FAST_PORT_FIRST + FAST_PORT_COUNT`).
    const FAST_PORT_FIRST: u16 = 28600;
    const FAST_PORT_COUNT: u16 = 1000;

    /// Set by [`shutdown`]: workers started after it don't open fast input any more.
    static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
    /// Input workers still running (their connection not yet closed).
    static LIVE_WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    struct LiveWorker;

    impl LiveWorker {
        fn start() -> Self {
            LIVE_WORKERS.fetch_add(1, Ordering::SeqCst);
            Self
        }
    }

    impl Drop for LiveWorker {
        fn drop(&mut self) {
            LIVE_WORKERS.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Ends every phone's input connection (fast input's `adb` child, its forward and
    /// `monkey` on the phone) and waits up to about 2 s for them to close. Call it when the
    /// app exits: the workers live in a `static`, so nothing else would close them.
    pub fn shutdown() {
        SHUTTING_DOWN.store(true, Ordering::SeqCst);
        if let Ok(mut workers) = global_state().workers.lock() {
            workers.clear();
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while LIVE_WORKERS.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// `(serial, local port)` of each fast-input forward in `adb forward --list` output
    /// (`<serial> tcp:<port> tcp:1080`) whose port is in MirrorPilot's range.
    fn fast_input_forwards(list: &str) -> Vec<(String, u16)> {
        list.lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let (serial, local, remote) = (parts.next()?, parts.next()?, parts.next()?);
                if parts.next().is_some() || remote != "tcp:1080" {
                    return None;
                }
                let port: u16 = local.strip_prefix("tcp:")?.parse().ok()?;
                let ours = (FAST_PORT_FIRST..FAST_PORT_FIRST + FAST_PORT_COUNT).contains(&port);
                ours.then(|| (serial.to_string(), port))
            })
            .collect()
    }

    /// Once per run, before the first fast input starts: removes fast-input forwards that
    /// an earlier MirrorPilot left behind (it crashed or was killed).
    fn clear_leftover_forwards() {
        static DONE: OnceLock<()> = OnceLock::new();
        DONE.get_or_init(|| {
            let Some(adb) = find_adb() else {
                return;
            };
            let Ok(out) = new_hidden_command(&adb).args(["forward", "--list"]).output() else {
                return;
            };
            for (serial, port) in fast_input_forwards(&String::from_utf8_lossy(&out.stdout)) {
                // Tests touch only the test phone, never other connected phones.
                if cfg!(test) && std::env::var("MP_TEST_SERIAL").ok().as_deref() != Some(serial.as_str()) {
                    continue;
                }
                let _ = new_hidden_command(&adb)
                    .args(["-s", &serial, "forward", "--remove", &format!("tcp:{port}")])
                    .output();
            }
        });
    }

    // Kept next to the code it tests.
    #[cfg(test)]
    #[allow(clippy::items_after_test_module)]
    mod fast_input_cleanup {
        use super::*;

        #[test]
        fn finds_only_our_forwards_to_monkey() {
            let list = "emulator-5554 tcp:28600 tcp:1080\n\
                        192.168.1.5:5555 tcp:29599 tcp:1080\n\
                        emulator-5554 tcp:29600 tcp:1080\n\
                        emulator-5554 tcp:28599 tcp:1080\n\
                        emulator-5554 tcp:28700 tcp:27183\n\
                        emulator-5554 tcp:28701 localabstract:scrcpy\n\
                        garbage\n\
                        \n";
            assert_eq!(
                fast_input_forwards(list),
                vec![
                    ("emulator-5554".to_string(), 28600),
                    ("192.168.1.5:5555".to_string(), 29599),
                ]
            );
        }

        #[test]
        fn picks_a_free_port_in_range() {
            let port = MonkeyConn::allocate_local_port("emulator-5554").expect("a free port");
            assert!((FAST_PORT_FIRST..FAST_PORT_FIRST + FAST_PORT_COUNT).contains(&port));
        }

        /// Needs the test emulator (fast input starts, but nothing is tapped):
        /// `$env:MP_TEST_SERIAL="emulator-5554"; cargo test shutdown_closes -- --ignored`.
        #[test]
        #[ignore]
        fn shutdown_closes_fast_input() {
            let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL to a test phone's serial");
            let adb = find_adb().expect("adb");
            let adb_out = |args: &[&str]| {
                let out = new_hidden_command(&adb).args(args).output().expect("adb runs");
                String::from_utf8_lossy(&out.stdout).to_string()
            };
            let ours = |serial: &str| {
                fast_input_forwards(&adb_out(&["forward", "--list"]))
                    .into_iter()
                    .filter(|(s, _)| s == serial)
                    .map(|(_, p)| p)
                    .collect::<Vec<u16>>()
            };
            let monkey_pid = || adb_out(&["-s", &serial, "shell", "pidof com.android.commands.monkey"]);

            // A forward an earlier run left behind.
            adb_out(&["-s", &serial, "forward", "tcp:29599", "tcp:1080"]);
            assert!(ours(&serial).contains(&29599));

            // Start the phone's worker without sending it any input.
            let (tx, rx) = mpsc::channel::<DeviceJob>();
            global_state().workers.lock().unwrap().insert((serial.clone(), None), tx);
            let s2 = serial.clone();
            thread::spawn(move || run_device_worker(s2, None, rx));
            // The leftover is cleared before monkey starts, so once monkey runs and a forward
            // is up, exactly one forward (ours) should be left.
            let deadline = Instant::now() + Duration::from_secs(10);
            while (monkey_pid().trim().is_empty() || ours(&serial).is_empty()) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(200));
            }
            // Past the connect window: a forward still there now is a connected one.
            thread::sleep(Duration::from_millis(3000));
            let live = ours(&serial);
            assert_eq!(
                live.len(),
                1,
                "fast input should be up and the leftover gone (none: monkey didn't answer in time, run again): {live:?}"
            );
            assert!(!monkey_pid().trim().is_empty(), "monkey should run on the phone");

            let started = Instant::now();
            shutdown();
            assert!(started.elapsed() < Duration::from_millis(2500));
            assert_eq!(LIVE_WORKERS.load(Ordering::SeqCst), 0, "workers should have ended");
            assert!(ours(&serial).is_empty(), "the forward should be gone");
            thread::sleep(Duration::from_millis(300));
            assert!(monkey_pid().trim().is_empty(), "monkey should be stopped on the phone");
        }
    }

    /// TOUCHES THE SCREEN: run on the test emulator only, never on a real phone:
    /// `$env:MP_TEST_SERIAL="emulator-5554"; cargo test game_key_touches -- --ignored --nocapture`.
    /// Pulls the notification shade down with a swipe key and with a direction pad's
    /// finger (down, moves, up), through monkey and through the `input` fallback.
    // Kept next to the code it drives rather than at the end of `imp`.
    #[cfg(test)]
    #[allow(clippy::items_after_test_module)]
    mod game_key_phone_tests {
        use super::*;
        use crate::keymap::Spot;

        fn shell(serial: &str, cmd: &str) -> String {
            let out = new_hidden_command(&find_adb().expect("adb"))
                .args(["-s", serial, "shell", cmd])
                .output()
                .expect("adb shell");
            String::from_utf8_lossy(&out.stdout).into_owned()
        }

        fn shade_open(serial: &str) -> bool {
            thread::sleep(Duration::from_millis(900));
            shell(serial, "dumpsys window | grep mCurrentFocus").contains("NotificationShade")
        }

        fn close_shade(serial: &str) {
            shell(serial, "cmd statusbar collapse");
            thread::sleep(Duration::from_millis(700));
        }

        fn job(touch: Touch) -> DeviceJob {
            // The emulator's screen size; the fractions below don't depend on it.
            DeviceJob::Touch { width: 720, height: 1600, landscape: false, touch }
        }

        fn check(name: &str, serial: &str, conn: &mut FastOrShell) {
            close_shade(serial);
            let swipe = Touch::Swipe { from: Spot::at(0.5, 0.0), to: Spot::at(0.5, 0.6), ms: 250 };
            assert!(conn.execute(&job(swipe), 1), "{name}: swipe sent");
            assert!(shade_open(serial), "{name}: the swipe key pulled the shade down");
            close_shade(serial);

            // A pad at the top edge pushed down 0.9 picture widths, in steps.
            let c = Spot::at(0.5, 0.0);
            assert!(conn.execute(&job(Touch::Down(c)), 1), "{name}: down");
            for i in 1..=6 {
                let at = Spot { dy: 0.15 * i as f32, ..c };
                assert!(conn.execute(&job(Touch::Move(at)), 1), "{name}: move");
                thread::sleep(Duration::from_millis(30));
            }
            assert!(conn.execute(&job(Touch::Up(Spot { dy: 0.9, ..c })), 1), "{name}: up");
            assert!(shade_open(serial), "{name}: the pad's finger pulled the shade down");
            close_shade(serial);
            println!("{name}: ok");
        }

        #[test]
        #[ignore]
        fn game_key_touches_on_the_emulator() {
            let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
            assert!(serial.starts_with("emulator-"), "touches the screen: emulator only");
            let mut monkey = FastOrShell::connect(&serial, None).expect("connect");
            assert!(matches!(monkey, FastOrShell::Monkey(_)), "monkey --port started");
            check("monkey", &serial, &mut monkey);
            drop(monkey);
            let mut sh =
                FastOrShell::Shell(SyncShellConn::spawn(&serial, None).expect("adb shell"));
            check("input fallback", &serial, &mut sh);
        }

        /// `$env:MP_TEST_SERIAL="emulator-5554"; $env:MP_TEST_DISPLAY="4"; cargo test input_on_a_second_screen -- --ignored --nocapture`
        /// with a second screen open (its number from the mirror's log). Group Control and game
        /// keys input for a second screen skips monkey and lands on that display: a tap moves
        /// Android's focus there.
        #[test]
        #[ignore]
        fn input_on_a_second_screen() {
            let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
            assert!(
                serial.starts_with("emulator-"),
                "touches the screen: emulator only"
            );
            let id: u32 = std::env::var("MP_TEST_DISPLAY")
                .expect("set MP_TEST_DISPLAY")
                .parse()
                .unwrap();
            let focus = || {
                let adb = find_adb().unwrap();
                let out = new_hidden_command(&adb)
                    .args([
                        "-s",
                        &serial,
                        "shell",
                        "dumpsys input | grep -m1 FocusedDisplayId",
                    ])
                    .output()
                    .unwrap();
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            };
            let mut main =
                FastOrShell::Shell(SyncShellConn::spawn(&serial, Some(0)).expect("adb shell"));
            assert!(main.execute(&DeviceJob::Key("KEYCODE_UNKNOWN".to_string()), 1));
            assert_eq!(focus(), "FocusedDisplayId: 0");
            let mut second = FastOrShell::connect(&serial, Some(id)).expect("connect");
            assert!(
                matches!(second, FastOrShell::Shell(_)),
                "no monkey for a second screen"
            );
            let started = Instant::now();
            assert!(second.execute(&DeviceJob::TapPx { x: 5, y: 5 }, 1));
            println!("tap on display {id}: {} ms", started.elapsed().as_millis());
            assert_eq!(focus(), format!("FocusedDisplayId: {id}"));
        }
    }

    fn run_device_worker(serial: String, display: Option<u32>, rx: Receiver<DeviceJob>) {
        // Declared first so it drops last, after the connection below has closed.
        let _live = LiveWorker::start();
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            return;
        }
        clear_leftover_forwards();
        let mut backend: Option<FastOrShell> = FastOrShell::connect(&serial, display);

        while let Ok(first_job) = rx.recv() {
            let mut pending_next: Option<DeviceJob> = None;
            let mut notches = 1i32;

            if let DeviceJob::Wheel { dir, .. } = first_job {
                while let Ok(next) = rx.try_recv() {
                    match next {
                        DeviceJob::Wheel { dir: d2, .. } if d2 == dir => {
                            notches = (notches + 1).min(4);
                        }
                        other => {
                            pending_next = Some(other);
                            break;
                        }
                    }
                }
            }

            let ok = backend
                .as_mut()
                .map(|b| b.execute(&first_job, notches))
                .unwrap_or(false);
            if !ok {
                // Reconnect with fallback to reliable SyncShellConn if Monkey dropped
                backend = SyncShellConn::spawn(&serial, display).map(FastOrShell::Shell);
                if let Some(ref mut b) = backend {
                    let _ = b.execute(&first_job, notches);
                }
            }

            if let Some(extra) = pending_next {
                if let Some(ref mut b) = backend {
                    let _ = b.execute(&extra, 1);
                }
            }
        }
    }

    fn run_broadcaster(rx: Receiver<SyncEvent>) {
        while let Ok(ev) = rx.recv() {
            let targets = global_state()
                .targets
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();

            let source_serial = match &ev {
                SyncEvent::Tap { source_serial, .. }
                | SyncEvent::Swipe { source_serial, .. }
                | SyncEvent::Wheel { source_serial, .. }
                | SyncEvent::Key { source_serial, .. }
                | SyncEvent::Text { source_serial, .. } => source_serial.as_str(),
            };

            let others: Vec<SyncTarget> = targets
                .into_iter()
                .filter(|t| t.serial != source_serial)
                .collect();

            if others.is_empty() {
                continue;
            }

            for t in others {
                let job = match &ev {
                    SyncEvent::Tap { nx, ny, landscape, .. } => DeviceJob::Tap {
                        width: t.width,
                        height: t.height,
                        nx: *nx,
                        ny: *ny,
                        landscape: *landscape,
                    },
                    SyncEvent::Swipe {
                        nx1,
                        ny1,
                        nx2,
                        ny2,
                        duration_ms,
                        landscape,
                        ..
                    } => DeviceJob::Swipe {
                        width: t.width,
                        height: t.height,
                        nx1: *nx1,
                        ny1: *ny1,
                        nx2: *nx2,
                        ny2: *ny2,
                        duration_ms: *duration_ms,
                        landscape: *landscape,
                    },
                    SyncEvent::Wheel { dir, landscape, .. } => DeviceJob::Wheel {
                        width: t.width,
                        height: t.height,
                        dir: *dir,
                        landscape: *landscape,
                    },
                    SyncEvent::Key { keycode, .. } => DeviceJob::Key(keycode.clone()),
                    SyncEvent::Text { text, .. } => DeviceJob::Text(text.clone()),
                };

                send_job(&t.serial, t.display, job);
            }

            global_state()
                .synced_actions
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    fn ensure_hook_thread_started() {
        let state = global_state();
        if state.hook_thread_id.load(Ordering::SeqCst) != 0 {
            return;
        }
        thread::spawn(move || unsafe {
            let tid = GetCurrentThreadId();
            global_state().hook_thread_id.store(tid, Ordering::SeqCst);

            let mouse_hook: HHOOK =
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), std::ptr::null_mut(), 0);
            let kb_hook: HHOOK =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), std::ptr::null_mut(), 0);

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}

            if !mouse_hook.is_null() {
                UnhookWindowsHookEx(mouse_hook);
            }
            if !kb_hook.is_null() {
                UnhookWindowsHookEx(kb_hook);
            }
            global_state().hook_thread_id.store(0, Ordering::SeqCst);
        });
    }

    fn maybe_stop_hook_thread() {
        let state = global_state();
        if hooks_should_run() {
            return;
        }
        if let Ok(mut drag) = state.drag.lock() {
            *drag = None;
        }
        let tid = state.hook_thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
    }

    pub struct SyncController;

    impl SyncController {
        pub fn new() -> Self {
            Self
        }

        pub fn is_enabled(&self) -> bool {
            global_state().enabled.load(Ordering::Relaxed)
        }

        pub fn is_recording(&self) -> bool {
            global_state().recording.load(Ordering::Relaxed)
        }

        pub fn synced_action_count(&self) -> u64 {
            global_state().synced_actions.load(Ordering::Relaxed)
        }

        /// Messages for the user collected since the last call (for example, another
        /// app on a phone tried to take over the fast input).
        pub fn take_warnings(&self) -> Vec<String> {
            WARNINGS.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
        }

        pub fn update_targets(&self, targets: Vec<SyncTarget>) {
            if let Ok(mut guard) = global_state().targets.lock() {
                *guard = targets;
            }
            prune_workers();
        }

        /// Every mirrored phone's window, for game keys (Group Control may leave some out).
        pub fn update_windows(&self, windows: Vec<SyncTarget>) {
            if let Ok(mut guard) = global_state().windows.lock() {
                *guard = windows;
            }
            prune_workers();
        }

        pub fn game_keys_on(&self) -> bool {
            global_state().game_keys_on.load(Ordering::Relaxed)
        }

        /// Turns game keys on or off and sets the keys to use. A finger still down is lifted.
        pub fn set_game_keys(&self, on: bool, keys: &KeyProfile) {
            let state = global_state();
            let lifted = state.keys.lock().map(|mut k| k.set_keys(keys)).unwrap_or_default();
            play_touches(lifted);
            if on == state.game_keys_on.load(Ordering::Relaxed) {
                return;
            }
            state.game_keys_on.store(on, Ordering::SeqCst);
            if on {
                ensure_hook_thread_started();
            } else {
                prune_workers();
                maybe_stop_hook_thread();
            }
        }

        /// Starts choosing a new game key: the next click in a mirror window picks the spot,
        /// the key pressed after it picks the key. Esc cancels.
        pub fn start_key_pick(&self) {
            let state = global_state();
            if let Ok(mut p) = state.pick.lock() {
                *p = Pick::WaitClick;
            }
            state.picking.store(true, Ordering::SeqCst);
            ensure_hook_thread_started();
        }

        /// Waits for a key only (the spot is chosen in MirrorPilot's own key editor): the
        /// next key pressed anywhere is taken, Esc cancels. Read it with
        /// [`Self::take_picked_key`]; its spot is (0, 0).
        pub fn start_key_capture(&self) {
            let state = global_state();
            if let Ok(mut p) = state.pick.lock() {
                *p = Pick::WaitKey { nx: 0.0, ny: 0.0, landscape: false };
            }
            state.picking.store(true, Ordering::SeqCst);
            ensure_hook_thread_started();
        }

        pub fn cancel_key_pick(&self) {
            let state = global_state();
            state.picking.store(false, Ordering::SeqCst);
            if let Ok(mut p) = state.pick.lock() {
                *p = Pick::Idle;
            }
            maybe_stop_hook_thread();
        }

        /// `Some(true)` while waiting for the click, `Some(false)` while waiting for the key.
        pub fn key_pick_waiting_for_click(&self) -> Option<bool> {
            let state = global_state();
            if !state.picking.load(Ordering::Relaxed) {
                return None;
            }
            match state.pick.try_lock().ok().as_deref() {
                Some(Pick::WaitClick) => Some(true),
                Some(Pick::WaitKey { .. }) => Some(false),
                _ => Some(true),
            }
        }

        /// The finished pick, once (spot and key chosen).
        pub fn take_picked_key(&self) -> Option<KeyBind> {
            let state = global_state();
            let mut p = state.pick.try_lock().ok()?;
            if let Pick::Done(bind) = &*p {
                let bind = bind.clone();
                *p = Pick::Idle;
                drop(p);
                maybe_stop_hook_thread();
                return Some(bind);
            }
            None
        }

        pub fn set_recording(&self, record: bool) {
            let state = global_state();
            if record == state.recording.load(Ordering::Relaxed) {
                return;
            }
            if record {
                if let Ok(mut rec) = state.recorder.lock() {
                    rec.steps.clear();
                    rec.last_action = None;
                }
                state.recording.store(true, Ordering::SeqCst);
                ensure_hook_thread_started();
            } else {
                state.recording.store(false, Ordering::SeqCst);
                maybe_stop_hook_thread();
            }
        }

        pub fn drain_recorded_steps(&self) -> Vec<AutomationStep> {
            if let Ok(mut rec) = global_state().recorder.try_lock() {
                std::mem::take(&mut rec.steps)
            } else {
                Vec::new()
            }
        }

        pub fn set_enabled(&self, enable: bool) {
            let state = global_state();
            if enable == state.enabled.load(Ordering::Relaxed) {
                return;
            }

            if enable {
                let (tx, rx) = mpsc::channel::<SyncEvent>();
                if let Ok(mut guard) = state.sender.lock() {
                    *guard = Some(tx);
                }
                state.enabled.store(true, Ordering::SeqCst);
                thread::spawn(move || run_broadcaster(rx));
                ensure_hook_thread_started();
            } else {
                state.enabled.store(false, Ordering::SeqCst);
                if let Ok(mut guard) = state.sender.lock() {
                    *guard = None;
                }
                prune_workers();
                maybe_stop_hook_thread();
            }
        }
    }

    impl Default for SyncController {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for SyncController {
        fn drop(&mut self) {
            self.set_recording(false);
            self.set_enabled(false);
            self.set_game_keys(false, &KeyProfile::new(""));
            self.cancel_key_pick();
        }
    }

    /// Needs a phone: `$env:MP_TEST_SERIAL="192.168.1.50:5555"; cargo test fast_input -- --ignored`.
    /// Sends only `getvar` queries, never taps.
    #[cfg(test)]
    mod phone_tests {
        use super::*;

        fn serial() -> String {
            std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL to a phone's serial")
        }

        #[test]
        #[ignore]
        fn fast_input_connects_when_free() {
            let s = serial();
            let mut conn = MonkeyConn::try_connect(&s).expect("fast input should start");
            assert!(conn.send_cmd("getvar build.model"));
            assert!(!fast_input_taken(&s));
        }

        /// Another client (standing in for an app on the phone) gets to `monkey --port`
        /// first: MirrorPilot must notice, end that session and not use fast input.
        #[test]
        #[ignore]
        fn fast_input_refuses_a_listener_someone_else_took() {
            let s = serial();
            let adb = find_adb().unwrap();
            let port = 28990u16;
            let fwd = new_hidden_command(&adb)
                .args(["-s", &s, "forward", &format!("tcp:{port}"), "tcp:1080"])
                .output()
                .unwrap();
            assert!(fwd.status.success());
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let got_in = std::sync::Arc::new(AtomicBool::new(false));
            let lost = std::sync::Arc::new(AtomicBool::new(false));
            let (stop2, got2, lost2) = (stop.clone(), got_in.clone(), lost.clone());
            let intruder = thread::spawn(move || {
                let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
                while !stop2.load(Ordering::SeqCst) {
                    let Ok(mut st) = TcpStream::connect(addr) else { continue };
                    let _ = st.set_read_timeout(Some(Duration::from_millis(300)));
                    let mut rd = BufReader::new(st.try_clone().unwrap());
                    let mut line = String::new();
                    if writeln!(st, "getvar build.model").is_ok()
                        && matches!(rd.read_line(&mut line), Ok(n) if n > 0 && line.starts_with("OK"))
                    {
                        got2.store(true, Ordering::SeqCst);
                        // Hold the session; notice when it is taken away.
                        let _ = st.set_read_timeout(Some(Duration::from_millis(500)));
                        while !stop2.load(Ordering::SeqCst) {
                            line.clear();
                            let alive = writeln!(st, "getvar build.model").is_ok()
                                && matches!(rd.read_line(&mut line), Ok(n) if n > 0);
                            if !alive {
                                lost2.store(true, Ordering::SeqCst);
                                return;
                            }
                            thread::sleep(Duration::from_millis(200));
                        }
                        return;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            });

            let conn = MonkeyConn::try_connect(&s);
            thread::sleep(Duration::from_millis(1500));
            stop.store(true, Ordering::SeqCst);
            let _ = intruder.join();
            let _ = new_hidden_command(&adb)
                .args(["-s", &s, "forward", "--remove", &format!("tcp:{port}")])
                .output();

            assert!(got_in.load(Ordering::SeqCst), "the intruder never got in; run again");
            assert!(conn.is_none(), "must not use a listener someone else holds");
            assert!(fast_input_taken(&s), "the phone should be switched to slower input");
            assert!(lost.load(Ordering::SeqCst), "the intruder's session should be ended");
            assert!(!WARNINGS.lock().unwrap().is_empty(), "the user should be told");
        }
    }
}

#[cfg(not(windows))]
mod imp {
    #[derive(Debug, Clone)]
    pub struct SyncTarget {
        pub serial: String,
        pub pid: u32,
        /// The size of what the mirror shows (its second screen's, if it shows one).
        pub width: u32,
        pub height: u32,
        /// The second screen the mirror shows (Android's display number), if any: input
        /// goes there with `input -d`, as `monkey --port` can't pick a display.
        pub display: Option<u32>,
    }

    /// No input connections to close off Windows.
    pub fn shutdown() {}

    #[derive(Default)]
    pub struct SyncController;

    impl SyncController {
        pub fn new() -> Self {
            Self
        }
        pub fn is_enabled(&self) -> bool {
            false
        }
        pub fn is_recording(&self) -> bool {
            false
        }
        pub fn synced_action_count(&self) -> u64 {
            0
        }
        pub fn take_warnings(&self) -> Vec<String> {
            Vec::new()
        }
        pub fn update_targets(&self, _targets: Vec<SyncTarget>) {}
        pub fn update_windows(&self, _windows: Vec<SyncTarget>) {}
        pub fn game_keys_on(&self) -> bool {
            false
        }
        pub fn set_game_keys(&self, _on: bool, _keys: &crate::keymap::KeyProfile) {}
        pub fn start_key_pick(&self) {}
        pub fn start_key_capture(&self) {}
        pub fn cancel_key_pick(&self) {}
        pub fn key_pick_waiting_for_click(&self) -> Option<bool> {
            None
        }
        pub fn take_picked_key(&self) -> Option<crate::keymap::KeyBind> {
            None
        }
        pub fn set_recording(&self, _record: bool) {}
        pub fn drain_recorded_steps(&self) -> Vec<crate::automation::AutomationStep> {
            Vec::new()
        }
        pub fn set_enabled(&self, _enable: bool) {}
    }

    /// Taps through `adb shell input tap` (no fast input off Windows).
    pub struct FastInput {
        serial: String,
        display: Option<u32>,
    }

    impl FastInput {
        pub fn hold(serial: &str) -> Self {
            let display = crate::display::target(serial)
                .ok()
                .and_then(|t| t.display_id());
            Self::hold_on(serial, display)
        }

        pub fn hold_on(serial: &str, display: Option<u32>) -> Self {
            Self {
                serial: serial.to_string(),
                display,
            }
        }

        pub fn tap(&self, x: u32, y: u32) {
            let input = match self.display {
                Some(id) => format!("input -d {id} tap {x} {y}"),
                None => format!("input tap {x} {y}"),
            };
            if let Some(adb) = crate::find_adb() {
                let _ = crate::new_hidden_command(&adb)
                    .args(["-s", &self.serial, "shell", &input])
                    .output();
            }
        }
    }
}

pub use imp::{FastInput, SyncController, SyncTarget};

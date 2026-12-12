//! "All phones in one window": every mirrored phone, live, in one MirrorPilot window.
//!
//! Each phone keeps its own scrcpy window; MirrorPilot only moves that window inside a host
//! window of its own (Win32 `SetParent`, the window turned into a child). So the video is
//! still drawn by scrcpy at full speed, and taps, swipes, keys and scrcpy's shortcuts still go
//! straight to scrcpy: nothing is decoded, copied or forwarded here. Group Control and game
//! keys keep working because they find a phone by the process that owns the window under the
//! mouse or keyboard focus, and a docked window is still owned by its scrcpy process.
//!
//! Costs nothing until it is opened: the host window runs on a thread of its own that exists
//! only while the window is open, and it has no timers. It reacts to events only: a phone's
//! window appearing, being resized by scrcpy (the phone turned) or closing (WinEvent hooks
//! limited to each scrcpy process), a click (keyboard focus follows it), and updates from
//! the app.
//!
//! Closing the window, or popping a phone out, gives each phone back its own window where it
//! was. The app must call [`close`] before it exits: a window that is destroyed takes its child
//! windows with it, which would end those mirrors.

/// Window class of the host window. Other MirrorPilot processes (the CLI stopping a mirror,
/// for example) use it to find phone windows that are docked in it.
pub const HOST_CLASS: &str = "MirrorPilotAllPhones";

/// A phone to show, as the app knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridPhone {
    pub serial: String,
    /// The scrcpy process showing it.
    pub pid: u32,
    /// The name to show: nickname, or model.
    pub name: String,
    pub battery: Option<u8>,
    pub charging: bool,
    /// Group Control is on and this phone follows along.
    pub in_group: bool,
}

/// Where one phone goes: its picture, with its label bar just above it, in pixels of the area
/// that is shared out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Shares out a `width`×`height` area between pictures of the given shapes (width ÷ height:
/// below 1 for a phone standing up, above 1 for one turned sideways), each with a `label`-high
/// bar above it and `gap` between them.
///
/// The pictures go in rows, in order, all the same height, so a phone turned sideways simply
/// gets a wider place. Every way of breaking the list into rows is tried (up to 12 phones;
/// past that, rows of equal count) and the one giving the biggest pictures wins; rows and the
/// whole block are centred.
pub fn layout(width: f32, height: f32, aspects: &[f32], label: f32, gap: f32) -> Vec<Slot> {
    let n = aspects.len();
    if n == 0 || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let aspects: Vec<f32> = aspects
        .iter()
        .map(|&a| {
            if a.is_finite() && a > 0.05 {
                a.min(20.0)
            } else {
                0.5
            }
        })
        .collect();
    // Picture height for rows of these sizes (counts of phones).
    let fit = |rows: &[usize]| -> f32 {
        let r = rows.len() as f32;
        let mut h = (height - gap * (r - 1.0) - label * r) / r;
        let mut start = 0;
        for &k in rows {
            let sum: f32 = aspects[start..start + k].iter().sum();
            h = h.min((width - gap * (k as f32 - 1.0)) / sum);
            start += k;
        }
        h
    };
    let mut best: (Vec<usize>, f32) = (vec![n], f32::MIN);
    if n <= 12 {
        // Bit i set: a new row starts after phone i.
        for mask in 0u32..(1 << (n - 1)) {
            let mut rows = Vec::new();
            let mut k = 1;
            for i in 0..n - 1 {
                if mask & (1 << i) != 0 {
                    rows.push(k);
                    k = 1;
                } else {
                    k += 1;
                }
            }
            rows.push(k);
            let h = fit(&rows);
            // On a tie, fewer rows.
            if h > best.1 + 0.01 || ((h - best.1).abs() <= 0.01 && rows.len() < best.0.len()) {
                best = (rows, h);
            }
        }
    } else {
        for r in 1..=n {
            let per = n.div_ceil(r);
            let rows: Vec<usize> = (0..n).step_by(per).map(|s| per.min(n - s)).collect();
            let h = fit(&rows);
            if h > best.1 + 0.01 {
                best = (rows, h);
            }
        }
    }
    let (rows, h) = best;
    let h = h.max(1.0);
    let r = rows.len() as f32;
    let block = r * (h + label) + gap * (r - 1.0);
    let mut y = ((height - block) / 2.0).max(0.0) + label;
    let mut out = Vec::with_capacity(n);
    let mut start = 0;
    for &k in &rows {
        let row_w =
            aspects[start..start + k].iter().map(|a| a * h).sum::<f32>() + gap * (k as f32 - 1.0);
        let mut x = ((width - row_w) / 2.0).max(0.0);
        for a in &aspects[start..start + k] {
            let w = a * h;
            out.push(Slot { x, y, w, h });
            x += w + gap;
        }
        y += h + label + gap;
        start += k;
    }
    out
}

/// The label's right-hand part: battery and Group Control.
pub fn status_text(p: &GridPhone) -> String {
    let mut s = String::new();
    if let Some(b) = p.battery {
        s.push_str(&format!("{b}%"));
        if p.charging {
            s.push_str(" \u{26A1}");
        }
    }
    if p.in_group {
        if !s.is_empty() {
            s.push_str("  ·  ");
        }
        s.push_str("Group");
    }
    s
}

/// A rectangle on the desktop, in pixels: left and top inside, right and bottom outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Area {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Area {
    fn width(&self) -> i32 {
        self.right - self.left
    }
    fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// Where a phone popped out of the all-phones window `host` goes: beside it on the same
/// monitor (`work`, its work area), the right side first, at the host's height, and wholly on
/// that monitor. `client` is the phone picture's size and `frame` what the window's border adds;
/// the picture shrinks (same shape) when the window is bigger than the monitor. When neither side
/// has room it goes against the monitor's edge on the roomier side, below the host's top
/// `keep_clear` pixels (its title bar and "Put back" chips) where it fits.
#[cfg_attr(not(windows), allow(dead_code))]
fn pop_out_place(
    host: Area,
    work: Area,
    client: (i32, i32),
    frame: (i32, i32),
    gap: i32,
    keep_clear: i32,
) -> Area {
    // The picture's size when the window may be at most `max_w`×`max_h`, same shape.
    let fit = |max_w: i32, max_h: i32| {
        let (cw, ch) = (client.0.max(1), client.1.max(1));
        let room = ((max_w - frame.0).max(1), (max_h - frame.1).max(1));
        if cw <= room.0 && ch <= room.1 {
            return (cw, ch);
        }
        let k = (room.0 as f64 / cw as f64).min(room.1 as f64 / ch as f64);
        (
            ((cw as f64 * k).floor() as i32).max(1),
            ((ch as f64 * k).floor() as i32).max(1),
        )
    };
    let (cw, ch) = fit(work.width(), work.height());
    let (mut w, mut h) = (cw + frame.0, ch + frame.1);
    let right_room = work.right - host.right - gap;
    let left_room = host.left - gap - work.left;
    let (x, y) = if w <= right_room {
        (
            host.right + gap,
            host.top.min(work.bottom - h).max(work.top),
        )
    } else if w <= left_room {
        (
            host.left - gap - w,
            host.top.min(work.bottom - h).max(work.top),
        )
    } else {
        // It has to overlap the window: keep its top bar (title, "Put back") in view, even
        // if that makes the phone smaller, unless that would leave less than half the monitor.
        let below = host.top.max(work.top) + keep_clear;
        if work.bottom - below >= work.height() / 2 && h > work.bottom - below {
            let (cw, ch) = fit(work.width(), work.bottom - below);
            (w, h) = (cw + frame.0, ch + frame.1);
        }
        let x = if right_room >= left_room {
            work.right - w
        } else {
            work.left
        };
        (x, below.min(work.bottom - h).max(work.top))
    };
    Area {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

#[cfg(windows)]
pub use imp::{close, docked_window, focus_phone, is_open, open, update};

#[cfg(not(windows))]
mod stub {
    use super::GridPhone;
    pub fn open(_phones: Vec<GridPhone>) -> Result<(), String> {
        Err("The all-phones window is available on Windows only.".into())
    }
    pub fn update(_phones: Vec<GridPhone>) {}
    pub fn close() {}
    pub fn is_open() -> bool {
        false
    }
    pub fn focus_phone(_pid: u32) -> bool {
        false
    }
    pub fn docked_window(_pid: u32) -> Option<isize> {
        None
    }
}
#[cfg(not(windows))]
pub use stub::{close, docked_window, focus_phone, is_open, open, update};

#[cfg(windows)]
mod imp {
    use super::{layout, pop_out_place, status_text, Area, GridPhone, HOST_CLASS};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{mpsc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW,
        EndPaint, FillRect, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, SelectObject,
        SetBkMode, SetTextColor, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CALCRECT, DT_CENTER,
        DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
        FW_NORMAL, FW_SEMIBOLD, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
        TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForWindow, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext,
        SetThreadDpiHostingBehavior, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DPI_HOSTING_BEHAVIOR_MIXED,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetFocus, SetFocus, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const MSG_SYNC: u32 = WM_APP + 1;
    const MSG_FOCUS: u32 = WM_APP + 2;
    const MSG_CLOSE: u32 = WM_APP + 3;

    // Colours (0x00BBGGRR), close to the app's dark theme.
    const BG: u32 = 0x00201C1A;
    const BAR: u32 = 0x00302B28;
    const BAR_FOCUS: u32 = 0x00704A2B;
    const TEXT: u32 = 0x00F2EEEA;
    const DIM: u32 = 0x00B4AAA2;
    const BUTTON: u32 = 0x00463F3A;

    static OPEN: AtomicBool = AtomicBool::new(false);
    static HOST: AtomicIsize = AtomicIsize::new(0);
    static PHONES: Mutex<Vec<GridPhone>> = Mutex::new(Vec::new());
    static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
    /// Where the window was when it was last closed, so it opens there again.
    static LAST_RECT: Mutex<Option<RECT>> = Mutex::new(None);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// True while the all-phones window is open.
    pub fn is_open() -> bool {
        OPEN.load(Ordering::SeqCst)
    }

    /// Opens the window (or brings it to the front) and docks these phones in it.
    pub fn open(phones: Vec<GridPhone>) -> Result<(), String> {
        let host = HOST.load(Ordering::SeqCst) as HWND;
        if is_open() && !host.is_null() {
            update(phones);
            unsafe {
                if IsIconic(host) != 0 {
                    ShowWindow(host, SW_RESTORE);
                }
                SetForegroundWindow(host);
            }
            return Ok(());
        }
        // A window from an earlier opening may still be shutting down.
        if let Some(t) = THREAD.lock().map_err(|_| "busy")?.take() {
            let _ = t.join();
        }
        *PHONES.lock().map_err(|_| "busy")? = phones;
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("all-phones-window".into())
            .spawn(move || host_thread(tx))
            .map_err(|e| format!("Couldn't open the all-phones window: {e}"))?;
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                *THREAD.lock().map_err(|_| "busy")? = Some(thread);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err("The all-phones window didn't open in time.".into()),
        }
    }

    /// Hands the window the phones that are mirroring now (names, battery, group). Cheap when
    /// nothing changed or the window is closed.
    pub fn update(phones: Vec<GridPhone>) {
        if !is_open() {
            return;
        }
        let Ok(mut cur) = PHONES.lock() else {
            return;
        };
        if *cur == phones {
            return;
        }
        *cur = phones;
        drop(cur);
        let host = HOST.load(Ordering::SeqCst) as HWND;
        if !host.is_null() {
            unsafe {
                PostMessageW(host, MSG_SYNC, 0, 0);
            }
        }
    }

    /// Gives every phone back its own window and closes the window. Waits (briefly) until
    /// that is done, so it is safe to call just before the app exits.
    pub fn close() {
        let host = HOST.load(Ordering::SeqCst) as HWND;
        if !host.is_null() {
            unsafe {
                PostMessageW(host, MSG_CLOSE, 0, 0);
            }
        }
        let thread = THREAD.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = thread {
            // The thread ends right after the windows are given back; don't hang on a stuck one.
            for _ in 0..40 {
                if t.is_finished() {
                    let _ = t.join();
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }

    /// Brings the window to the front with this mirror's phone ready for typing. False when
    /// the phone isn't shown in it.
    pub fn focus_phone(pid: u32) -> bool {
        let host = HOST.load(Ordering::SeqCst) as HWND;
        if host.is_null() || docked_window(pid).is_none() {
            return false;
        }
        unsafe {
            if IsIconic(host) != 0 {
                ShowWindow(host, SW_RESTORE);
            }
            SetForegroundWindow(host);
            PostMessageW(host, MSG_FOCUS, pid as WPARAM, 0);
        }
        true
    }

    /// The window of the mirror process `pid` if it is docked in an all-phones window (of any
    /// MirrorPilot process).
    pub fn docked_window(pid: u32) -> Option<isize> {
        struct Ctx {
            pid: u32,
            found: HWND,
        }
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut p = 0u32;
            GetWindowThreadProcessId(hwnd, &mut p);
            if p == ctx.pid {
                ctx.found = hwnd;
                return 0;
            }
            1
        }
        let class = wide(HOST_CLASS);
        unsafe {
            let host = FindWindowW(class.as_ptr(), std::ptr::null());
            if host.is_null() {
                return None;
            }
            let mut ctx = Ctx {
                pid,
                found: std::ptr::null_mut(),
            };
            EnumChildWindows(host, Some(each), (&mut ctx as *mut Ctx) as LPARAM);
            (!ctx.found.is_null()).then_some(ctx.found as isize)
        }
    }

    /// The biggest visible top-level window of process `pid` (its mirror window).
    fn top_window_of(pid: u32) -> Option<HWND> {
        struct Ctx {
            pid: u32,
            best: Option<(HWND, i64)>,
        }
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut p = 0u32;
            GetWindowThreadProcessId(hwnd, &mut p);
            if p != ctx.pid || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut r) != 0 {
                let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
                if ctx.best.is_none_or(|(_, a)| area > a) {
                    ctx.best = Some((hwnd, area));
                }
            }
            1
        }
        let mut ctx = Ctx { pid, best: None };
        unsafe {
            EnumWindows(Some(each), (&mut ctx as *mut Ctx) as LPARAM);
        }
        ctx.best.map(|(h, _)| h)
    }

    /// A phone window moved inside the host, and how to give it back.
    struct Docked {
        serial: String,
        pid: u32,
        hwnd: HWND,
        style: isize,
        exstyle: isize,
        /// Its own window's place on the screen and its inside size, before it was docked.
        rect: RECT,
        client: (i32, i32),
        /// Width ÷ height of the phone's picture as it's turned now.
        aspect: f32,
        /// Where it was put last (client pixels of the host), to tell scrcpy's own resizing
        /// (the phone turned) from ours.
        placed: RECT,
    }

    /// Where the label of a phone, its "Pop out" button, or a "Put back" chip is.
    enum Hit {
        Label(String),
        PopOut(String),
        PutBack(String),
    }

    struct Host {
        hwnd: HWND,
        phones: Vec<GridPhone>,
        docked: Vec<Docked>,
        /// Phones shown in their own windows for now, by serial.
        popped: Vec<String>,
        hooks: HashMap<u32, [HWINEVENTHOOK; 2]>,
        font: HFONT,
        bold: HFONT,
        dpi: u32,
        hits: Vec<(RECT, Hit)>,
        /// Each shown phone's picture place (client pixels), by serial, from the last layout.
        slots: Vec<(String, RECT)>,
        focused: HWND,
    }

    thread_local! {
        static STATE: RefCell<Option<Host>> = const { RefCell::new(None) };
    }

    fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
        STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
    }

    fn host_thread(ready: mpsc::Sender<Result<(), String>>) {
        unsafe {
            // Match the phones' windows (scrcpy is per-monitor DPI aware since SDL 3), and allow
            // a mismatch anyway so an older scrcpy still docks.
            let phones = PHONES.lock().map(|p| p.clone()).unwrap_or_default();
            let ctx = phones
                .iter()
                .find_map(|p| top_window_of(p.pid))
                .map(|h| GetWindowDpiAwarenessContext(h))
                .unwrap_or(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            SetThreadDpiAwarenessContext(ctx);
            SetThreadDpiHostingBehavior(DPI_HOSTING_BEHAVIOR_MIXED);

            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide(HOST_CLASS);
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst,
                // The app icon (resource 1, see build.rs).
                hIcon: LoadIconW(hinst, std::ptr::without_provenance(1)),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            let rect = LAST_RECT.lock().ok().and_then(|r| *r).unwrap_or_else(|| {
                let mut work = RECT {
                    left: 0,
                    top: 0,
                    right: 1600,
                    bottom: 1000,
                };
                SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
                let (w, h) = (work.right - work.left, work.bottom - work.top);
                RECT {
                    left: work.left + w / 12,
                    top: work.top + h / 12,
                    right: work.right - w / 12,
                    bottom: work.bottom - h / 12,
                }
            });
            let title = wide(&format!(
                "{} \u{2014} All phones",
                crate::brand::PRODUCT_NAME
            ));
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                let _ = ready.send(Err("Couldn't open the all-phones window.".into()));
                return;
            }
            let dpi = GetDpiForWindow(hwnd).max(96);
            let (font, bold) = make_fonts(dpi);
            STATE.with(|s| {
                *s.borrow_mut() = Some(Host {
                    hwnd,
                    phones: Vec::new(),
                    docked: Vec::new(),
                    popped: Vec::new(),
                    hooks: HashMap::new(),
                    font,
                    bold,
                    dpi,
                    hits: Vec::new(),
                    slots: Vec::new(),
                    focused: std::ptr::null_mut(),
                })
            });
            HOST.store(hwnd as isize, Ordering::SeqCst);
            OPEN.store(true, Ordering::SeqCst);
            // A process's first window takes the show mode it was started with (minimised,
            // say); ask again so it opens normally.
            ShowWindow(hwnd, SW_SHOWNORMAL);
            if IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            SetForegroundWindow(hwnd);
            PostMessageW(hwnd, MSG_SYNC, 0, 0);
            let _ = ready.send(Ok(()));

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            STATE.with(|s| {
                if let Some(h) = s.borrow_mut().take() {
                    DeleteObject(h.font);
                    DeleteObject(h.bold);
                }
            });
            UnregisterClassW(class.as_ptr(), hinst);
        }
    }

    unsafe fn make_fonts(dpi: u32) -> (HFONT, HFONT) {
        let face = wide("Segoe UI");
        let px = -((13 * dpi as i32) / 96);
        let mk = |weight: u32| {
            CreateFontW(
                px,
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                face.as_ptr(),
            )
        };
        (mk(FW_NORMAL), mk(FW_SEMIBOLD))
    }

    fn scale(dpi: u32, px: i32) -> i32 {
        px * dpi as i32 / 96
    }

    impl Host {
        /// Brings the docked windows in line with the app's list of phones.
        unsafe fn sync(&mut self) {
            self.phones = PHONES.lock().map(|p| p.clone()).unwrap_or_default();
            let wanted = |d: &Docked, phones: &[GridPhone], popped: &[String]| {
                phones
                    .iter()
                    .any(|p| p.serial == d.serial && p.pid == d.pid)
                    && !popped.contains(&d.serial)
            };
            // Give back (or forget, when the mirror ended) phones that left.
            let mut i = 0;
            while i < self.docked.len() {
                let d = &self.docked[i];
                if IsWindow(d.hwnd) == 0 || !wanted(d, &self.phones, &self.popped) {
                    let d = self.docked.remove(i);
                    if IsWindow(d.hwnd) != 0 {
                        release(&d, where_it_was(&d), false);
                    }
                } else {
                    i += 1;
                }
            }
            self.popped
                .retain(|s| self.phones.iter().any(|p| &p.serial == s));
            // Dock the phones whose window is up; listen for the others' windows to appear.
            let phones = self.phones.clone();
            for p in &phones {
                if self.popped.contains(&p.serial) {
                    continue;
                }
                if !self.docked.iter().any(|d| d.serial == p.serial) {
                    if let Some(w) = top_window_of(p.pid) {
                        if let Some(d) = adopt(self.hwnd, p, w) {
                            self.docked.push(d);
                        }
                    }
                }
            }
            // Keep the app's order.
            self.docked
                .sort_by_key(|d| phones.iter().position(|p| p.serial == d.serial));
            // Hooks: one set per phone shown or awaited here.
            let live: Vec<u32> = phones
                .iter()
                .filter(|p| !self.popped.contains(&p.serial))
                .map(|p| p.pid)
                .collect();
            self.hooks.retain(|pid, hooks| {
                let keep = live.contains(pid);
                if !keep {
                    for h in hooks.iter() {
                        UnhookWinEvent(*h);
                    }
                }
                keep
            });
            for pid in live {
                self.hooks.entry(pid).or_insert_with(|| {
                    [
                        SetWinEventHook(
                            EVENT_OBJECT_DESTROY,
                            EVENT_OBJECT_LOCATIONCHANGE,
                            std::ptr::null_mut(),
                            Some(win_event),
                            pid,
                            0,
                            WINEVENT_OUTOFCONTEXT,
                        ),
                        SetWinEventHook(
                            EVENT_SYSTEM_CAPTURESTART,
                            EVENT_SYSTEM_CAPTUREEND,
                            std::ptr::null_mut(),
                            Some(win_event),
                            pid,
                            0,
                            WINEVENT_OUTOFCONTEXT,
                        ),
                    ]
                });
            }
            let count = self.docked.len();
            let title = if count == 0 {
                format!("{} \u{2014} All phones", crate::brand::PRODUCT_NAME)
            } else {
                format!(
                    "{} \u{2014} All phones ({count})",
                    crate::brand::PRODUCT_NAME
                )
            };
            let title = wide(&title);
            SetWindowTextW(self.hwnd, title.as_ptr());
            self.relayout();
        }

        /// Phones in the grid: docked ones, and ones whose window hasn't appeared yet.
        fn shown(&self) -> Vec<&GridPhone> {
            self.phones
                .iter()
                .filter(|p| !self.popped.contains(&p.serial))
                .collect()
        }

        fn header_height(&self) -> i32 {
            if self.popped.is_empty() {
                0
            } else {
                scale(self.dpi, 34)
            }
        }

        /// Computes every phone's place and moves the docked windows there.
        unsafe fn relayout(&mut self) {
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut client);
            if client.right <= 0 || client.bottom <= 0 || IsIconic(self.hwnd) != 0 {
                return;
            }
            let gap = scale(self.dpi, 8);
            let label = scale(self.dpi, 26);
            let top = self.header_height() + gap;
            let shown: Vec<GridPhone> = self.shown().into_iter().cloned().collect();
            let aspects: Vec<f32> = shown
                .iter()
                .map(|p| {
                    self.docked
                        .iter()
                        .find(|d| d.serial == p.serial)
                        .map_or(0.46, |d| d.aspect)
                })
                .collect();
            let slots = layout(
                (client.right - 2 * gap) as f32,
                (client.bottom - top - gap) as f32,
                &aspects,
                label as f32,
                gap as f32,
            );
            let rects: Vec<RECT> = slots
                .iter()
                .map(|s| RECT {
                    left: gap + s.x.round() as i32,
                    top: top + s.y.round() as i32,
                    right: gap + (s.x + s.w).round() as i32,
                    bottom: top + (s.y + s.h).round() as i32,
                })
                .collect();
            for (p, &r) in shown.iter().zip(&rects) {
                if let Some(d) = self.docked.iter_mut().find(|d| d.serial == p.serial) {
                    if d.placed.left != r.left
                        || d.placed.top != r.top
                        || d.placed.right != r.right
                        || d.placed.bottom != r.bottom
                    {
                        d.placed = r;
                        // Asynchronous: a stuck mirror must not freeze this window.
                        SetWindowPos(
                            d.hwnd,
                            std::ptr::null_mut(),
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                        );
                    }
                }
            }
            self.slots = shown.iter().map(|p| p.serial.clone()).zip(rects).collect();
            InvalidateRect(self.hwnd, std::ptr::null(), 1);
        }
    }

    /// Moves a phone's own window inside the host.
    unsafe fn adopt(host: HWND, p: &GridPhone, hwnd: HWND) -> Option<Docked> {
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rect);
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut c);
        let client = (c.right - c.left, c.bottom - c.top);
        let aspect = if client.0 > 20 && client.1 > 20 {
            client.0 as f32 / client.1 as f32
        } else {
            0.46
        };
        let child = (style as u32
            & !(WS_POPUP
                | WS_CAPTION
                | WS_THICKFRAME
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_MAXIMIZE
                | WS_MINIMIZE))
            | WS_CHILD
            | WS_CLIPSIBLINGS;
        SetWindowLongPtrW(hwnd, GWL_STYLE, child as isize);
        if SetParent(hwnd, host).is_null() {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            return None;
        }
        let ex = exstyle as u32
            & !(WS_EX_APPWINDOW
                | WS_EX_TOPMOST
                | WS_EX_WINDOWEDGE
                | WS_EX_DLGMODALFRAME
                | WS_EX_CLIENTEDGE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOACTIVATE
                | SWP_FRAMECHANGED
                | SWP_SHOWWINDOW,
        );
        Some(Docked {
            serial: p.serial.clone(),
            pid: p.pid,
            hwnd,
            style,
            exstyle,
            rect,
            client,
            aspect,
            placed: std::mem::zeroed(),
        })
    }

    /// The phone picture's size now (turned the way the phone is) and what its window's
    /// border adds, from when it was docked.
    fn own_window_size(d: &Docked) -> ((i32, i32), (i32, i32)) {
        let (mut cw, mut ch) = d.client;
        let was_wide = cw > ch;
        if (d.aspect > 1.0) != was_wide && cw > 0 && ch > 0 {
            std::mem::swap(&mut cw, &mut ch);
        }
        let frame_w = (d.rect.right - d.rect.left) - d.client.0;
        let frame_h = (d.rect.bottom - d.rect.top) - d.client.1;
        ((cw, ch), (frame_w, frame_h))
    }

    /// Gives a phone its own window back at `at` (outer size), in front of the other windows,
    /// and with the keyboard when `activate`; otherwise the window in front keeps it.
    unsafe fn release(d: &Docked, at: RECT, activate: bool) {
        SetParent(d.hwnd, std::ptr::null_mut());
        SetWindowLongPtrW(d.hwnd, GWL_STYLE, d.style);
        SetWindowLongPtrW(d.hwnd, GWL_EXSTYLE, d.exstyle);
        let mut flags = SWP_NOZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS;
        if !activate {
            flags |= SWP_NOACTIVATE;
        }
        SetWindowPos(
            d.hwnd,
            std::ptr::null_mut(),
            at.left,
            at.top,
            at.right - at.left,
            at.bottom - at.top,
            flags,
        );
        if activate {
            SetForegroundWindow(d.hwnd);
        } else {
            // HWND_TOP doesn't lift a window above the one in front (it reports success and
            // does nothing); making it topmost and then not lifts it without taking the keyboard.
            for after in [HWND_TOPMOST, HWND_NOTOPMOST] {
                SetWindowPos(
                    d.hwnd,
                    after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }

    /// Where the phone's window was before it was docked (turned the way the phone is now).
    fn where_it_was(d: &Docked) -> RECT {
        let ((cw, ch), (fw, fh)) = own_window_size(d);
        RECT {
            left: d.rect.left,
            top: d.rect.top,
            right: d.rect.left + cw + fw,
            bottom: d.rect.top + ch + fh,
        }
    }

    unsafe extern "system" fn win_event(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        object: i32,
        child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if object != OBJID_WINDOW || child != 0 || hwnd.is_null() {
            return;
        }
        let host = HOST.load(Ordering::SeqCst) as HWND;
        with_host(|h| match event {
            // A click in a phone ended: typing goes to that phone from now on. Not while the
            // button is down: SDL drops a press that arrives together with the focus.
            EVENT_SYSTEM_CAPTUREEND => {
                if h.docked.iter().any(|d| d.hwnd == hwnd) {
                    h.set_focus(hwnd);
                }
            }
            // A phone's window appeared (mirror just started) or closed (mirror ended).
            EVENT_OBJECT_SHOW | EVENT_OBJECT_DESTROY => {
                let ours = h.docked.iter().any(|d| d.hwnd == hwnd);
                if ours || (event == EVENT_OBJECT_SHOW && GetParent(hwnd).is_null()) {
                    PostMessageW(host, MSG_SYNC, 0, 0);
                }
            }
            // scrcpy resizes its window when the phone turns: take the new shape.
            EVENT_OBJECT_LOCATIONCHANGE => {
                if let Some(d) = h.docked.iter_mut().find(|d| d.hwnd == hwnd) {
                    let mut r: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut r);
                    let (w, ht) = (r.right - r.left, r.bottom - r.top);
                    let (pw, ph) = (
                        d.placed.right - d.placed.left,
                        d.placed.bottom - d.placed.top,
                    );
                    if w > 20 && ht > 20 && (w, ht) != (pw, ph) {
                        d.aspect = w as f32 / ht as f32;
                        d.placed = std::mem::zeroed();
                        PostMessageW(host, MSG_SYNC, 0, 0);
                    }
                }
            }
            _ => {}
        });
    }

    impl Host {
        unsafe fn set_focus(&mut self, hwnd: HWND) {
            if GetFocus() != hwnd {
                SetFocus(hwnd);
            }
            if self.focused != hwnd {
                self.focused = hwnd;
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }

        /// Typing goes to the last phone clicked, or the first one.
        unsafe fn restore_focus(&mut self) {
            let target = if self.docked.iter().any(|d| d.hwnd == self.focused) {
                Some(self.focused)
            } else {
                self.docked.first().map(|d| d.hwnd)
            };
            if let Some(w) = target {
                self.set_focus(w);
            }
        }

        unsafe fn pop_out(&mut self, serial: &str) {
            if let Some(i) = self.docked.iter().position(|d| d.serial == serial) {
                let d = self.docked.remove(i);
                self.popped.push(d.serial.clone());
                let at = self.beside(&d);
                release(&d, at, true);
                self.sync();
            }
        }

        /// A popped-out phone's place: beside this window, on its monitor, clear of the
        /// "Put back" chips (see `pop_out_place`).
        unsafe fn beside(&self, d: &Docked) -> RECT {
            let mut host: RECT = std::mem::zeroed();
            GetWindowRect(self.hwnd, &mut host);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return where_it_was(d);
            }
            // The chips are in the client area's top bar, under the title bar.
            let mut client_top = POINT { x: 0, y: 0 };
            ClientToScreen(self.hwnd, &mut client_top);
            let keep_clear = (client_top.y - host.top).max(0) + scale(self.dpi, 34);
            let (client, frame) = own_window_size(d);
            let a = |r: RECT| Area {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            };
            let p = pop_out_place(
                a(host),
                a(info.rcWork),
                client,
                frame,
                scale(self.dpi, 8),
                keep_clear,
            );
            RECT {
                left: p.left,
                top: p.top,
                right: p.right,
                bottom: p.bottom,
            }
        }

        unsafe fn put_back(&mut self, serial: &str) {
            self.popped.retain(|s| s != serial);
            self.sync();
            if let Some(w) = self
                .docked
                .iter()
                .find(|d| d.serial == serial)
                .map(|d| d.hwnd)
            {
                SetForegroundWindow(self.hwnd);
                self.set_focus(w);
            }
        }

        unsafe fn release_all(&mut self) {
            for d in self.docked.drain(..) {
                // In front: "Separate windows" is pressed in the app's own window, which
                // would otherwise hide them.
                if IsWindow(d.hwnd) != 0 {
                    release(&d, where_it_was(&d), false);
                }
            }
            for (_, hooks) in self.hooks.drain() {
                for h in hooks {
                    UnhookWinEvent(h);
                }
            }
        }

        unsafe fn paint(&mut self, dc: HDC) {
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut client);
            fill(dc, &client, BG);
            SetBkMode(dc, TRANSPARENT as i32);
            self.hits.clear();
            let pad = scale(self.dpi, 8);
            let label = scale(self.dpi, 26);

            // Phones in their own windows for now, with a way back.
            if !self.popped.is_empty() {
                let head = self.header_height();
                let mut x = pad;
                SelectObject(dc, self.font);
                let caption = wide("In their own windows:");
                let mut r = RECT {
                    left: x,
                    top: 0,
                    right: client.right,
                    bottom: head,
                };
                SetTextColor(dc, DIM);
                text(
                    dc,
                    &caption,
                    &mut r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                x += measure(dc, &caption) + pad;
                for serial in self.popped.clone() {
                    let name = self
                        .phones
                        .iter()
                        .find(|p| p.serial == serial)
                        .map_or(serial.clone(), |p| p.name.clone());
                    let t = wide(&format!("{name}  \u{2014}  Put back"));
                    let w = measure(dc, &t) + 2 * pad;
                    let chip = RECT {
                        left: x,
                        top: scale(self.dpi, 5),
                        right: x + w,
                        bottom: head - scale(self.dpi, 5),
                    };
                    fill(dc, &chip, BUTTON);
                    let mut tr = chip;
                    SetTextColor(dc, TEXT);
                    text(
                        dc,
                        &t,
                        &mut tr,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    self.hits.push((chip, Hit::PutBack(serial)));
                    x += w + pad;
                }
            }

            if self.slots.is_empty() {
                SelectObject(dc, self.font);
                SetTextColor(dc, DIM);
                let msg = wide(if self.popped.is_empty() {
                    "No phone is mirroring yet. Start a mirror in MirrorPilot and it shows up here."
                } else {
                    "Every phone is in its own window. Use Put back above to bring one in."
                });
                let mut r = RECT {
                    left: pad * 4,
                    top: self.header_height(),
                    right: client.right - pad * 4,
                    bottom: client.bottom,
                };
                text(
                    dc,
                    &msg,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
                return;
            }

            for (serial, pic) in self.slots.clone() {
                let Some(p) = self.phones.iter().find(|p| p.serial == serial).cloned() else {
                    continue;
                };
                let docked = self
                    .docked
                    .iter()
                    .find(|d| d.serial == serial)
                    .map(|d| d.hwnd);
                let bar = RECT {
                    left: pic.left,
                    top: pic.top - label,
                    right: pic.right,
                    bottom: pic.top - scale(self.dpi, 2),
                };
                let focused = docked.is_some() && docked == Some(self.focused);
                fill(dc, &bar, if focused { BAR_FOCUS } else { BAR });
                self.hits.push((bar, Hit::Label(serial.clone())));
                let inner = RECT {
                    left: bar.left + pad,
                    top: bar.top,
                    right: bar.right - scale(self.dpi, 3),
                    bottom: bar.bottom,
                };
                let mut right_edge = inner.right;
                // Battery and group first, then the "Pop out" button, each only when the name
                // keeps some room. (Double-clicking the name pops out too.)
                SelectObject(dc, self.font);
                let avail = inner.right - inner.left - scale(self.dpi, 70);
                let status = wide(&status_text(&p));
                let status_w = if status.len() > 1 {
                    measure(dc, &status)
                } else {
                    0
                };
                let show_status = status_w > 0 && status_w <= avail;
                let pop = wide("Pop out");
                let pop_w = measure(dc, &pop) + pad + pad / 2;
                let used = if show_status { status_w + pad } else { 0 };
                if docked.is_some() && used + pop_w + pad <= avail {
                    let b = RECT {
                        left: inner.right - pop_w,
                        top: bar.top + scale(self.dpi, 3),
                        right: inner.right,
                        bottom: bar.bottom - scale(self.dpi, 3),
                    };
                    fill(dc, &b, BUTTON);
                    let mut tr = b;
                    SetTextColor(dc, TEXT);
                    text(
                        dc,
                        &pop,
                        &mut tr,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    self.hits.push((b, Hit::PopOut(serial.clone())));
                    right_edge = b.left - pad;
                }
                if show_status {
                    let mut r = RECT {
                        left: right_edge - status_w,
                        top: bar.top,
                        right: right_edge,
                        bottom: bar.bottom,
                    };
                    SetTextColor(dc, if p.in_group { 0x00F0C060 } else { DIM });
                    text(
                        dc,
                        &status,
                        &mut r,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    right_edge -= status_w + pad;
                }
                SelectObject(dc, self.bold);
                SetTextColor(dc, TEXT);
                let name = wide(&p.name);
                let mut r = RECT {
                    left: inner.left,
                    top: bar.top,
                    right: right_edge.max(inner.left),
                    bottom: bar.bottom,
                };
                text(
                    dc,
                    &name,
                    &mut r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );

                if docked.is_none() {
                    // Mirror starting: its window isn't up yet.
                    fill(dc, &pic, BAR);
                    SelectObject(dc, self.font);
                    SetTextColor(dc, DIM);
                    let t = wide("Waiting for the mirror window\u{2026}");
                    let mut r = RECT {
                        left: pic.left + pad,
                        top: pic.top + label,
                        right: pic.right - pad,
                        bottom: pic.bottom,
                    };
                    text(
                        dc,
                        &t,
                        &mut r,
                        DT_CENTER | DT_VCENTER | DT_WORDBREAK | DT_NOPREFIX,
                    );
                }
            }
        }
    }

    unsafe fn fill(dc: HDC, r: &RECT, color: u32) {
        let b = CreateSolidBrush(color);
        FillRect(dc, r, b);
        DeleteObject(b);
    }

    unsafe fn text(dc: HDC, t: &[u16], r: &mut RECT, flags: u32) {
        DrawTextW(dc, t.as_ptr(), (t.len() - 1) as i32, r, flags);
    }

    unsafe fn measure(dc: HDC, t: &[u16]) -> i32 {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        DrawTextW(
            dc,
            t.as_ptr(),
            (t.len() - 1) as i32,
            &mut r,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        r.right - r.left
    }

    fn mouse_button_down() -> bool {
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .iter()
            .any(|&vk| unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0)
    }

    fn point_in(r: &RECT, x: i32, y: i32) -> bool {
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            MSG_SYNC => {
                with_host(|h| h.sync());
                0
            }
            MSG_FOCUS => {
                let pid = wp as u32;
                with_host(|h| {
                    if let Some(w) = h.docked.iter().find(|d| d.pid == pid).map(|d| d.hwnd) {
                        h.set_focus(w);
                    }
                });
                0
            }
            MSG_CLOSE | WM_CLOSE => {
                with_host(|h| h.release_all());
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let mut r: RECT = std::mem::zeroed();
                let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
                wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
                if GetWindowPlacement(hwnd, &mut wp) != 0 {
                    r = wp.rcNormalPosition;
                }
                if r.right > r.left {
                    if let Ok(mut last) = LAST_RECT.lock() {
                        *last = Some(r);
                    }
                }
                with_host(|h| h.release_all());
                OPEN.store(false, Ordering::SeqCst);
                HOST.store(0, Ordering::SeqCst);
                PostQuitMessage(0);
                0
            }
            WM_SIZE => {
                if wp as u32 != SIZE_MINIMIZED {
                    with_host(|h| h.relayout());
                }
                0
            }
            WM_DPICHANGED => {
                let r = &*(lp as *const RECT);
                with_host(|h| {
                    h.dpi = (wp & 0xFFFF) as u32;
                    DeleteObject(h.font);
                    DeleteObject(h.bold);
                    (h.font, h.bold) = make_fonts(h.dpi);
                });
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                0
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96);
                info.ptMinTrackSize = POINT {
                    x: scale(dpi, 360),
                    y: scale(dpi, 280),
                };
                0
            }
            WM_ACTIVATE => {
                // Activated by a click in a phone: that click's end picks the phone instead.
                if (wp & 0xFFFF) as u32 != WA_INACTIVE && !mouse_button_down() {
                    with_host(|h| h.restore_focus());
                }
                0
            }
            WM_SETFOCUS => {
                with_host(|h| h.restore_focus());
                0
            }
            WM_PARENTNOTIFY => {
                if (wp & 0xFFFF) as u32 == WM_DESTROY {
                    PostMessageW(hwnd, MSG_SYNC, 0, 0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = (
                    (lp & 0xFFFF) as i16 as i32,
                    ((lp >> 16) & 0xFFFF) as i16 as i32,
                );
                let hit = with_host(|h| {
                    h.hits
                        .iter()
                        .rev()
                        .find(|(r, _)| point_in(r, x, y))
                        .map(|(_, hit)| match hit {
                            Hit::Label(s) => Hit::Label(s.clone()),
                            Hit::PopOut(s) => Hit::PopOut(s.clone()),
                            Hit::PutBack(s) => Hit::PutBack(s.clone()),
                        })
                })
                .flatten();
                with_host(|h| match hit {
                    Some(Hit::PopOut(s)) => h.pop_out(&s),
                    Some(Hit::PutBack(s)) => h.put_back(&s),
                    // Double-click a name: that phone in its own window.
                    Some(Hit::Label(s)) if msg == WM_LBUTTONDBLCLK => h.pop_out(&s),
                    Some(Hit::Label(s)) => {
                        if let Some(w) = h.docked.iter().find(|d| d.serial == s).map(|d| d.hwnd) {
                            h.set_focus(w);
                        }
                    }
                    None => {}
                });
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                with_host(|h| h.paint(dc));
                EndPaint(hwnd, &ps);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(left: i32, top: i32, right: i32, bottom: i32) -> Area {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }

    const WORK: Area = Area {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn popped_out_phone_goes_right_of_the_window() {
        let host = area(100, 100, 1000, 800);
        let p = pop_out_place(host, WORK, (400, 860), (16, 39), 8, 70);
        assert_eq!(p, area(1008, 100, 1424, 999), "beside it, at its height");
        let host = area(100, 300, 1000, 800);
        let p = pop_out_place(host, WORK, (400, 860), (16, 39), 8, 70);
        assert_eq!(p, area(1008, 141, 1424, 1040), "moved up to stay on screen");
    }

    #[test]
    fn popped_out_phone_goes_left_when_the_right_is_full() {
        let host = area(900, 50, 1900, 700);
        let p = pop_out_place(host, WORK, (300, 600), (16, 39), 8, 70);
        assert_eq!(p, area(900 - 8 - 316, 50, 892, 689));
    }

    #[test]
    fn popped_out_phone_with_no_room_beside_stays_on_screen_below_the_chips() {
        let host = area(0, 0, 1920, 1040);
        let p = pop_out_place(host, WORK, (400, 800), (16, 39), 8, 70);
        assert_eq!(p, area(1920 - 416, 70, 1920, 909));
        // A phone as tall as the monitor shrinks to stay below the window's top bar.
        let p = pop_out_place(host, WORK, (480, 1000), (16, 39), 8, 70);
        assert_eq!((p.top, p.bottom), (70, 1040), "{p:?}");
        assert!((p.width() - 16) as f32 / (p.height() - 39) as f32 > 0.47);
        // The roomier side is the left: against the left edge, chips still clear.
        let host = area(200, 300, 1920, 1040);
        let p = pop_out_place(host, WORK, (400, 800), (16, 39), 8, 70);
        assert_eq!(
            (p.left, p.top, p.bottom),
            (0, 370, 1040),
            "below the chips, made smaller to fit: {p:?}"
        );
        // On a second monitor to the left (negative coordinates) too.
        let work = area(-1280, 0, 0, 1000);
        let p = pop_out_place(area(-1280, 0, 0, 1000), work, (400, 800), (16, 39), 8, 70);
        assert!(p.left >= work.left && p.right <= work.right);
        assert!(p.top >= 70 && p.bottom <= work.bottom);
    }

    #[test]
    fn popped_out_phone_bigger_than_the_monitor_shrinks_to_fit() {
        let host = area(0, 0, 800, 600);
        let p = pop_out_place(host, WORK, (1080, 2400), (16, 39), 8, 70);
        assert!(p.top == 0 && (1038..=1040).contains(&p.bottom), "{p:?}");
        assert!(p.right <= WORK.right && p.left >= 808);
        let (cw, ch) = (p.width() - 16, p.height() - 39);
        assert!(
            (cw as f32 / ch as f32 - 0.45).abs() < 0.01,
            "same shape: {cw}x{ch}"
        );
    }

    fn total_area(s: &[Slot]) -> f32 {
        s.iter().map(|s| s.w * s.h).sum()
    }

    fn inside(s: &[Slot], w: f32, h: f32) -> bool {
        s.iter()
            .all(|s| s.x >= -0.5 && s.y >= -0.5 && s.x + s.w <= w + 0.5 && s.y + s.h <= h + 0.5)
    }

    fn no_overlap(s: &[Slot], label: f32) -> bool {
        for (i, a) in s.iter().enumerate() {
            for b in &s[i + 1..] {
                let (ay, by) = (a.y - label, b.y - label);
                let apart = a.x + a.w <= b.x + 0.5
                    || b.x + b.w <= a.x + 0.5
                    || a.y + a.h <= by + 0.5
                    || b.y + b.h <= ay + 0.5;
                if !apart {
                    return false;
                }
            }
        }
        true
    }

    #[test]
    fn nothing_to_show() {
        assert!(layout(800.0, 600.0, &[], 20.0, 8.0).is_empty());
        assert!(layout(0.0, 600.0, &[0.5], 20.0, 8.0).is_empty());
    }

    #[test]
    fn one_phone_fills_the_height() {
        let s = layout(1000.0, 800.0, &[0.5], 20.0, 8.0);
        assert_eq!(s.len(), 1);
        assert!((s[0].h - 780.0).abs() < 0.5, "{s:?}");
        assert!((s[0].w - 390.0).abs() < 0.5);
        // Centred across.
        assert!((s[0].x - 305.0).abs() < 0.5);
        assert!((s[0].y - 20.0).abs() < 0.5);
    }

    #[test]
    fn standing_phones_go_side_by_side_in_a_wide_window() {
        let s = layout(1600.0, 900.0, &[0.45; 4], 20.0, 8.0);
        assert_eq!(s.len(), 4);
        assert!(
            s.iter().all(|x| (x.y - s[0].y).abs() < 0.5),
            "one row: {s:?}"
        );
        assert!(inside(&s, 1600.0, 900.0) && no_overlap(&s, 20.0));
    }

    #[test]
    fn ten_phones_fit_without_overlap() {
        for (w, h) in [(1920.0, 1000.0), (1000.0, 1400.0), (700.0, 500.0)] {
            let s = layout(w, h, &[0.46; 10], 26.0, 8.0);
            assert_eq!(s.len(), 10);
            assert!(inside(&s, w, h), "{w}x{h}: {s:?}");
            assert!(no_overlap(&s, 26.0), "{w}x{h}: {s:?}");
            assert!(s.iter().all(|x| x.h > 50.0));
        }
    }

    #[test]
    fn sideways_phone_gets_a_wider_place() {
        let s = layout(1600.0, 900.0, &[0.46, 2.17, 0.46], 26.0, 8.0);
        assert_eq!(s.len(), 3);
        // Same height, so the turned phone is wider.
        assert!((s[0].h - s[1].h).abs() < 0.5);
        assert!(s[1].w > s[0].w * 4.0);
        assert!(inside(&s, 1600.0, 900.0) && no_overlap(&s, 26.0));
    }

    #[test]
    fn rows_beat_one_long_row_in_a_tall_window() {
        let s = layout(800.0, 1600.0, &[0.46; 6], 26.0, 8.0);
        let one_row = 800.0 / (6.0 * 0.46) * 800.0 / 6.0;
        assert!(total_area(&s) > one_row * 6.0 * 0.46 * 1.5);
        assert!(inside(&s, 800.0, 1600.0) && no_overlap(&s, 26.0));
    }

    #[test]
    fn many_phones_use_equal_rows() {
        let s = layout(1920.0, 1080.0, &[0.46; 16], 26.0, 8.0);
        assert_eq!(s.len(), 16);
        assert!(inside(&s, 1920.0, 1080.0) && no_overlap(&s, 26.0));
    }

    #[test]
    fn odd_shapes_are_tamed() {
        let s = layout(800.0, 600.0, &[f32::NAN, 0.0, -1.0, 1000.0], 20.0, 8.0);
        assert_eq!(s.len(), 4);
        assert!(inside(&s, 800.0, 600.0));
    }

    #[test]
    fn status_reads_plainly() {
        let mut p = GridPhone {
            serial: "a".into(),
            pid: 1,
            name: "Pixel".into(),
            battery: Some(87),
            charging: false,
            in_group: false,
        };
        assert_eq!(status_text(&p), "87%");
        p.charging = true;
        p.in_group = true;
        assert_eq!(status_text(&p), "87% \u{26A1}  ·  Group");
        p.battery = None;
        assert_eq!(status_text(&p), "Group");
    }
}

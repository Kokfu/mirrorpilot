//! A stand-in for `scrcpy.exe` used for README screenshots and the CLI tests: answers
//! `--version`, otherwise prints what a working scrcpy prints and stays alive (so the app
//! shows the phone as "mirroring") until MirrorPilot stops it. Opens no window.
//! Build: `rustc -O fake_scrcpy.rs -o scrcpy.exe`.
//!
//! `MP_DEMO_SCRCPY_FAIL` makes starts fail the way real scrcpy does, with its real
//! messages, to try MirrorPilot's failure reasons. A comma list of `kind` (every phone) or
//! `serial=kind` (one phone). Kinds:
//!   h265          fails when asked for H.265 (`--video-codec=h265`)
//!   camera        a camera view fails (the phone runs Android 11)
//!   camera_busy   a camera view fails (the camera is in use)
//!   second_screen a second screen is refused
//!   old           this scrcpy doesn't know --new-display / --video-source (scrcpy 2.1)
//!   unauthorized  USB debugging isn't allowed yet
//!   port          the PC port is taken
//!   drop          runs for 3 seconds, then the phone disconnects
//! A failure comes after about 0.8 s, like a real one (scrcpy-server has to start first).
//!
//! `MP_DEMO_SCRCPY_WINDOW=1` also opens a window, as real scrcpy does, showing a made-up
//! home screen (no real phone's screen), so "All phones in one window" can be shown with
//! demo phones. Closing it ends the process, like closing a real mirror window.
//! The window takes clicks like a phone (apps open; Settings > Battery shows the phone's
//! own level; right-click Back, middle-click Home) and also shows the taps, swipes and keys
//! fake_adb gets for it, so Group Control can be seen working. Each touch is drawn as a
//! ring for `MP_DEMO_TAP_MS` (default 700 ms; longer for still pictures).

use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("scrcpy 3.3.1 (demo stand-in)");
        return;
    }
    let serial = args
        .iter()
        .position(|a| a == "-s")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_default();
    let has = |flag: &str| {
        args.iter()
            .any(|a| a == flag || a.starts_with(&format!("{flag}=")))
    };
    let kinds: Vec<String> = std::env::var("MP_DEMO_SCRCPY_FAIL")
        .unwrap_or_default()
        .split(',')
        .filter_map(|item| match item.trim().split_once('=') {
            Some((s, kind)) if s == serial => Some(kind.to_string()),
            Some(_) => None,
            None => Some(item.trim().to_string()),
        })
        .filter(|k| !k.is_empty())
        .collect();
    let wants = |kind: &str| kinds.iter().any(|k| k == kind);

    eprintln!("scrcpy 3.3.1 <https://github.com/Genymobile/scrcpy>");
    if wants("old") && (has("--new-display") || has("--video-source")) {
        let flag = if has("--new-display") {
            "new-display"
        } else {
            "video-source"
        };
        eprintln!("scrcpy.exe: unknown option -- {flag}");
        std::process::exit(1);
    }
    if wants("unauthorized") {
        eprintln!("ERROR: Device is unauthorized:");
        eprintln!("ERROR:     -->   (usb)  {serial:<30}  unauthorized");
        eprintln!("ERROR: A popup should open on the device to request authorization.");
        eprintln!(
            "ERROR: Check the FAQ: <https://github.com/Genymobile/scrcpy/blob/master/FAQ.md>"
        );
        eprintln!("ERROR: Server connection failed");
        std::process::exit(1);
    }
    eprintln!("INFO: ADB device found:");
    eprintln!("INFO:     --> (usb)  {serial:<30}  device  Demo_phone");
    eprintln!("scrcpy-server: 1 file pushed, 0 skipped. 30.2 MB/s (90980 bytes in 0.003s)");
    std::thread::sleep(Duration::from_millis(800));
    if wants("port") {
        eprintln!("adb.exe: error: cannot bind listener: cannot bind to 127.0.0.1:27183: Only one usage of each socket address (protocol/network address/port) is normally permitted. (10048)");
        eprintln!("ERROR: \"adb forward\" returned with value 1");
        eprintln!("ERROR: Could not forward port 27183");
        eprintln!("ERROR: Server connection failed");
        std::process::exit(1);
    }
    let android = if wants("camera") { 11 } else { 14 };
    eprintln!("[server] INFO: Device: [Demo] demo Demo_phone (Android {android})");
    let fail = |lines: &[&str]| -> ! {
        for line in lines {
            eprintln!("{line}");
        }
        eprintln!("INFO: Renderer: direct3d");
        eprintln!("ERROR: Demuxer 'video': stream disabled due to connection error");
        eprintln!("ERROR: Demuxer error");
        std::process::exit(1);
    };
    if has("--video-source") && wants("camera") {
        eprintln!("[server] ERROR: Camera mirroring is not supported before Android 12");
        eprintln!("ERROR: Server connection failed");
        std::process::exit(1);
    }
    if has("--video-source") && wants("camera_busy") {
        fail(&[
            "[server] INFO: Using camera '0'",
            "[server] ERROR: Camera error: 1",
        ]);
    }
    if has("--new-display") && wants("second_screen") {
        fail(&[
            "[server] ERROR: Could not create display",
            "java.lang.SecurityException: Requires CAPTURE_VIDEO_OUTPUT or CAPTURE_SECURE_VIDEO_OUTPUT permission to create a virtual display that is not owned by the caller",
        ]);
    }
    if args.iter().any(|a| a == "--video-codec=h265") && wants("h265") {
        fail(&[
            "[server] ERROR: Could not create default video encoder for h265",
            "List of video encoders:",
            "    --video-codec=h264 --video-encoder=OMX.google.h264.encoder        (hybrid)",
            "[server] ERROR: Exception on thread Thread[video,5,main]",
            "java.lang.IllegalArgumentException: Failed to initialize video/hevc, error 0xfffffffe",
        ]);
    }
    eprintln!("INFO: Renderer: direct3d");
    eprintln!("INFO: Texture: 1080x2400");
    if wants("drop") {
        std::thread::sleep(Duration::from_secs(3));
        eprintln!("WARN: Device disconnected");
        std::process::exit(0);
    }
    #[cfg(windows)]
    if std::env::var("MP_DEMO_SCRCPY_WINDOW").is_ok_and(|v| v == "1") {
        let title = args
            .iter()
            .position(|a| a == "--window-title")
            .and_then(|i| args.get(i + 1).cloned())
            .or_else(|| {
                args.iter()
                    .find_map(|a| a.strip_prefix("--window-title=").map(str::to_string))
            })
            .unwrap_or_else(|| serial.clone());
        demo_window::run(&title, &serial);
        std::process::exit(0);
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// A window with a made-up home screen, for screenshots of the all-phones window.
#[cfg(windows)]
mod demo_window {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type Hwnd = *mut c_void;
    type Hdc = *mut c_void;
    type Hgdi = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    #[repr(C)]
    struct WndClassW {
        style: u32,
        proc_: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
        cls_extra: i32,
        wnd_extra: i32,
        instance: *mut c_void,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }
    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }
    #[repr(C)]
    struct PaintStruct {
        hdc: Hdc,
        erase: i32,
        paint: Rect,
        restore: i32,
        inc_update: i32,
        reserved: [u8; 32],
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(c: *const WndClassW) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: Hwnd, menu: *mut c_void, inst: *mut c_void, param: *mut c_void) -> Hwnd;
        fn DefWindowProcW(h: Hwnd, m: u32, w: usize, l: isize) -> isize;
        fn GetMessageW(m: *mut Msg, h: Hwnd, a: u32, b: u32) -> i32;
        fn TranslateMessage(m: *const Msg) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn BeginPaint(h: Hwnd, p: *mut PaintStruct) -> Hdc;
        fn EndPaint(h: Hwnd, p: *const PaintStruct) -> i32;
        fn GetClientRect(h: Hwnd, r: *mut Rect) -> i32;
        fn FillRect(dc: Hdc, r: *const Rect, b: Hgdi) -> i32;
        fn AdjustWindowRectEx(r: *mut Rect, style: u32, menu: i32, ex: u32) -> i32;
        fn DrawTextW(dc: Hdc, s: *const u16, n: i32, r: *mut Rect, fmt: u32) -> i32;
        fn LoadCursorW(inst: *mut c_void, name: *const u16) -> *mut c_void;
        fn InvalidateRect(h: Hwnd, r: *const Rect, erase: i32) -> i32;
        fn SetTimer(h: Hwnd, id: usize, ms: u32, f: *mut c_void) -> usize;
        fn SetCapture(h: Hwnd) -> Hwnd;
        fn ReleaseCapture() -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(c: u32) -> Hgdi;
        fn DeleteObject(o: Hgdi) -> i32;
        fn SelectObject(dc: Hdc, o: Hgdi) -> Hgdi;
        fn GetStockObject(i: i32) -> Hgdi;
        fn RoundRect(dc: Hdc, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> i32;
        fn CreateFontW(h: i32, w: i32, esc: i32, ori: i32, weight: i32, i: u32, u: u32, s: u32, cs: u32, op: u32, cp: u32, q: u32, pf: u32, face: *const u16) -> Hgdi;
        fn SetBkMode(dc: Hdc, mode: i32) -> i32;
        fn SetTextColor(dc: Hdc, c: u32) -> u32;
        fn CreateCompatibleDC(dc: Hdc) -> Hdc;
        fn CreateCompatibleBitmap(dc: Hdc, w: i32, h: i32) -> Hgdi;
        fn BitBlt(dst: Hdc, x: i32, y: i32, w: i32, h: i32, src: Hdc, sx: i32, sy: i32, rop: u32) -> i32;
        fn DeleteDC(dc: Hdc) -> i32;
        fn CreatePen(style: i32, width: i32, color: u32) -> Hgdi;
        fn Ellipse(dc: Hdc, l: i32, t: i32, r: i32, b: i32) -> i32;
        fn MoveToEx(dc: Hdc, x: i32, y: i32, old: *mut c_void) -> i32;
        fn LineTo(dc: Hdc, x: i32, y: i32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetTickCount() -> u32;
    }

    /// The same file per phone as fake_adb.rs's `input_file`.
    fn input_file(serial: &str) -> std::path::PathBuf {
        let dir = std::env::var_os("MP_DEMO_INPUT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("mirrorpilot-demo-input"));
        let _ = std::fs::create_dir_all(&dir);
        let name: String = serial.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        dir.join(format!("{name}.txt"))
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    const fn rgb(r: u8, g: u8, b: u8) -> u32 {
        r as u32 | (g as u32) << 8 | (b as u32) << 16
    }

    /// Wallpaper colours (top, bottom) per demo phone, so the three look different.
    fn theme(seed: u32) -> ((u8, u8, u8), (u8, u8, u8)) {
        match seed % 3 {
            0 => ((22, 78, 99), (12, 30, 48)),
            1 => ((76, 48, 120), (24, 18, 52)),
            _ => ((150, 74, 40), (46, 24, 30)),
        }
    }

    unsafe fn text(dc: Hdc, s: &str, r: Rect, size: i32, weight: i32, color: u32, fmt: u32) {
        let face = wide("Segoe UI");
        let font = CreateFontW(-size.max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        let w = wide(s);
        let mut r = r;
        DrawTextW(dc, w.as_ptr(), -1, &mut r, fmt | 0x800);
        SelectObject(dc, old);
        DeleteObject(font);
    }

    unsafe fn rounded(dc: Hdc, l: i32, t: i32, r: i32, b: i32, radius: i32, color: u32) {
        let brush = CreateSolidBrush(color);
        let old_b = SelectObject(dc, brush);
        let old_p = SelectObject(dc, GetStockObject(8)); // NULL_PEN
        RoundRect(dc, l, t, r, b, radius, radius);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(brush);
    }

    unsafe fn draw(dc: Hdc, w: i32, h: i32, seed: u32) {
        const CENTER: u32 = 0x1 | 0x4 | 0x20; // DT_CENTER | DT_VCENTER | DT_SINGLELINE
        const LEFT: u32 = 0x4 | 0x20;
        let ((r1, g1, b1), (r2, g2, b2)) = theme(seed);
        let bands = 48;
        for i in 0..bands {
            let mix = |a: u8, b: u8| (a as i32 + (b as i32 - a as i32) * i / (bands - 1)) as u8;
            let brush = CreateSolidBrush(rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2)));
            let r = Rect { l: 0, t: h * i / bands, r: w, b: h * (i + 1) / bands + 1 };
            FillRect(dc, &r, brush);
            DeleteObject(brush);
        }
        SetBkMode(dc, 1); // TRANSPARENT
        let u = w as f32 / 100.0; // 1% of the width
        let px = |f: f32| (f * u) as i32;
        let white = rgb(245, 247, 250);
        // Status bar: time, then signal and battery.
        text(dc, "9:41", Rect { l: px(6.0), t: px(2.0), r: px(40.0), b: px(10.0) }, px(4.2), 600, white, LEFT);
        rounded(dc, px(82.0), px(4.4), px(92.0), px(8.2), px(1.5), rgb(230, 235, 240));
        rounded(dc, px(72.0), px(4.4), px(79.0), px(8.2), px(1.0), rgb(200, 210, 220));
        // Clock and date.
        text(dc, "9:41", Rect { l: 0, t: px(18.0), r: w, b: px(42.0) }, px(20.0), 300, white, CENTER);
        text(dc, "Saturday, 13 December", Rect { l: 0, t: px(41.0), r: w, b: px(49.0) }, px(4.4), 400, rgb(220, 228, 236), CENTER);
        // App grid: 4 columns, 4 rows, made-up names.
        let names = [
            "Mail", "Maps", "Notes", "Music", "Camera", "Photos", "Clock", "Files", "Shop", "Games", "Weather", "Chat",
            "Calendar", "News", "Video", "Settings",
        ];
        let colors = [
            rgb(66, 133, 244), rgb(52, 168, 83), rgb(251, 188, 5), rgb(234, 67, 53), rgb(120, 94, 240), rgb(0, 172, 193),
            rgb(255, 112, 67), rgb(124, 179, 66), rgb(236, 64, 122), rgb(41, 182, 246), rgb(255, 167, 38), rgb(38, 166, 154),
            rgb(92, 107, 192), rgb(239, 83, 80), rgb(171, 71, 188), rgb(120, 144, 156),
        ];
        let top = h as f32 * 0.42;
        let cell = 100.0 / 4.0;
        let icon = 14.0;
        let row_h = (h as f32 * 0.38) / 4.0 / u;
        for (i, name) in names.iter().enumerate() {
            let col = (i % 4) as f32;
            let row = (i / 4) as f32;
            let x = col * cell + (cell - icon) / 2.0;
            let y = top / u + row * row_h;
            let c = colors[(i + seed as usize * 5) % colors.len()];
            rounded(dc, px(x), px(y), px(x + icon), px(y + icon), px(4.5), c);
            text(dc, name, Rect { l: px(col * cell), t: px(y + icon + 1.0), r: px(col * cell + cell), b: px(y + icon + 6.5) }, px(3.0), 400, white, CENTER);
        }
        // Search bar and dock.
        let dock_t = h as f32 * 0.84 / u;
        rounded(dc, px(8.0), px(dock_t), px(92.0), px(dock_t + 10.0), px(10.0), rgb(235, 240, 245));
        text(dc, "Search", Rect { l: px(16.0), t: px(dock_t), r: px(90.0), b: px(dock_t + 10.0) }, px(3.8), 400, rgb(90, 100, 110), LEFT);
        let nav_t = h - px(4.0);
        rounded(dc, px(38.0), nav_t, px(62.0), nav_t + px(1.2), px(1.2), rgb(230, 235, 240));
    }

    static mut SEED: u32 = 0;

    // What the made-up phone shows and the touches drawn over it, so Group Control can be
    // seen working: a click in this window, or a tap fake_adb got for this phone, opens the
    // same app on every phone (Settings, then Battery shows each phone's own level).
    const HOME: i32 = -1;
    const SETTINGS: i32 = 15;
    const BATTERY: i32 = 100;
    static mut SCREEN: i32 = HOME;
    /// How far the Settings list is scrolled, in rows.
    static mut SCROLL: f32 = 0.0;
    /// Touches to draw: (x1, y1, x2, y2 as fractions of the screen, when, how long).
    static mut MARKS: Vec<(f32, f32, f32, f32, u32)> = Vec::new();
    static mut INPUT: Option<std::path::PathBuf> = None;
    static mut OFFSET: u64 = 0;
    static mut DOWN: Option<(i32, i32)> = None;

    // One window thread uses these, never at the same time.
    unsafe fn marks() -> &'static mut Vec<(f32, f32, f32, f32, u32)> {
        &mut *std::ptr::addr_of_mut!(MARKS)
    }

    const SETTINGS_ROWS: [&str; 15] = [
        "Network & internet", "Connected devices", "Apps", "Notifications", "Battery", "Storage",
        "Sound & vibration", "Display", "Wallpaper & style", "Accessibility", "Security & privacy",
        "Location", "Passwords & accounts", "System", "About phone",
    ];
    const APPS: [&str; 16] = [
        "Mail", "Maps", "Notes", "Music", "Camera", "Photos", "Clock", "Files", "Shop", "Games", "Weather", "Chat",
        "Calendar", "News", "Video", "Settings",
    ];

    /// How long a touch stays drawn: `MP_DEMO_TAP_MS` (default 700), longer for still pictures.
    fn mark_ms() -> u32 {
        std::env::var("MP_DEMO_TAP_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(700)
    }

    /// This phone's battery, the same as fake_adb reports: (level, charging).
    unsafe fn battery() -> (u32, bool) {
        match SEED {
            0 => (82, false),
            1 => (64, true),
            _ => (47, false),
        }
    }

    /// The home screen app under (nx, ny), if any; the same grid as `draw`.
    fn app_at(nx: f32, ny: f32, w: i32, h: i32) -> Option<i32> {
        let u = w as f32 / 100.0;
        let (x, y) = (nx * 100.0, ny * h as f32 / u);
        let top = h as f32 * 0.42 / u;
        let row_h = (h as f32 * 0.38) / 4.0 / u;
        for i in 0..16 {
            let (col, row) = ((i % 4) as f32, (i / 4) as f32);
            let ix = col * 25.0 + 5.5;
            let iy = top + row * row_h;
            if x >= ix - 2.0 && x <= ix + 16.0 && y >= iy - 1.0 && y <= iy + 21.0 {
                return Some(i);
            }
        }
        None
    }

    /// Header height and Settings row height, in fractions of the width.
    const HEADER: f32 = 0.25;
    const ROW: f32 = 0.155;

    unsafe fn back() {
        SCREEN = if SCREEN == BATTERY { SETTINGS } else { HOME };
    }

    unsafe fn on_tap(nx: f32, ny: f32, w: i32, h: i32) {
        let wy = ny * h as f32 / w as f32; // y in widths
        if ny > 0.955 {
            SCREEN = HOME;
        } else if SCREEN == HOME {
            if let Some(app) = app_at(nx, ny, w, h) {
                SCREEN = app;
                SCROLL = 0.0;
            }
        } else if wy < HEADER && nx < 0.2 {
            back();
        } else if SCREEN == SETTINGS && wy > HEADER {
            let row = ((wy - HEADER) / ROW + SCROLL) as usize;
            if SETTINGS_ROWS.get(row) == Some(&"Battery") {
                SCREEN = BATTERY;
            }
        }
    }

    unsafe fn on_swipe(x1: f32, y1: f32, x2: f32, y2: f32, w: i32, h: i32) {
        let dy = (y1 - y2) * h as f32 / w as f32; // up = positive, in widths
        if y1 > 0.93 && dy > 0.2 {
            SCREEN = HOME;
        } else if SCREEN == SETTINGS && dy.abs() > (x2 - x1).abs() {
            let max = SETTINGS_ROWS.len() as f32 - ((h as f32 / w as f32 - HEADER) / ROW).floor();
            SCROLL = (SCROLL + dy / ROW).clamp(0.0, max.max(0.0)).round();
        }
    }

    unsafe fn on_line(line: &str, w: i32, h: i32) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let n: Vec<f32> = words.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
        let now = GetTickCount();
        match words.first().copied() {
            Some("tap") if n.len() == 2 => {
                marks().push((n[0], n[1], n[0], n[1], now));
                on_tap(n[0], n[1], w, h);
            }
            Some("swipe") if n.len() == 4 => {
                marks().push((n[0], n[1], n[2], n[3], now));
                on_swipe(n[0], n[1], n[2], n[3], w, h);
            }
            Some("key") => match words.get(1).copied() {
                Some("KEYCODE_HOME") | Some("3") => SCREEN = HOME,
                Some("KEYCODE_BACK") | Some("4") => back(),
                _ => {}
            },
            _ => {}
        }
    }

    /// New lines fake_adb wrote for this phone since the last look.
    unsafe fn read_input(w: i32, h: i32) -> bool {
        use std::io::{Read, Seek, SeekFrom};
        let Some(path) = (*std::ptr::addr_of!(INPUT)).as_ref() else { return false };
        let Ok(mut f) = std::fs::File::open(path) else { return false };
        if f.seek(SeekFrom::Start(OFFSET)).is_err() {
            return false;
        }
        let mut s = String::new();
        if f.read_to_string(&mut s).is_err() {
            return false;
        }
        let Some(end) = s.rfind('\n') else { return false };
        OFFSET += end as u64 + 1;
        for line in s[..end].lines() {
            on_line(line, w, h);
        }
        true
    }

    unsafe fn header(dc: Hdc, w: i32, title: &str, color: u32) {
        const LEFT: u32 = 0x4 | 0x20;
        let px = |f: f32| (f * w as f32 / 100.0) as i32;
        let brush = CreateSolidBrush(color);
        FillRect(dc, &Rect { l: 0, t: 0, r: w, b: px(HEADER * 100.0) }, brush);
        DeleteObject(brush);
        let white = rgb(245, 247, 250);
        text(dc, "9:41", Rect { l: px(6.0), t: px(2.0), r: px(40.0), b: px(10.0) }, px(4.2), 600, white, LEFT);
        text(dc, "\u{2190}", Rect { l: px(5.0), t: px(12.0), r: px(15.0), b: px(23.0) }, px(6.5), 400, white, LEFT);
        text(dc, title, Rect { l: px(17.0), t: px(12.0), r: w, b: px(23.0) }, px(6.0), 600, white, LEFT);
    }

    unsafe fn draw_app(dc: Hdc, w: i32, h: i32) {
        const LEFT: u32 = 0x4 | 0x20 | 0x8000; // DT_END_ELLIPSIS
        let u = w as f32 / 100.0;
        let px = |f: f32| (f * u) as i32;
        let bg = CreateSolidBrush(rgb(246, 247, 250));
        FillRect(dc, &Rect { l: 0, t: 0, r: w, b: h }, bg);
        DeleteObject(bg);
        SetBkMode(dc, 1);
        let ink = rgb(28, 32, 40);
        let grey = rgb(96, 104, 116);
        let accent = rgb(38, 96, 176);
        let (level, charging) = battery();
        let top = px(HEADER * 100.0);
        if SCREEN == BATTERY {
            header(dc, w, "Battery", accent);
            let pct = format!("{level}%");
            text(dc, &pct, Rect { l: px(8.0), t: top + px(8.0), r: w, b: top + px(30.0) }, px(17.0), 300, ink, LEFT);
            let state = if charging { "Charging" } else { "About 1 day left" };
            text(dc, state, Rect { l: px(8.0), t: top + px(30.0), r: w, b: top + px(38.0) }, px(4.6), 400, grey, LEFT);
            let (bt, bb) = (top + px(42.0), top + px(50.0));
            rounded(dc, px(8.0), bt, px(92.0), bb, px(4.0), rgb(218, 223, 230));
            let fill = if charging { rgb(46, 160, 67) } else { accent };
            rounded(dc, px(8.0), bt, px(8.0 + 84.0 * level as f32 / 100.0), bb, px(4.0), fill);
            // Use since the last full charge: a small bar chart, ending at this phone's level.
            text(dc, "Since last full charge", Rect { l: px(8.0), t: top + px(56.0), r: w, b: top + px(63.0) }, px(4.2), 500, ink, LEFT);
            let (ct, cb) = (top + px(66.0), top + px(96.0));
            for i in 0..12 {
                let f = 1.0 - (1.0 - level as f32 / 100.0) * i as f32 / 11.0;
                let l = px(8.0 + i as f32 * 7.0);
                rounded(dc, l, cb - ((cb - ct) as f32 * f) as i32, l + px(5.0), cb, px(1.5), if i == 11 { fill } else { rgb(170, 190, 220) });
            }
            let rows = [("Battery Saver", "Off"), ("Adaptive Battery", "On"), ("Battery percentage", "Shown in the status bar")];
            for (i, (a, b)) in rows.iter().enumerate() {
                let y = top + px(104.0 + i as f32 * ROW * 100.0);
                text(dc, a, Rect { l: px(8.0), t: y, r: px(92.0), b: y + px(8.0) }, px(4.6), 500, ink, LEFT);
                text(dc, b, Rect { l: px(8.0), t: y + px(7.0), r: px(92.0), b: y + px(13.0) }, px(3.6), 400, grey, LEFT);
            }
        } else if SCREEN == SETTINGS {
            header(dc, w, "Settings", accent);
            let icons = [
                rgb(66, 133, 244), rgb(52, 168, 83), rgb(251, 140, 0), rgb(234, 67, 53), rgb(46, 160, 67),
                rgb(120, 94, 240), rgb(0, 172, 193), rgb(255, 112, 67), rgb(236, 64, 122), rgb(41, 121, 255),
                rgb(38, 166, 154), rgb(92, 107, 192), rgb(171, 71, 188), rgb(120, 144, 156), rgb(84, 110, 122),
            ];
            let first = SCROLL as usize;
            for (i, name) in SETTINGS_ROWS.iter().enumerate().skip(first) {
                let y = top + px(((i - first) as f32 * ROW + 0.03) * 100.0);
                if y > h {
                    break;
                }
                rounded(dc, px(7.0), y + px(1.5), px(17.0), y + px(11.5), px(10.0), icons[i]);
                let sub = match *name {
                    "Battery" if charging => format!("{level}% - Charging"),
                    "Battery" => format!("{level}%"),
                    "Network & internet" => "Wi-Fi, mobile, hotspot".to_string(),
                    "Connected devices" => "Bluetooth, pairing".to_string(),
                    "Apps" => "Recent apps, default apps".to_string(),
                    "Notifications" => "History, conversations".to_string(),
                    "Storage" => "38% used".to_string(),
                    "Display" => "Dark theme, font size".to_string(),
                    _ => String::new(),
                };
                let (ty, tb) = if sub.is_empty() { (y, y + px(13.0)) } else { (y, y + px(8.0)) };
                text(dc, name, Rect { l: px(23.0), t: ty, r: px(95.0), b: tb }, px(4.6), 500, ink, LEFT);
                if !sub.is_empty() {
                    text(dc, &sub, Rect { l: px(23.0), t: y + px(7.0), r: px(95.0), b: y + px(13.0) }, px(3.6), 400, grey, LEFT);
                }
            }
        } else {
            let name = APPS.get(SCREEN as usize).copied().unwrap_or("App");
            header(dc, w, name, accent);
            for i in 0..6 {
                let y = top + px(6.0 + i as f32 * 18.0);
                rounded(dc, px(6.0), y, px(94.0), y + px(14.0), px(3.0), rgb(230, 233, 238));
                rounded(dc, px(10.0), y + px(3.0), px(18.0), y + px(11.0), px(8.0), rgb(200, 206, 214));
                rounded(dc, px(22.0), y + px(4.0), px(70.0 - (i % 3) as f32 * 12.0), y + px(6.5), px(2.0), rgb(196, 202, 210));
                rounded(dc, px(22.0), y + px(8.5), px(84.0 - (i % 2) as f32 * 20.0), y + px(10.5), px(2.0), rgb(212, 217, 224));
            }
        }
        let nav_t = h - px(4.0);
        rounded(dc, px(38.0), nav_t, px(62.0), nav_t + px(1.2), px(1.2), rgb(150, 156, 166));
    }

    /// A touch: a ring where the finger went down, a line to where it came up.
    unsafe fn draw_marks(dc: Hdc, w: i32, h: i32) {
        let now = GetTickCount();
        let life = mark_ms();
        marks().retain(|m| now.wrapping_sub(m.4) < life);
        let u = w as f32 / 100.0;
        let null_brush = GetStockObject(5); // NULL_BRUSH
        for &(x1, y1, x2, y2, t) in marks().iter() {
            let grow = (now.wrapping_sub(t) as f32 / 160.0).min(1.0);
            let r = (u * (3.5 + 3.5 * grow)) as i32;
            let (ax, ay) = ((x1 * w as f32) as i32, (y1 * h as f32) as i32);
            let (bx, by) = ((x2 * w as f32) as i32, (y2 * h as f32) as i32);
            for (width, color) in [((u * 2.0) as i32, rgb(20, 24, 32)), ((u * 0.9) as i32, rgb(255, 255, 255))] {
                let pen = CreatePen(0, width.max(1), color);
                let old_p = SelectObject(dc, pen);
                let old_b = SelectObject(dc, null_brush);
                if (ax, ay) != (bx, by) {
                    MoveToEx(dc, ax, ay, null_mut());
                    LineTo(dc, bx, by);
                }
                Ellipse(dc, bx - r, by - r, bx + r, by + r);
                SelectObject(dc, old_b);
                SelectObject(dc, old_p);
                DeleteObject(pen);
            }
        }
    }

    unsafe fn paint(dc: Hdc, w: i32, h: i32) {
        if SCREEN == HOME {
            draw(dc, w, h, SEED);
        } else {
            draw_app(dc, w, h);
        }
        draw_marks(dc, w, h);
    }

    unsafe fn client(hwnd: Hwnd) -> (i32, i32) {
        let mut r = Rect { l: 0, t: 0, r: 0, b: 0 };
        GetClientRect(hwnd, &mut r);
        (r.r.max(1), r.b.max(1))
    }

    fn point(lparam: isize) -> (i32, i32) {
        ((lparam & 0xFFFF) as u16 as i16 as i32, ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32)
    }

    unsafe extern "system" fn proc_(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        match msg {
            0x0014 => 1, // WM_ERASEBKGND: painted in WM_PAINT
            0x0005 => {
                // WM_SIZE
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            0x0113 => {
                // WM_TIMER: taps from Group Control, and touches fading out.
                let (w, h) = client(hwnd);
                if read_input(w, h) || !marks().is_empty() {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            0x0201 => {
                // WM_LBUTTONDOWN: this window's own phone, as scrcpy sends it.
                DOWN = Some(point(lparam));
                SetCapture(hwnd);
                0
            }
            0x0202 => {
                // WM_LBUTTONUP
                ReleaseCapture();
                if let Some((x1, y1)) = (*std::ptr::addr_of_mut!(DOWN)).take() {
                    let (x2, y2) = point(lparam);
                    let (w, h) = client(hwnd);
                    let f = |x: i32, y: i32| ((x as f32 / w as f32).clamp(0.0, 1.0), (y as f32 / h as f32).clamp(0.0, 1.0));
                    let ((a, b), (c, d)) = (f(x1, y1), f(x2, y2));
                    let line = if ((c - a).powi(2) + (d - b).powi(2)).sqrt() < 0.028 {
                        format!("tap {a} {b}")
                    } else {
                        format!("swipe {a} {b} {c} {d}")
                    };
                    on_line(&line, w, h);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            0x0205 | 0x0208 => {
                // WM_RBUTTONUP = Back, WM_MBUTTONUP = Home, as in scrcpy.
                let (w, h) = client(hwnd);
                on_line(if msg == 0x0205 { "key KEYCODE_BACK" } else { "key KEYCODE_HOME" }, w, h);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            0x000F => {
                // WM_PAINT, drawn off screen first so resizing doesn't flicker.
                let mut ps: PaintStruct = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = Rect { l: 0, t: 0, r: 0, b: 0 };
                GetClientRect(hwnd, &mut r);
                let (w, h) = (r.r.max(1), r.b.max(1));
                let mem = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, w, h);
                let old = SelectObject(mem, bmp);
                paint(mem, w, h);
                BitBlt(dc, 0, 0, w, h, mem, 0, 0, 0x00CC0020);
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
                EndPaint(hwnd, &ps);
                0
            }
            0x0002 => {
                // WM_DESTROY
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn run(title: &str, serial: &str) {
        unsafe {
            // fake_adb's three phones get one look each.
            SEED = if serial.ends_with(".41:5555") {
                0
            } else if serial.ends_with(".42:5555") {
                1
            } else {
                2
            };
            // Same shapes as fake_adb's phones: 1080x2340 for the second one, else 1080x2400.
            let (pw, ph) = if serial.ends_with(".42:5555") { (1080, 2340) } else { (1080, 2400) };
            let ch = 760;
            let cw = ch * pw / ph;
            let inst = GetModuleHandleW(null_mut());
            let class = wide("SDL_app");
            let wc = WndClassW {
                style: 0,
                proc_,
                cls_extra: 0,
                wnd_extra: 0,
                instance: inst,
                icon: null_mut(),
                cursor: LoadCursorW(null_mut(), 32512 as *const u16),
                background: null_mut(),
                menu_name: std::ptr::null(),
                class_name: class.as_ptr(),
            };
            RegisterClassW(&wc);
            const STYLE: u32 = 0x10CF_0000; // WS_OVERLAPPEDWINDOW | WS_VISIBLE
            let mut r = Rect { l: 0, t: 0, r: cw, b: ch };
            AdjustWindowRectEx(&mut r, STYLE, 0, 0);
            let x = 80 + SEED as i32 * 380;
            let t = wide(title);
            let hwnd = CreateWindowExW(0, class.as_ptr(), t.as_ptr(), STYLE, x, 60, r.r - r.l, r.b - r.t, null_mut(), null_mut(), inst, null_mut());
            if hwnd.is_null() {
                return;
            }
            // Taps fake_adb gets for this phone from now on (not older ones).
            let path = input_file(serial);
            OFFSET = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            INPUT = Some(path);
            SetTimer(hwnd, 1, 30, null_mut());
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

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
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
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
        DrawTextW(dc, w.as_ptr(), -1, &mut r, fmt);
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

    unsafe extern "system" fn proc_(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        match msg {
            0x0014 => 1, // WM_ERASEBKGND: painted in WM_PAINT
            0x0005 => {
                // WM_SIZE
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
                draw(mem, w, h, SEED);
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
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

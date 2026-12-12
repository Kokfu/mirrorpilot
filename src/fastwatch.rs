//! "Watch picture (fast)" automation step: looks at a phone many times a second for a
//! saved picture and taps it the moment it shows.
//!
//! "Tap picture" asks the phone for a PNG screenshot each time (`adb exec-out screencap -p`),
//! which takes most of a second because the phone has to compress it. This step reads the
//! picture straight from the phone's open mirror window instead (a few milliseconds), and
//! taps through Group Control's fast input (`monkey --port`, about 20 ms) instead of
//! `adb shell input tap`. Without a mirror window it asks the phone for an uncompressed
//! screenshot, which still skips the compression.
//!
//! On a second screen (see `display`) it reads that screen's mirror window and taps with
//! `input -d <id>`: `monkey --port` can't pick a display, so those taps take the slower
//! `input` path (about 100–200 ms instead of 20 ms).

use crate::display::Target;
use crate::imagematch::{self, Gray, Picture, PictureMatch, Prepared, Rgb, Search, Verdict};
use crate::sync::FastInput;
use crate::{active_sessions, find_adb, new_hidden_command, query_screen_size};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// Shortest time between two taps while "keep tapping" is on.
const TAP_GAP: Duration = Duration::from_millis(120);
/// With "keep tapping" on, the step ends once the picture has been gone this long.
const GONE_FOR: Duration = Duration::from_secs(3);
/// Pause between two looks at a mirror window, so many phones don't use a whole CPU core.
const WINDOW_PAUSE: Duration = Duration::from_millis(8);
/// How often to look for a mirror window while there is none (it may open mid-step).
#[cfg(windows)]
const WINDOW_SEARCH_EVERY: Duration = Duration::from_secs(2);
/// After the first look, other sizes are tried one at a time on every this many looks (and
/// only when the usual size misses), so the watch keeps looking quickly.
const OTHER_SIZES_EVERY: u32 = 5;

#[derive(Debug, Clone, Default)]
pub struct WatchReport {
    pub taps: u32,
    /// Looks at the screen in all.
    pub looks: u32,
    /// Looks that came from the mirror window (the rest came over adb).
    pub window_looks: u32,
    /// Why the last adb look didn't come from the mirror window.
    pub adb_reason: Option<&'static str>,
    pub elapsed: Duration,
    pub best_score: f32,
    /// A spot matched but had another colour (with the colour check on).
    pub wrong_colour: bool,
    pub cancelled: bool,
    /// When the first tap was sent.
    pub first_tap_at: Option<Instant>,
    /// Where the last tap went, in phone pixels.
    pub last_spot: Option<(u32, u32)>,
}

impl WatchReport {
    /// Average time between two looks at the screen: how late a tap can be at worst.
    pub fn ms_per_look(&self) -> u32 {
        (self.elapsed.as_millis() / self.looks.max(1) as u128) as u32
    }
}

/// One look at the phone's screen.
struct Look {
    gray: Gray,
    /// The same in colour, when asked for (for the colour check).
    colour: Option<Rgb>,
    /// Phone pixels per picture pixel, across and down.
    scale: (f32, f32),
    from_window: bool,
}

impl Look {
    fn to_phone(&self, x: u32, y: u32) -> (u32, u32) {
        (
            ((x as f32 + 0.5) * self.scale.0) as u32,
            ((y as f32 + 0.5) * self.scale.1) as u32,
        )
    }
}

/// Watches `serial` for `picture` until it's tapped, `timeout` passes or `cancel` is set.
/// With `keep_tapping` it taps every time the picture shows, until it has been gone for a
/// few seconds after the first tap.
pub fn watch_and_tap(
    serial: &str,
    picture: &Gray,
    picture_short_side: Option<u32>,
    timeout: Duration,
    keep_tapping: bool,
    cancel: &AtomicBool,
) -> Result<WatchReport, String> {
    let picture = Picture {
        gray: picture.clone(),
        short_side: picture_short_side,
        colour: None,
        cut: None,
    };
    watch_and_tap_with(serial, &picture, &PictureMatch::default(), timeout, keep_tapping, cancel)
}

/// [`watch_and_tap`] with the step's match strictness, colour check and region. The region
/// is taken on the phone's screen (inside the mirror window's black bars, if any).
pub fn watch_and_tap_with(
    serial: &str,
    picture: &Picture,
    matching: &PictureMatch,
    timeout: Duration,
    keep_tapping: bool,
    cancel: &AtomicBool,
) -> Result<WatchReport, String> {
    let adb = find_adb().ok_or_else(|| "adb not found".to_string())?;
    let target = crate::display::target(serial)?;
    let input = FastInput::hold_on(serial, target.display_id());
    let mut eyes = Eyes::new(serial, &adb, target);
    let started = Instant::now();
    let mut report = WatchReport {
        best_score: -1.0,
        ..Default::default()
    };
    let colour = picture.colour.filter(|_| matching.check_colour);
    // The size it was last found at is tried first; the others now and then.
    let mut size = 1.0f32;
    let mut last_tap: Option<Instant> = None;
    // The picture readied for the current screen size, so it isn't shrunk again every look.
    let mut prepared: Option<Prepared> = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let look = eyes.look(colour.is_some())?;
        report.looks += 1;
        if look.from_window {
            report.window_looks += 1;
        } else {
            report.adb_reason = Some(eyes.why_adb());
        }
        let sizes = sizes_to_try(size, report.looks);
        let verdict = if sizes == [1.0] && matching.region().is_none() && colour.is_none() {
            // The usual case, the whole screen at the expected size: the picture is readied
            // once for this screen size instead of on every look.
            let ready = match &mut prepared {
                Some(p) if p.fits(&look.gray) => p,
                slot => slot.insert(Prepared::new(&picture.gray, picture.short_side, look.gray.w, look.gray.h)),
            };
            let best = imagematch::find_prepared(&look.gray, ready);
            let min_score = matching.threshold();
            Verdict {
                hit: best.filter(|f| f.score >= min_score),
                best,
                wrong_colour: false,
            }
        } else {
            let search = Search {
                min_score: matching.threshold(),
                region: matching.region(),
                scales: &sizes,
                colour: colour.and_then(|want| Some((look.colour.as_ref()?, want))),
            };
            imagematch::look_for(&look.gray, &picture.gray, picture.short_side, &search)
        };
        if let Some(b) = verdict.best {
            report.best_score = report.best_score.max(b.score);
        }
        report.wrong_colour |= verdict.wrong_colour;
        if let Some(f) = verdict.hit {
            size = f.scale;
            if last_tap.is_none_or(|t| t.elapsed() >= TAP_GAP) {
                let (x, y) = look.to_phone(f.x, f.y);
                input.tap(x, y);
                report.taps += 1;
                last_tap = Some(Instant::now());
                report.first_tap_at.get_or_insert(Instant::now());
                report.last_spot = Some((x, y));
                if !keep_tapping {
                    break;
                }
            }
        }
        if keep_tapping && last_tap.is_some_and(|t| t.elapsed() >= GONE_FOR) {
            break;
        }
        if started.elapsed() >= timeout {
            break;
        }
        if look.from_window {
            thread::sleep(WINDOW_PAUSE);
        }
        eyes.recycle(look);
    }
    report.elapsed = started.elapsed();
    Ok(report)
}

/// Sizes to try on look number `look` (from 1): the one it was last found at; on the first
/// look all the others too; and on every [`OTHER_SIZES_EVERY`]th look one other size, in
/// turn, so no single look gets much slower.
fn sizes_to_try(last: f32, look: u32) -> Vec<f32> {
    let others: Vec<f32> = imagematch::SIZES.iter().copied().filter(|&s| s != last).collect();
    let mut sizes = vec![last];
    if look == 1 {
        sizes.extend(others);
    } else if look.is_multiple_of(OTHER_SIZES_EVERY) {
        sizes.push(others[(look / OTHER_SIZES_EVERY) as usize % others.len()]);
    }
    sizes
}

/// Where the screen comes from: the mirror window when it shows the phone's screen,
/// otherwise uncompressed adb screenshots.
struct Eyes {
    serial: String,
    adb: PathBuf,
    #[cfg(windows)]
    window: Option<win::Grabber>,
    /// When the last search for a mirror window ran.
    #[cfg(windows)]
    searched_at: Option<Instant>,
    /// Windows that didn't show the phone's screen: not tried again.
    #[cfg(windows)]
    rejected: Vec<isize>,
    /// Phone screen size (or its second screen's), short side first.
    phone: Option<(u32, u32)>,
    /// Which display is watched (its second screen, or the phone's own).
    target: Target,
    checked: bool,
    /// Why the mirror window wasn't used for the last look.
    why_adb: &'static str,
    /// Memory of a finished look, reused for the next window look.
    spare: Vec<u8>,
}

impl Eyes {
    fn new(serial: &str, adb: &Path, target: Target) -> Self {
        #[cfg(not(windows))]
        let _ = active_sessions;
        let phone = match target.second {
            Some(s) => Some(s.size()),
            None => query_screen_size(serial),
        }
        .map(|(w, h)| (w.min(h), w.max(h)));
        Self {
            serial: serial.to_string(),
            adb: adb.to_path_buf(),
            #[cfg(windows)]
            window: None,
            #[cfg(windows)]
            searched_at: None,
            #[cfg(windows)]
            rejected: Vec::new(),
            phone,
            target,
            checked: false,
            why_adb: "no mirror window open",
            spare: Vec::new(),
        }
    }

    fn why_adb(&self) -> &'static str {
        if cfg!(windows) {
            self.why_adb
        } else {
            "mirror windows are read on Windows only"
        }
    }

    /// Looks for the phone's mirror window when there is none, at most every few seconds.
    #[cfg(windows)]
    fn find_window(&mut self) {
        if self.window.is_some() || self.searched_at.is_some_and(|t| t.elapsed() < WINDOW_SEARCH_EVERY) {
            return;
        }
        self.searched_at = Some(Instant::now());
        let found = active_sessions()
            .into_iter()
            .find(|s| s.serial == self.serial)
            .and_then(|s| win::mirror_window(s.pid).or_else(|| crate::gridview::docked_window(s.pid)))
            .filter(|h| !self.rejected.contains(h));
        if let Some(hwnd) = found {
            self.window = Some(win::Grabber::new(hwnd));
            self.checked = false;
        }
    }

    /// Hands a finished look's memory back for the next look.
    fn recycle(&mut self, look: Look) {
        self.spare = look.gray.px;
    }

    /// One look at the screen, also in colour when `colour` is set.
    fn look(&mut self, colour: bool) -> Result<Look, String> {
        #[cfg(windows)]
        if let Some(look) = self.window_look(colour) {
            return Ok(look);
        }
        let (gray, colour) = adb_screen(
            &self.adb,
            &self.serial,
            self.target.second.map(|s| s.id),
            colour,
        )?;
        Ok(Look {
            gray,
            colour,
            scale: (1.0, 1.0),
            from_window: false,
        })
    }

    /// A look through the mirror window; `None` when it's closed, minimised or doesn't
    /// show the phone's screen (then adb is used).
    #[cfg(windows)]
    fn window_look(&mut self, colour: bool) -> Option<Look> {
        let Some(phone) = self.phone else {
            self.why_adb = "couldn't read the phone's screen size";
            return None;
        };
        if self.target.second_open && self.target.second.is_none() {
            self.why_adb = "the mirror window shows the second screen";
            return None;
        }
        self.find_window();
        let Some(window) = self.window.as_mut() else {
            if self.rejected.is_empty() {
                self.why_adb = "no mirror window open";
            }
            return None;
        };
        let (grabbed, grabbed_colour) = match window.grab(colour) {
            Ok(Some(g)) => g,
            Ok(None) => {
                self.why_adb = "the mirror window is minimised or can't be copied";
                return None;
            }
            Err(()) => {
                self.window = None;
                self.why_adb = "the mirror window closed";
                return None;
            }
        };
        let landscape = grabbed.w > grabbed.h;
        let (pw, ph) = if landscape { (phone.1, phone.0) } else { phone };
        let Some((x, y, w, h)) = content_rect(grabbed.w, grabbed.h, pw, ph) else {
            self.why_adb = "the mirror window is too small";
            return None;
        };
        let mut gray = Gray { w: 0, h: 0, px: std::mem::take(&mut self.spare) };
        grabbed.crop_into(x, y, w, h, &mut gray);
        // The first time, compare with a real screenshot: a mirror showing the camera or a
        // second screen, or a window Windows can't copy (all black), isn't used. A second
        // screen being watched has no adb screenshot to compare with on every Android
        // version: its window is trusted.
        if !self.checked && self.target.second.is_none() {
            if let Ok((real, _)) = adb_screen(&self.adb, &self.serial, None, false) {
                if !same_screen(&gray, &real) {
                    if let Some(w) = self.window.take() {
                        self.rejected.push(w.hwnd());
                    }
                    self.checked = true;
                    self.why_adb = "the mirror window didn't show the phone's screen";
                    return None;
                }
            }
        }
        self.checked = true;
        Some(Look {
            scale: (pw as f32 / w as f32, ph as f32 / h as f32),
            gray,
            colour: grabbed_colour.map(|c| c.crop(x, y, w, h)),
            from_window: true,
        })
    }
}

/// A second screen copied from `serial`'s mirror window as PNG, at `size` (the screen's own
/// pixels, so spots in it are spots on the screen), and whether the copy is all dark
/// (Windows couldn't copy the window, or the screen is empty). `None` without a mirror
/// window to copy (closed or minimised), and off Windows.
pub(crate) fn mirror_png(serial: &str, size: (u32, u32)) -> Option<(Vec<u8>, bool)> {
    #[cfg(windows)]
    {
        let pid = active_sessions()
            .into_iter()
            .find(|s| s.serial == serial)?
            .pid;
        let mut grabber = win::Grabber::new(win::mirror_window(pid)?);
        let (gray, colour) = grabber.grab(true).ok()??;
        let (x, y, w, h) = content_rect(gray.w, gray.h, size.0, size.1)?;
        let dark = gray.crop(x, y, w, h).px.iter().all(|&p| p < 12);
        let rgb = resize_rgb(&colour?.crop(x, y, w, h), size.0, size.1);
        let png = imagematch::encode_png_rgb(&rgb, size.0.min(size.1)).ok()?;
        Some((png, dark))
    }
    #[cfg(not(windows))]
    {
        let _ = (serial, size);
        None
    }
}

/// `c` at `w`×`h`, each new pixel taken from the nearest old one.
#[cfg_attr(not(windows), allow(dead_code))]
fn resize_rgb(c: &Rgb, w: u32, h: u32) -> Rgb {
    if (c.w, c.h) == (w, h) || c.w == 0 || c.h == 0 {
        return c.clone();
    }
    let xs: Vec<usize> = (0..w)
        .map(|x| (x as u64 * c.w as u64 / w as u64) as usize * 3)
        .collect();
    let mut px = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h {
        let row = (y as u64 * c.h as u64 / h as u64) as usize * c.w as usize * 3;
        for &x in &xs {
            px.extend_from_slice(&c.px[row + x..row + x + 3]);
        }
    }
    Rgb::new(w, h, px)
}

/// The part of a `cw`×`ch` mirror window the phone's `pw`×`ph` screen fills: scrcpy keeps
/// the screen's shape and centres it, with black bars when the window has another shape.
pub(crate) fn content_rect(cw: u32, ch: u32, pw: u32, ph: u32) -> Option<(u32, u32, u32, u32)> {
    if cw == 0 || ch == 0 || pw == 0 || ph == 0 {
        return None;
    }
    let scale = (cw as f32 / pw as f32).min(ch as f32 / ph as f32);
    let w = ((pw as f32 * scale).round() as u32).clamp(1, cw);
    let h = ((ph as f32 * scale).round() as u32).clamp(1, ch);
    if w.min(h) < 60 {
        return None;
    }
    Some(((cw - w) / 2, (ch - h) / 2, w, h))
}

/// False when the mirror window clearly shows something other than the phone's screen.
pub(crate) fn same_screen(window: &Gray, real: &Gray) -> bool {
    let (w, h) = if window.w > window.h { (48, 27) } else { (27, 48) };
    let a = window.resize(w, h);
    let b = real.resize(w, h);
    let (ca, cb) = (a.contrast(), b.contrast());
    let dark = |g: &Gray| g.px.iter().all(|&p| p < 12);
    if dark(&a) && !dark(&b) {
        return false;
    }
    if ca < 6.0 || cb < 6.0 {
        // Too plain to tell (a loading screen, say): trust the window.
        return true;
    }
    let n = a.px.len() as f32;
    let ma = a.px.iter().map(|&p| p as f32).sum::<f32>() / n;
    let mb = b.px.iter().map(|&p| p as f32).sum::<f32>() / n;
    let cov = a
        .px
        .iter()
        .zip(&b.px)
        .map(|(&x, &y)| (x as f32 - ma) * (y as f32 - mb))
        .sum::<f32>()
        / n;
    cov / (ca * cb) >= 0.6
}

/// A screenshot over adb in grayscale, and in colour when `colour` is set. The phone's own
/// screen comes raw over USB and as a PNG over Wi-Fi (see [`crate::ShotFormat`]); display
/// `display`, when given, is an uncompressed `screencap -d` (not every Android version can
/// do that for a second screen: Android 11 gives a blank picture).
fn adb_screen(
    adb: &Path,
    serial: &str,
    display: Option<u32>,
    colour: bool,
) -> Result<(Gray, Option<Rgb>), String> {
    let shot = match display {
        None => crate::screenshot_with(adb, serial)?,
        Some(id) => {
            let out = new_hidden_command(adb)
                .args(["-s", serial, "exec-out", "screencap", "-d", &id.to_string()])
                .output()
                .map_err(|e| format!("Failed to capture screen: {e}"))?;
            crate::Screenshot::from_output(crate::ShotFormat::Raw, out, serial)?
        }
    };
    if colour {
        let rgb = shot.rgb()?;
        Ok((rgb.to_gray(), Some(rgb)))
    } else {
        Ok((shot.gray()?, None))
    }
}

/// Reads `screencap`'s raw output: width, height and pixel format (12 bytes, 16 from
/// Android 12 with the colour space), then the pixels.
pub(crate) fn parse_raw_screencap(b: &[u8]) -> Result<Gray, String> {
    parse_raw_screencap_rgb(b).map(|c| c.to_gray())
}

/// [`parse_raw_screencap`] in colour.
pub(crate) fn parse_raw_screencap_rgb(b: &[u8]) -> Result<Rgb, String> {
    let RawHeader { w, h, format, bytes_per_px, header } = raw_screencap_header(b)?;
    let px = &b[header..];
    let rgb: Vec<u8> = match (format, bytes_per_px) {
        (_, 2) => px
            .as_chunks::<2>().0.iter()
            .flat_map(|c| {
                let v = u16::from_le_bytes([c[0], c[1]]) as u32;
                [((v >> 11) & 31) << 3, ((v >> 5) & 63) << 2, (v & 31) << 3].map(|c| c as u8)
            })
            .collect(),
        (5, _) => px.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0]]).collect(),
        _ => px.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect(),
    };
    Ok(Rgb::new(w, h, rgb))
}

/// What `screencap`'s raw header says, once checked against the number of bytes.
pub(crate) struct RawHeader {
    w: u32,
    h: u32,
    format: u32,
    bytes_per_px: usize,
    header: usize,
}

/// Checks a raw `screencap` (width, height, pixel format, maybe a colour space word, then
/// the pixels) without converting the pixels.
pub(crate) fn raw_screencap_header(b: &[u8]) -> Result<RawHeader, String> {
    let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if b.len() < 12 {
        return Err("The phone sent no screen".to_string());
    }
    let (w, h, format) = (word(0), word(4), word(8));
    let bytes_per_px = match format {
        1..=3 | 5 => 4, // RGBA_8888, RGBX_8888, RGB_888 padded, BGRA_8888
        4 => 2,         // RGB_565
        other => return Err(format!("Unknown screen format {other}")),
    };
    let n = (w as usize).checked_mul(h as usize).filter(|&n| n > 0);
    let need = n.and_then(|n| n.checked_mul(bytes_per_px)).ok_or("Empty screen")?;
    let header = match b.len().checked_sub(need) {
        Some(16) => 16,
        Some(12) => 12,
        _ => return Err(format!("Unexpected screen size {w}x{h} for {} bytes", b.len())),
    };
    Ok(RawHeader { w, h, format, bytes_per_px, header })
}

#[cfg(windows)]
mod win {
    use crate::imagematch::{Gray, Rgb};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    };
    use windows_sys::Win32::Storage::Xps::{PrintWindow, PW_CLIENTONLY};
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClientRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
        PW_RENDERFULLCONTENT,
    };

    /// Real pixels while it lives: without it, a program Windows thinks can't handle display
    /// scaling gets window sizes shrunk by the scale (say 150%) while `PrintWindow` still
    /// draws at full size, so the copy shows only the top-left part of the window.
    struct RealPixels(DPI_AWARENESS_CONTEXT);

    impl RealPixels {
        fn new() -> Self {
            Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
        }
    }

    impl Drop for RealPixels {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }

    /// The biggest visible window of the mirror process `pid`.
    pub fn mirror_window(pid: u32) -> Option<isize> {
        struct Ctx {
            pid: u32,
            best: Option<(isize, i64)>,
        }
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != ctx.pid || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut r) != 0 {
                let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
                if ctx.best.is_none_or(|(_, a)| area > a) {
                    ctx.best = Some((hwnd as isize, area));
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

    /// Copies a window's inside, reusing one bitmap while the window keeps its size.
    pub struct Grabber {
        hwnd: isize,
        dc: HDC,
        bitmap: HBITMAP,
        old: HGDIOBJ,
        bits: *const u8,
        size: (u32, u32),
        /// The last copy in grayscale, reused from one copy to the next.
        gray: Gray,
    }

    impl Grabber {
        pub fn hwnd(&self) -> isize {
            self.hwnd
        }

        pub fn new(hwnd: isize) -> Self {
            Self {
                hwnd,
                dc: std::ptr::null_mut(),
                bitmap: std::ptr::null_mut(),
                old: std::ptr::null_mut(),
                bits: std::ptr::null(),
                size: (0, 0),
                gray: Gray { w: 0, h: 0, px: Vec::new() },
            }
        }

        /// `Err` when the window is gone; `Ok(None)` when it can't be copied right now
        /// (minimised, tiny). The copy is in grayscale (kept in this grabber and reused), and
        /// also in colour when `colour` is set.
        pub fn grab(&mut self, colour: bool) -> Result<Option<(&Gray, Option<Rgb>)>, ()> {
            let hwnd = self.hwnd as HWND;
            let _real = RealPixels::new();
            unsafe {
                if IsWindow(hwnd) == 0 {
                    return Err(());
                }
                if IsIconic(hwnd) != 0 {
                    return Ok(None);
                }
                let mut r: RECT = std::mem::zeroed();
                if GetClientRect(hwnd, &mut r) == 0 {
                    return Err(());
                }
                let (w, h) = ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32);
                if w < 60 || h < 60 {
                    return Ok(None);
                }
                if self.size != (w, h) && !self.make_bitmap(w, h) {
                    return Ok(None);
                }
                // PW_RENDERFULLCONTENT copies windows drawn with Direct3D (scrcpy's are), even
                // when other windows cover them.
                if PrintWindow(hwnd, self.dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT) == 0 {
                    return Ok(None);
                }
                GdiFlush();
                let px = std::slice::from_raw_parts(self.bits, (w * h * 4) as usize);
                self.gray.px.clear();
                self.gray.px.extend(
                    px.as_chunks::<4>().0.iter()
                        .map(|c| ((c[2] as u32 * 77 + c[1] as u32 * 150 + c[0] as u32 * 29) >> 8) as u8),
                );
                (self.gray.w, self.gray.h) = (w, h);
                let rgb = colour
                    .then(|| Rgb::new(w, h, px.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0]]).collect()));
                Ok(Some((&self.gray, rgb)))
            }
        }

        unsafe fn make_bitmap(&mut self, w: u32, h: u32) -> bool {
            self.free();
            let screen = GetDC(std::ptr::null_mut());
            self.dc = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if self.dc.is_null() {
                return false;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            self.bitmap = CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if self.bitmap.is_null() || bits.is_null() {
                self.free();
                return false;
            }
            self.old = SelectObject(self.dc, self.bitmap);
            self.bits = bits as *const u8;
            self.size = (w, h);
            true
        }

        fn free(&mut self) {
            unsafe {
                if !self.dc.is_null() {
                    if !self.old.is_null() {
                        SelectObject(self.dc, self.old);
                    }
                    if !self.bitmap.is_null() {
                        DeleteObject(self.bitmap);
                    }
                    DeleteDC(self.dc);
                }
            }
            self.dc = std::ptr::null_mut();
            self.bitmap = std::ptr::null_mut();
            self.old = std::ptr::null_mut();
            self.bits = std::ptr::null();
            self.size = (0, 0);
        }
    }

    impl Drop for Grabber {
        fn drop(&mut self) {
            self.free();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_pictures_are_resized() {
        // 2×1 red, blue to 4×2: each pixel doubled across and down.
        let c = Rgb::new(2, 1, vec![255, 0, 0, 0, 0, 255]);
        let big = resize_rgb(&c, 4, 2);
        assert_eq!((big.w, big.h), (4, 2));
        let red_blue = [255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255];
        assert_eq!(big.px[..12], red_blue);
        assert_eq!(big.px[12..], red_blue);
        assert_eq!(resize_rgb(&big, 2, 1), c);
    }

    #[test]
    fn screen_area_inside_a_mirror_window() {
        // Window the same shape as the phone: all of it.
        assert_eq!(content_rect(360, 800, 1080, 2400), Some((0, 0, 360, 800)));
        // Window wider than the phone: black bars left and right.
        assert_eq!(content_rect(500, 800, 1080, 2400), Some((70, 0, 360, 800)));
        // Window taller: bars top and bottom.
        assert_eq!(content_rect(360, 900, 1080, 2400), Some((0, 50, 360, 800)));
        // Too small to use.
        assert_eq!(content_rect(40, 80, 1080, 2400), None);
    }

    fn raw(w: u32, h: u32, format: u32, header: usize, px: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(format.to_le_bytes());
        b.resize(header, 0);
        b.extend_from_slice(px);
        b
    }

    #[test]
    fn raw_screenshots_are_read() {
        // 2×1: red, white. Android 12+ header (16 bytes).
        let g = parse_raw_screencap(&raw(2, 1, 1, 16, &[255, 0, 0, 255, 255, 255, 255, 255])).unwrap();
        assert_eq!((g.w, g.h), (2, 1));
        assert_eq!(g.px, vec![76, 255]);
        // Older header (12 bytes), BGRA: blue in the first byte.
        let g = parse_raw_screencap(&raw(1, 1, 5, 12, &[255, 0, 0, 255])).unwrap();
        assert_eq!(g.px, vec![28]);
        // RGB_565 white.
        let g = parse_raw_screencap(&raw(1, 1, 4, 12, &[0xff, 0xff])).unwrap();
        assert!(g.px[0] > 240);
        // Wrong length.
        assert!(parse_raw_screencap(&raw(2, 2, 1, 12, &[0; 7])).is_err());
        assert!(parse_raw_screencap(&[1, 2, 3]).is_err());
    }

    #[test]
    fn a_window_showing_something_else_is_not_used() {
        let stripes = |flip: bool| {
            let px = (0..27 * 48)
                .map(|i| if ((i / 27) % 8 < 4) ^ flip { 230 } else { 20 })
                .collect();
            Gray::new(27, 48, px)
        };
        let black = Gray::new(27, 48, vec![0; 27 * 48]);
        assert!(same_screen(&stripes(false), &stripes(false)));
        assert!(!same_screen(&stripes(true), &stripes(false)));
        assert!(!same_screen(&black, &stripes(false)), "a black copy of a lit screen");
        assert!(same_screen(&black, &black), "a black screen is just black");
    }

    #[test]
    fn spots_map_back_to_phone_pixels() {
        let look = Look {
            gray: Gray::new(1, 1, vec![0]),
            colour: None,
            scale: (3.0, 3.0),
            from_window: true,
        };
        assert_eq!(look.to_phone(0, 0), (1, 1));
        assert_eq!(look.to_phone(359, 799), (1078, 2398));
    }

    #[test]
    fn other_sizes_are_tried_only_now_and_then() {
        assert_eq!(sizes_to_try(1.0, 1), imagematch::SIZES.to_vec(), "all on the first look");
        assert_eq!(sizes_to_try(1.0, 2), vec![1.0]);
        assert_eq!(sizes_to_try(1.0, OTHER_SIZES_EVERY - 1), vec![1.0]);
        // Then one other size at a time, each in turn.
        let others: Vec<f32> = (1..=4).map(|i| sizes_to_try(1.0, i * OTHER_SIZES_EVERY)[1]).collect();
        assert_eq!(sizes_to_try(1.0, OTHER_SIZES_EVERY).len(), 2);
        let mut sorted = others.clone();
        sorted.sort_by(f32::total_cmp);
        assert_eq!(sorted, vec![0.8, 0.9, 1.1, 1.25], "{others:?}");
        // Found at 0.8 once: 0.8 goes first from then on, and 1.0 is among the others.
        assert_eq!(sizes_to_try(0.8, 3), vec![0.8]);
        let others: Vec<f32> = (1..=4).map(|i| sizes_to_try(0.8, i * OTHER_SIZES_EVERY)[1]).collect();
        assert!(others.contains(&1.0) && !others.contains(&0.8), "{others:?}");
    }

    #[test]
    fn raw_screenshots_are_read_in_colour() {
        let c = parse_raw_screencap_rgb(&raw(2, 1, 1, 16, &[255, 0, 0, 255, 10, 20, 30, 255])).unwrap();
        assert_eq!(c.px, vec![255, 0, 0, 10, 20, 30]);
        // BGRA: blue first.
        let c = parse_raw_screencap_rgb(&raw(1, 1, 5, 12, &[255, 0, 0, 255])).unwrap();
        assert_eq!(c.px, vec![0, 0, 255]);
        // RGB_565 pure red.
        let c = parse_raw_screencap_rgb(&raw(1, 1, 4, 12, &0xf800u16.to_le_bytes())).unwrap();
        assert_eq!(c.px, vec![248, 0, 0]);
        assert_eq!(c.to_gray(), parse_raw_screencap(&raw(1, 1, 4, 12, &0xf800u16.to_le_bytes())).unwrap());
    }

    /// What the other sizes, the region and the colour check cost a watch per look, with no
    /// phone: `cargo test --release match_cost_per_look -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn match_cost_per_look() {
        let noise = |w: u32, h: u32, seed: u32| {
            let mut s = seed;
            let px = (0..w * h)
                .map(|i| {
                    s = s.wrapping_mul(1103515245).wrapping_add(12345);
                    // Blocks of detail like a real screen, plus noise.
                    (((i % w) / 24 + (i / w) / 24) % 3 * 70) as u8 + ((s >> 16) % 30) as u8
                })
                .collect();
            Gray::new(w, h, px)
        };
        // A picture that isn't on the screen (diagonal stripes): the worst case, every size
        // is searched.
        let picture = Gray::new(150, 100, (0..150 * 100u32).map(|i| ((i % 150 + 2 * (i / 150)) / 13 % 2 * 150 + 40) as u8).collect());
        let time = |n: u32, f: &dyn Fn()| {
            let t = Instant::now();
            for _ in 0..n {
                f();
            }
            t.elapsed().as_secs_f64() * 1000.0 / n as f64
        };
        for (w, h, what) in [(432u32, 960u32, "mirror window content"), (1080, 2400, "adb screenshot")] {
            let screen = noise(w, h, 7);
            let run = |scales: &[f32], region: Option<[f32; 4]>| {
                let s = Search { min_score: 0.8, region, scales, colour: None };
                imagematch::look_for(&screen, &picture, Some(1080), &s);
            };
            let s = Search { min_score: 0.8, region: None, scales: &imagematch::SIZES, colour: None };
            assert_eq!(imagematch::look_for(&screen, &picture, Some(1080), &s).hit, None);
            let one = time(20, &|| run(&[1.0], None));
            let two = time(20, &|| run(&[1.0, 1.25], None));
            let all = time(20, &|| run(&imagematch::SIZES, None));
            let half = time(20, &|| run(&[1.0], Some([0.0, 0.5, 1.0, 1.0])));
            let n = OTHER_SIZES_EVERY as f64;
            let avg = (one * (n - 1.0) + two) / n;
            // The colour copy a look makes with the colour check on (window: BGRA to RGB, then the crop).
            let bgra = vec![128u8; (w * h * 4) as usize];
            let colour = time(20, &|| {
                let c = Rgb::new(w, h, bgra.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0]]).collect());
                std::hint::black_box(c.crop(0, 0, w, h));
            });
            println!(
                "{what} {w}x{h}: one size {one:.1} ms, all {} sizes (Tap picture, first watch look) {all:.1} ms, \
                 one more every {OTHER_SIZES_EVERY} looks {two:.1} ms, watch average {avg:.1} ms (+{:.0}%), \
                 bottom half only {half:.1} ms, colour copy {colour:.1} ms",
                imagematch::SIZES.len(),
                (avg / one - 1.0) * 100.0,
            );
        }
    }

    /// Needs a phone, ideally with its mirror open:
    /// `$env:MP_TEST_SERIAL="192.168.1.50:5555"; cargo test --release look_speed -- --ignored --nocapture`.
    /// Only looks at the screen, never taps.
    #[test]
    #[ignore]
    fn look_speed_on_a_phone() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        let adb = find_adb().expect("adb");
        let time = |n: u32, mut f: Box<dyn FnMut() + '_>| {
            let t = Instant::now();
            for _ in 0..n {
                f();
            }
            t.elapsed().as_millis() as u32 / n
        };
        let png_ms = time(3, Box::new(|| {
            let png = crate::screenshot_png(&serial).unwrap();
            imagematch::decode_png_gray(&png).unwrap();
        }));
        let raw_ms = time(5, Box::new(|| {
            adb_screen(&adb, &serial, None, false).unwrap();
        }));
        let mut eyes = Eyes::new(&serial, &adb, crate::display::target(&serial).unwrap());
        let first = eyes.look(false).unwrap(); // also checks the window against a real screenshot
        if let Ok(path) = std::env::var("MP_TEST_DUMP") {
            let g = &first.gray;
            std::fs::write(&path, imagematch::encode_png_gray(g, g.w.min(g.h)).unwrap()).unwrap();
            println!("saved a look ({}x{}, from window: {}) to {path}", g.w, g.h, first.from_window);
        }
        let mut window_looks = 0;
        let look_ms = time(30, Box::new(|| {
            if eyes.look(false).unwrap().from_window {
                window_looks += 1;
            }
        }));
        // Cut a piece out of one look and find it in the next: what a watch does each time.
        let g = &first.gray;
        let (pw, ph) = (g.w / 5, g.w / 5);
        // The most detailed spot on a grid, so the piece isn't plain background.
        let (px, py) = (0..4)
            .flat_map(|i| (0..8).map(move |j| (i * (g.w - pw) / 3, j * (g.h - ph) / 7)))
            .max_by(|a, b| g.crop(a.0, a.1, pw, ph).contrast().total_cmp(&g.crop(b.0, b.1, pw, ph).contrast()))
            .unwrap();
        let piece = g.crop(px, py, pw, ph);
        println!("piece contrast {:.1}", piece.contrast());
        let next = eyes.look(false).unwrap();
        let t = Instant::now();
        let found = imagematch::find(&next.gray, &piece, Some(g.w.min(g.h)));
        let find_ms = t.elapsed().as_millis();
        println!(
            "{serial}: PNG screenshot (Tap picture) {png_ms} ms | raw adb {raw_ms} ms | \
             watch look {look_ms} ms ({window_looks}/30 from the mirror window, {}x{}) | \
             match {find_ms} ms, {found:?} (cut at centre {}, {}), tap would go to {:?}",
            next.gray.w,
            next.gray.h,
            px + pw / 2,
            py + ph / 2,
            found.map(|f| next.to_phone(f.x, f.y)),
        );
    }

    /// Saves what the mirror window copy looks like: `MP_TEST_SERIAL`, `MP_TEST_DUMP`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn dump_mirror_window() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        let path = std::env::var("MP_TEST_DUMP").expect("set MP_TEST_DUMP");
        let pid = active_sessions().into_iter().find(|s| s.serial == serial).expect("no mirror").pid;
        let hwnd = win::mirror_window(pid).expect("no window");
        let mut g = win::Grabber::new(hwnd);
        let t = Instant::now();
        let (gray, _) = g.grab(false).unwrap().expect("not copied");
        println!("pid {pid} hwnd {hwnd:#x}: {}x{} in {} ms, contrast {:.1}", gray.w, gray.h, t.elapsed().as_millis(), gray.contrast());
        std::fs::write(&path, imagematch::encode_png_gray(gray, gray.w.min(gray.h)).unwrap()).unwrap();
    }

    fn adb_shell(serial: &str, cmd: &str) -> String {
        let adb = find_adb().expect("adb");
        let out = crate::new_hidden_command(&adb)
            .args(["-s", serial, "shell", cmd])
            .output()
            .expect("adb shell");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Saves a piece of the phone's screen as a picture:
    /// `$env:MP_TEST_SERIAL=...; $env:MP_TEST_CUT="x,y,w,h"; $env:MP_TEST_PICTURE="C:\...\piece.png"`.
    #[test]
    #[ignore]
    fn cut_test_picture() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        let rect: Vec<u32> = std::env::var("MP_TEST_CUT")
            .expect("set MP_TEST_CUT")
            .split(',')
            .map(|v| v.trim().parse().unwrap())
            .collect();
        let path = std::env::var("MP_TEST_PICTURE").expect("set MP_TEST_PICTURE");
        let (screen, _) = imagematch::decode_png_gray(&crate::screenshot_png(&serial).unwrap()).unwrap();
        let piece = screen.crop(rect[0], rect[1], rect[2], rect[3]);
        let png = imagematch::encode_png_gray(&piece, screen.w.min(screen.h)).unwrap();
        std::fs::write(&path, png).unwrap();
        println!("saved {}x{} (contrast {:.1}) to {path}", piece.w, piece.h, piece.contrast());
    }

    /// TAPS. For an emulator or a spare phone with its mirror open: shows Android's
    /// Date & time screen for a moment at a random time, and the watch must tap the
    /// "Use network-provided time" switch (`MP_TEST_PICTURE`, cut with `cut_test_picture`)
    /// before it goes away. A tap that lands flips the setting, which is put back after.
    /// `$env:MP_TEST_SHOW_MS="700"` sets how long the screen shows.
    #[test]
    #[ignore]
    fn catch_a_brief_target() {
        let serial = std::env::var("MP_TEST_SERIAL").expect("set MP_TEST_SERIAL");
        let path = std::env::var("MP_TEST_PICTURE").expect("set MP_TEST_PICTURE");
        let show_ms: u64 = std::env::var("MP_TEST_SHOW_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(700);
        let (picture, short) = imagematch::decode_png_gray(&std::fs::read(&path).unwrap()).unwrap();
        let original = adb_shell(&serial, "settings get global auto_time");
        let mut caught = 0;
        let rounds = 5u32;
        for round in 0..rounds {
            adb_shell(&serial, "input keyevent HOME");
            thread::sleep(Duration::from_millis(800));
            let before = adb_shell(&serial, "settings get global auto_time");
            let cancel = AtomicBool::new(false);
            let (report, shown_at) = thread::scope(|scope| {
                let shower = scope.spawn(|| {
                    thread::sleep(Duration::from_millis(1200 + 450 * round as u64));
                    adb_shell(&serial, "am start -W -a android.settings.DATE_SETTINGS");
                    let shown = Instant::now();
                    thread::sleep(Duration::from_millis(show_ms));
                    adb_shell(&serial, "input keyevent HOME");
                    shown
                });
                let report = watch_and_tap(&serial, &picture, short, Duration::from_secs(8), false, &cancel);
                (report.unwrap(), shower.join().unwrap())
            });
            thread::sleep(Duration::from_millis(400));
            let after = adb_shell(&serial, "settings get global auto_time");
            let flipped = before != after;
            caught += flipped as u32;
            let reaction = report
                .first_tap_at
                .map(|t| format!("{} ms", t.saturating_duration_since(shown_at).as_millis()))
                .unwrap_or_else(|| "no tap".to_string());
            println!(
                "round {}: shown {show_ms} ms -> tap sent {reaction} after the screen was up, at {:?}; \
                 setting flipped: {flipped}; best match {:.2}; looked every ~{} ms ({}/{} via mirror window)",
                round + 1,
                report.last_spot,
                report.best_score,
                report.ms_per_look(),
                report.window_looks,
                report.looks,
            );
        }
        adb_shell(&serial, &format!("settings put global auto_time {original}"));
        adb_shell(&serial, "input keyevent HOME");
        println!("caught {caught}/{rounds}");
        assert!(caught > 0);
    }
}

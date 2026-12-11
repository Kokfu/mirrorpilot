//! "Tap picture" automation step: find a small saved picture on a phone's screen.
//!
//! Pictures are grayscale PNGs in the data folder's `pictures` folder. Matching is
//! zero-mean normalised cross-correlation on a shrunken copy of the screen, first at a coarse
//! scale over the whole screen, then refined around the best few spots. A tEXt note in each
//! picture records the screen it came from, so it is rescaled for phones with a different
//! resolution. The only image code is the PNG decoder eframe already links.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Lowest similarity (−1..1) that counts as "found".
pub const MATCH_THRESHOLD: f32 = 0.80;
const SHORT_SIDE_KEY: &str = "mirrorpilot-screen-short-side";
/// Screens are shrunk so their short side is about this many pixels before searching.
const WORK_SHORT_SIDE: u32 = 288;
/// Smallest template side (in shrunk pixels) worth searching for.
const MIN_TEMPLATE_SIDE: u32 = 6;

#[derive(Debug, Clone, PartialEq)]
pub struct Gray {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    /// Centre of the match, in screen pixels.
    pub x: u32,
    pub y: u32,
    pub score: f32,
}

impl Gray {
    pub fn new(w: u32, h: u32, px: Vec<u8>) -> Self {
        debug_assert_eq!(px.len(), (w * h) as usize);
        Self { w, h, px }
    }

    fn at(&self, x: u32, y: u32) -> u8 {
        self.px[(y * self.w + x) as usize]
    }

    /// The part of the picture inside the rectangle, clamped to the picture.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Gray {
        let x = x.min(self.w);
        let y = y.min(self.h);
        let w = w.min(self.w - x);
        let h = h.min(self.h - y);
        let mut px = Vec::with_capacity((w * h) as usize);
        for row in y..y + h {
            let start = (row * self.w + x) as usize;
            px.extend_from_slice(&self.px[start..start + w as usize]);
        }
        Gray::new(w, h, px)
    }

    /// Resizes by averaging the source pixels under each new pixel (nearest when enlarging).
    pub fn resize(&self, w: u32, h: u32) -> Gray {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.w, self.h) {
            return self.clone();
        }
        let span = |d: u32, dst: u32, src: u32| {
            let a = (d as u64 * src as u64 / dst as u64) as u32;
            let b = (((d + 1) as u64 * src as u64 / dst as u64) as u32).max(a + 1).min(src);
            (a.min(src - 1), b)
        };
        let mut px = Vec::with_capacity((w * h) as usize);
        for dy in 0..h {
            let (y0, y1) = span(dy, h, self.h);
            for dx in 0..w {
                let (x0, x1) = span(dx, w, self.w);
                let mut sum = 0u32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        sum += self.at(x, y) as u32;
                    }
                }
                px.push((sum / ((y1 - y0) * (x1 - x0))) as u8);
            }
        }
        Gray::new(w, h, px)
    }

    /// Standard deviation of the brightness; a near-flat picture can't be found reliably.
    pub fn contrast(&self) -> f32 {
        let n = self.px.len().max(1) as f64;
        let mean = self.px.iter().map(|&p| p as f64).sum::<f64>() / n;
        let var = self.px.iter().map(|&p| (p as f64 - mean).powi(2)).sum::<f64>() / n;
        var.sqrt() as f32
    }
}

/// Decodes a PNG to 8-bit RGBA (for showing it) as (width, height, pixels).
pub fn decode_png_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h, channels, buf) = decode(bytes)?;
    let n = (w * h) as usize;
    let rgba: Vec<u8> = match channels {
        1 => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        2 => buf.as_chunks::<2>().0.iter().flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        3 => buf.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        _ => buf,
    };
    if rgba.len() != n * 4 {
        return Err("Unexpected picture size".to_string());
    }
    Ok((w, h, rgba))
}

/// Shrinks an RGBA picture to fit inside `max_w` × `max_h` (keeping its shape), averaging pixels.
pub fn shrink_rgba(w: u32, h: u32, rgba: &[u8], max_w: u32, max_h: u32) -> (u32, u32, Vec<u8>) {
    let f = (max_w as f32 / w as f32).min(max_h as f32 / h as f32).min(1.0);
    let (nw, nh) = (((w as f32 * f).round() as u32).max(1), ((h as f32 * f).round() as u32).max(1));
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for dy in 0..nh {
        let y0 = dy * h / nh;
        let y1 = ((dy + 1) * h / nh).max(y0 + 1).min(h);
        for dx in 0..nw {
            let x0 = dx * w / nw;
            let x1 = ((dx + 1) * w / nw).max(x0 + 1).min(w);
            let mut acc = [0u32; 4];
            for y in y0..y1 {
                let row = (y * w) as usize * 4;
                for x in x0..x1 {
                    let i = row + x as usize * 4;
                    for c in 0..4 {
                        acc[c] += rgba[i + c] as u32;
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            out.extend(acc.iter().map(|v| (v / n) as u8));
        }
    }
    (nw, nh, out)
}

/// Decodes a PNG to grayscale, with the screen short side it was taken from, if recorded.
pub fn decode_png_gray(bytes: &[u8]) -> Result<(Gray, Option<u32>), String> {
    let mut dec = png::Decoder::new(Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| format!("Not a readable PNG: {e}"))?;
    let short_side = reader
        .info()
        .uncompressed_latin1_text
        .iter()
        .find(|t| t.keyword == SHORT_SIDE_KEY)
        .and_then(|t| t.text.trim().parse::<u32>().ok());
    let (w, h, channels, buf) = read_frame(&mut reader)?;
    let px: Vec<u8> = match channels {
        1 => buf,
        2 => buf.as_chunks::<2>().0.iter().map(|c| c[0]).collect(),
        c => buf
            .chunks_exact(c)
            .map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8)
            .collect(),
    };
    Ok((Gray::new(w, h, px), short_side))
}

type Frame = (u32, u32, usize, Vec<u8>);

fn read_frame(reader: &mut png::Reader<Cursor<&[u8]>>) -> Result<Frame, String> {
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "Picture too large".to_string())?;
    let mut buf = vec![0u8; size];
    let out = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("Couldn't read the picture: {e}"))?;
    buf.truncate(out.buffer_size());
    let channels = out.color_type.samples();
    Ok((out.width, out.height, channels, buf))
}

fn decode(bytes: &[u8]) -> Result<Frame, String> {
    let mut dec = png::Decoder::new(Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| format!("Not a readable PNG: {e}"))?;
    read_frame(&mut reader)
}

/// Encodes a grayscale picture as PNG, noting the short side of the screen it came from.
pub fn encode_png_gray(g: &Gray, screen_short_side: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, g.w, g.h);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        enc.add_text_chunk(SHORT_SIDE_KEY.to_string(), screen_short_side.to_string())
            .map_err(|e| e.to_string())?;
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&g.px).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Similarity of `t` (with precomputed mean / norm) at (`x`, `y`) in `s`, using integral images.
fn zncc_at(s: &Gray, ii: &Integral, t: &Gray, t_mean: f32, t_norm: f32, x: u32, y: u32) -> f32 {
    let n = (t.w * t.h) as f64;
    let (sum, sq) = ii.window(x, y, t.w, t.h);
    let s_var = sq - sum * sum / n;
    if s_var <= 1e-6 || t_norm <= 1e-6 {
        return -1.0;
    }
    let mut cross = 0i64;
    for ty in 0..t.h {
        let srow = ((y + ty) * s.w + x) as usize;
        let trow = (ty * t.w) as usize;
        let sp = &s.px[srow..srow + t.w as usize];
        let tp = &t.px[trow..trow + t.w as usize];
        for i in 0..t.w as usize {
            cross += sp[i] as i64 * tp[i] as i64;
        }
    }
    let num = cross as f64 - t_mean as f64 * sum;
    (num / (s_var.sqrt() * t_norm as f64)) as f32
}

struct Integral {
    w: usize,
    sum: Vec<f64>,
    sq: Vec<f64>,
}

impl Integral {
    fn new(g: &Gray) -> Self {
        let w = g.w as usize + 1;
        let h = g.h as usize + 1;
        let mut sum = vec![0f64; w * h];
        let mut sq = vec![0f64; w * h];
        for y in 0..g.h as usize {
            let (mut rs, mut rq) = (0f64, 0f64);
            for x in 0..g.w as usize {
                let p = g.px[y * g.w as usize + x] as f64;
                rs += p;
                rq += p * p;
                sum[(y + 1) * w + x + 1] = sum[y * w + x + 1] + rs;
                sq[(y + 1) * w + x + 1] = sq[y * w + x + 1] + rq;
            }
        }
        Self { w, sum, sq }
    }

    fn window(&self, x: u32, y: u32, w: u32, h: u32) -> (f64, f64) {
        let (x0, y0, x1, y1) = (x as usize, y as usize, (x + w) as usize, (y + h) as usize);
        let at = |v: &Vec<f64>, x: usize, y: usize| v[y * self.w + x];
        let f = |v: &Vec<f64>| at(v, x1, y1) - at(v, x0, y1) - at(v, x1, y0) + at(v, x0, y0);
        (f(&self.sum), f(&self.sq))
    }
}

fn stats(t: &Gray) -> (f32, f32) {
    let n = (t.w * t.h) as f64;
    let mean = t.px.iter().map(|&p| p as f64).sum::<f64>() / n;
    let norm = t.px.iter().map(|&p| (p as f64 - mean).powi(2)).sum::<f64>().sqrt();
    (mean as f32, norm as f32)
}

/// Best `keep` non-overlapping spots of `t` in `s` (top-left corners), best first.
fn search(s: &Gray, t: &Gray, keep: usize) -> Vec<(u32, u32, f32)> {
    if t.w > s.w || t.h > s.h {
        return Vec::new();
    }
    let ii = Integral::new(s);
    let (mean, norm) = stats(t);
    let mut best: Vec<(u32, u32, f32)> = Vec::new();
    for y in 0..=s.h - t.h {
        for x in 0..=s.w - t.w {
            let sc = zncc_at(s, &ii, t, mean, norm, x, y);
            if best.len() == keep && sc <= best[keep - 1].2 {
                continue;
            }
            // Keep spots apart: replace a nearby weaker spot instead of adding a twin.
            let near = best.iter().position(|&(bx, by, _)| {
                bx.abs_diff(x) < t.w.max(2) / 2 && by.abs_diff(y) < t.h.max(2) / 2
            });
            match near {
                Some(i) if best[i].2 >= sc => continue,
                Some(i) => {
                    best.remove(i);
                }
                None if best.len() == keep => {
                    best.pop();
                }
                None => {}
            }
            let pos = best.iter().position(|b| b.2 < sc).unwrap_or(best.len());
            best.insert(pos, (x, y, sc));
        }
    }
    best
}

/// Best score of `t` in `s` near (`cx`, `cy`) (top-left), within `radius` pixels.
fn refine(s: &Gray, t: &Gray, cx: u32, cy: u32, radius: u32) -> Option<(u32, u32, f32)> {
    if t.w > s.w || t.h > s.h {
        return None;
    }
    let ii = Integral::new(s);
    let (mean, norm) = stats(t);
    let mut best: Option<(u32, u32, f32)> = None;
    for y in cy.saturating_sub(radius)..=(cy + radius).min(s.h - t.h) {
        for x in cx.saturating_sub(radius)..=(cx + radius).min(s.w - t.w) {
            let sc = zncc_at(s, &ii, t, mean, norm, x, y);
            if best.is_none_or(|b| sc > b.2) {
                best = Some((x, y, sc));
            }
        }
    }
    best
}

/// Finds `picture` on `screen`. `picture_screen_short_side` is the short side of the screen
/// the picture was cut from (to rescale it for this phone). Returns the best spot, found or not.
pub fn find(screen: &Gray, picture: &Gray, picture_screen_short_side: Option<u32>) -> Option<Found> {
    let screen_short = screen.w.min(screen.h).max(1);
    let to_screen = picture_screen_short_side
        .filter(|&s| s > 0)
        .map(|s| screen_short as f32 / s as f32)
        .unwrap_or(1.0);
    // Shrink so the screen's short side is ~WORK_SHORT_SIDE, but keep the picture big enough.
    let pic_short = (picture.w.min(picture.h) as f32 * to_screen).max(1.0);
    let mut work = (WORK_SHORT_SIDE as f32 / screen_short as f32).min(1.0);
    if pic_short * work < (MIN_TEMPLATE_SIDE * 2) as f32 {
        work = ((MIN_TEMPLATE_SIDE * 2) as f32 / pic_short).min(1.0);
    }
    let size = |v: u32, f: f32| ((v as f32 * f).round() as u32).max(1);
    let s1 = screen.resize(size(screen.w, work), size(screen.h, work));
    let t1 = picture.resize(
        size(picture.w, to_screen * work),
        size(picture.h, to_screen * work),
    );
    if t1.w > s1.w || t1.h > s1.h {
        return None;
    }
    // Coarse pass at half that size when the picture stays big enough.
    let candidates = if t1.w.min(t1.h) >= MIN_TEMPLATE_SIDE * 2 {
        let s2 = s1.resize(s1.w.div_ceil(2), s1.h.div_ceil(2));
        let t2 = t1.resize(t1.w.div_ceil(2), t1.h.div_ceil(2));
        search(&s2, &t2, 5)
            .into_iter()
            .filter_map(|(x, y, _)| refine(&s1, &t1, x * 2, y * 2, 3))
            .collect::<Vec<_>>()
    } else {
        search(&s1, &t1, 1)
    };
    let (x, y, score) = candidates
        .into_iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))?;
    let back = |v: f32| (v / work).round() as u32;
    Some(Found {
        x: back(x as f32 + t1.w as f32 / 2.0).min(screen.w.saturating_sub(1)),
        y: back(y as f32 + t1.h as f32 / 2.0).min(screen.h.saturating_sub(1)),
        score,
    })
}

/// Folder with saved pictures.
pub fn pictures_dir() -> PathBuf {
    crate::app_data_dir().join("pictures")
}

/// Turns a typed name into a safe file name (letters, digits, space, - and _).
pub fn clean_picture_name(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' })
        .take(60)
        .collect();
    s.trim().to_string()
}

pub fn picture_path_in(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.png", clean_picture_name(name)))
}

/// True when saving under `name` would replace a picture that is already saved.
pub fn picture_exists(name: &str) -> bool {
    picture_exists_in(&pictures_dir(), name)
}

fn picture_exists_in(dir: &Path, name: &str) -> bool {
    !clean_picture_name(name).is_empty() && picture_path_in(dir, name).is_file()
}

/// Saved picture names, sorted.
pub fn list_pictures() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(pictures_dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let p = e.path();
                    (p.extension()?.eq_ignore_ascii_case("png"))
                        .then(|| p.file_stem()?.to_str().map(str::to_string))?
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// Saves a picture cut from a screenshot.
pub fn save_picture(name: &str, picture: &Gray, screen_short_side: u32) -> Result<String, String> {
    let clean = clean_picture_name(name);
    if clean.is_empty() {
        return Err("Give the picture a name.".to_string());
    }
    if picture.w < 8 || picture.h < 8 {
        return Err("Draw a bigger box (at least 8×8 pixels).".to_string());
    }
    if picture.contrast() < 6.0 {
        return Err("That area is almost one flat colour; pick something with more detail.".to_string());
    }
    let dir = pictures_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let png = encode_png_gray(picture, screen_short_side)?;
    crate::atomic_write(&picture_path_in(&dir, &clean), &png)?;
    Ok(clean)
}

pub fn load_picture(name: &str) -> Result<(Gray, Option<u32>), String> {
    let path = picture_path_in(&pictures_dir(), name);
    let bytes = fs::read(&path).map_err(|_| format!("Picture '{name}' isn't saved on this PC."))?;
    decode_png_gray(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A noisy "screen" with a distinctive pattern pasted at (px, py).
    fn scene(w: u32, h: u32, px: u32, py: u32, pat: &Gray) -> Gray {
        let mut seed = 12345u32;
        let mut v = Vec::with_capacity((w * h) as usize);
        for _ in 0..w * h {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            v.push(100 + ((seed >> 16) % 40) as u8);
        }
        for y in 0..pat.h {
            for x in 0..pat.w {
                v[((py + y) * w + px + x) as usize] = pat.at(x, y);
            }
        }
        Gray::new(w, h, v)
    }

    fn pattern(w: u32, h: u32) -> Gray {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let ring = ((x as i32 - w as i32 / 2).pow(2) + (y as i32 - h as i32 / 2).pow(2)) as u32;
                v.push(if ring < (w * w) / 9 { 20 } else if (x / 6 + y / 6) % 2 == 0 { 240 } else { 60 });
            }
        }
        Gray::new(w, h, v)
    }

    #[test]
    fn finds_a_picture_at_full_size() {
        let pat = pattern(90, 60);
        let screen = scene(1080, 2400, 700, 1500, &pat);
        let f = find(&screen, &pat, Some(1080)).expect("found");
        assert!(f.score > 0.9, "{f:?}");
        assert!(f.x.abs_diff(745) <= 6 && f.y.abs_diff(1530) <= 6, "{f:?}");
    }

    #[test]
    fn finds_it_on_a_phone_with_another_resolution() {
        // Cut on a 1080-wide phone, looked for on a 720-wide one (everything 2/3 the size).
        let big = pattern(120, 90);
        let small = big.resize(80, 60);
        let screen = scene(720, 1600, 100, 300, &small);
        let f = find(&screen, &big, Some(1080)).expect("found");
        assert!(f.score > MATCH_THRESHOLD, "{f:?}");
        assert!(f.x.abs_diff(140) <= 6 && f.y.abs_diff(330) <= 6, "{f:?}");
    }

    #[test]
    fn an_absent_picture_scores_low() {
        let pat = pattern(90, 60);
        let screen = scene(1080, 2400, 0, 0, &Gray::new(1, 1, vec![120]));
        let f = find(&screen, &pat, Some(1080)).expect("searched");
        assert!(f.score < MATCH_THRESHOLD, "{f:?}");
    }

    #[test]
    fn png_round_trip_keeps_pixels_and_screen_size() {
        let pat = pattern(33, 21);
        let png = encode_png_gray(&pat, 1080).unwrap();
        let (back, short) = decode_png_gray(&png).unwrap();
        assert_eq!(back, pat);
        assert_eq!(short, Some(1080));
        let (w, h, rgba) = decode_png_rgba(&png).unwrap();
        assert_eq!((w, h, rgba.len()), (33, 21, 33 * 21 * 4));
    }

    #[test]
    fn shrinking_keeps_the_shape_and_averages() {
        let rgba: Vec<u8> = (0..4 * 4).flat_map(|i| [if i % 2 == 0 { 0 } else { 200 }, 10, 20, 255]).collect();
        let (w, h, px) = shrink_rgba(4, 4, &rgba, 2, 10);
        assert_eq!((w, h), (2, 2));
        assert_eq!(&px[..4], &[100, 10, 20, 255]);
    }

    #[test]
    fn picture_exists_after_cleaning_the_name() {
        let dir = std::env::temp_dir().join(format!("mirrorpilot-pictures-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(!picture_exists_in(&dir, "Claim?"));
        fs::write(picture_path_in(&dir, "Claim?"), b"png").unwrap();
        assert!(picture_exists_in(&dir, "Claim?"));
        assert!(picture_exists_in(&dir, " Claim_ "), "same file name after cleaning");
        assert!(!picture_exists_in(&dir, "Claim 2"));
        assert!(!picture_exists_in(&dir, "   "));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picture_names_are_safe_file_names() {
        assert_eq!(clean_picture_name("  Claim / reward?.png "), "Claim _ reward__png");
        assert_eq!(clean_picture_name("../x"), "___x");
    }
}

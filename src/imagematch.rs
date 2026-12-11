//! "Tap picture" automation step: find a small saved picture on a phone's screen.
//!
//! Pictures are grayscale PNGs in the data folder's `pictures` folder. Matching is
//! zero-mean normalised cross-correlation on a shrunken copy of the screen, first at a coarse
//! scale over the whole screen, then refined around the best few spots. A tEXt note in each
//! picture records the screen it came from, so it is rescaled for phones with a different
//! resolution. The only image code is the PNG decoder eframe already links.
//!
//! A step can also ask for a stricter or looser match, try a few other sizes, check the
//! colour of what it found (matching itself is grayscale), and look in part of the screen
//! only ([`PictureMatch`], [`look_for`]). Pictures cut out since then are saved in colour,
//! with a small `<name>.json` next to them saying where on the screen they were cut.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Lowest similarity (−1..1) that counts as "found".
pub const MATCH_THRESHOLD: f32 = 0.80;
/// The step editor's Match choices: Loose, Normal (the default, stored as nothing), Strict.
pub const STRICTNESS: [(&str, Option<f32>); 3] = [("Loose", Some(0.70)), ("Normal", None), ("Strict", Some(0.90))];
/// Sizes tried relative to the expected one, nearest first, when the picture isn't found
/// at the expected size (a phone with bigger text or display size, a game that scales).
pub const SIZES: [f32; 5] = [1.0, 0.9, 1.1, 0.8, 1.25];
/// Largest [`colour_difference`] that still counts as the same colour.
pub const COLOUR_TOLERANCE: f32 = 0.35;
/// The step editor's "Look in" choices besides the whole screen: left, top, right, bottom.
pub const LOOK_IN: [(&str, [f32; 4]); 4] = [
    ("Top half", [0.0, 0.0, 1.0, 0.5]),
    ("Bottom half", [0.0, 0.5, 1.0, 1.0]),
    ("Left half", [0.0, 0.0, 0.5, 1.0]),
    ("Right half", [0.5, 0.0, 1.0, 1.0]),
];
/// "Look in" name for a region that isn't one of [`LOOK_IN`] (the editor makes those only
/// from where the picture was cut out).
pub const AROUND_CUT: &str = "Around where it was cut out";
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
    /// Size of the matched area, in screen pixels.
    pub w: u32,
    pub h: u32,
    /// Size it was found at, relative to the expected size (1.0 unless another size was tried).
    pub scale: f32,
}

/// A picture in colour, 3 bytes (red, green, blue) per pixel. Matching stays grayscale;
/// this is for the colour check.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgb {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as u8
}

impl Rgb {
    pub fn new(w: u32, h: u32, px: Vec<u8>) -> Self {
        debug_assert_eq!(px.len(), (w * h * 3) as usize);
        Self { w, h, px }
    }

    /// From 4 bytes per pixel (red, green, blue, alpha); alpha is dropped.
    pub fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Self {
        Self::new(w, h, rgba.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect())
    }

    /// The grayscale picture matching uses (same weights as [`decode_png_gray`]).
    pub fn to_gray(&self) -> Gray {
        Gray::new(self.w, self.h, self.px.as_chunks::<3>().0.iter().map(|c| luma(c[0], c[1], c[2])).collect())
    }

    /// The part of the picture inside the rectangle, clamped to the picture.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Rgb {
        let x = x.min(self.w);
        let y = y.min(self.h);
        let w = w.min(self.w - x);
        let h = h.min(self.h - y);
        let mut px = Vec::with_capacity((w * h * 3) as usize);
        for row in y..y + h {
            let start = ((row * self.w + x) * 3) as usize;
            px.extend_from_slice(&self.px[start..start + w as usize * 3]);
        }
        Rgb::new(w, h, px)
    }

    /// Mean red, green and blue inside the rectangle (clamped to the picture).
    pub fn mean(&self, x: u32, y: u32, w: u32, h: u32) -> [f32; 3] {
        let (x0, y0) = (x.min(self.w), y.min(self.h));
        let (x1, y1) = (x.saturating_add(w).min(self.w), y.saturating_add(h).min(self.h));
        let mut acc = [0u64; 3];
        for row in y0..y1 {
            let start = ((row * self.w + x0) * 3) as usize;
            for c in self.px[start..start + (x1 - x0) as usize * 3].as_chunks::<3>().0 {
                for i in 0..3 {
                    acc[i] += c[i] as u64;
                }
            }
        }
        let n = ((x1 - x0) as u64 * (y1 - y0) as u64).max(1) as f32;
        acc.map(|v| v as f32 / n)
    }
}

/// How different two mean colours look: 0 when equal; about 0.2 for a shade of the same
/// colour, 0.5 for white against a 30% darker gray, 0.8 for white against yellow and 1.8 for
/// red against green. Hue and saturation count most, brightness less.
pub fn colour_difference(a: [f32; 3], b: [f32; 3]) -> f32 {
    let brightness = |c: [f32; 3]| (c[0] + c[1] + c[2]) / 3.0;
    // Each channel's distance from the gray of the same brightness, damped for dark colours
    // (where a few levels of noise would look like a strong tint).
    let tint = |c: [f32; 3]| {
        let m = brightness(c);
        c.map(|v| (v - m) / (m + 32.0))
    };
    let (ta, tb) = (tint(a), tint(b));
    let hue: f32 = ta.iter().zip(tb).map(|(x, y)| (x - y).powi(2)).sum();
    let light = (brightness(a) - brightness(b)) / 140.0;
    (hue + light * light).sqrt()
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
    let p = decode_picture(bytes)?;
    Ok((p.gray, p.short_side))
}

/// A saved picture, ready to look for.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub gray: Gray,
    /// Short side of the screen it was cut from, if recorded.
    pub short_side: Option<u32>,
    /// Its mean red, green and blue; `None` for pictures saved in grayscale (cut out with 0.8).
    pub colour: Option<[f32; 3]>,
    /// Where on the screen it was cut out, if recorded.
    pub cut: Option<CutInfo>,
}

/// Decodes a picture PNG: grayscale for matching, plus its mean colour when it has one.
pub fn decode_picture(bytes: &[u8]) -> Result<Picture, String> {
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
    let colour = (channels >= 3).then(|| {
        let mut acc = [0u64; 3];
        for p in buf.chunks_exact(channels) {
            for i in 0..3 {
                acc[i] += p[i] as u64;
            }
        }
        let n = ((w * h) as u64).max(1) as f32;
        acc.map(|v| v as f32 / n)
    });
    let px: Vec<u8> = match channels {
        1 => buf,
        2 => buf.as_chunks::<2>().0.iter().map(|c| c[0]).collect(),
        c => buf
            .chunks_exact(c)
            .map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8)
            .collect(),
    };
    Ok(Picture {
        gray: Gray::new(w, h, px),
        short_side,
        colour,
        cut: None,
    })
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
    encode_png(g.w, g.h, png::ColorType::Grayscale, &g.px, screen_short_side)
}

/// Encodes a colour picture as PNG, noting the short side of the screen it came from.
pub fn encode_png_rgb(c: &Rgb, screen_short_side: u32) -> Result<Vec<u8>, String> {
    encode_png(c.w, c.h, png::ColorType::Rgb, &c.px, screen_short_side)
}

fn encode_png(w: u32, h: u32, color: png::ColorType, px: &[u8], screen_short_side: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        enc.add_text_chunk(SHORT_SIDE_KEY.to_string(), screen_short_side.to_string())
            .map_err(|e| e.to_string())?;
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(px).map_err(|e| e.to_string())?;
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
    let to_screen = expected_scale(screen_short, picture_screen_short_side);
    spots(screen, screen_short, picture, to_screen).into_iter().next()
}

/// How much bigger the picture shows on a screen with this short side than where it was cut.
fn expected_scale(screen_short: u32, picture_screen_short_side: Option<u32>) -> f32 {
    picture_screen_short_side
        .filter(|&s| s > 0)
        .map(|s| screen_short as f32 / s as f32)
        .unwrap_or(1.0)
}

/// The best few spots of `picture`, resized by `to_screen`, on `screen` (the whole screen or a
/// part of it), best first, in `screen` pixels. `full_short` is the short side of the whole
/// screen, which sets how far both are shrunk before searching.
fn spots(screen: &Gray, full_short: u32, picture: &Gray, to_screen: f32) -> Vec<Found> {
    // Shrink so the screen's short side is ~WORK_SHORT_SIDE, but keep the picture big enough.
    let pic_short = (picture.w.min(picture.h) as f32 * to_screen).max(1.0);
    let mut work = (WORK_SHORT_SIDE as f32 / full_short.max(1) as f32).min(1.0);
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
        return Vec::new();
    }
    // Coarse pass at half that size when the picture stays big enough.
    let mut candidates = if t1.w.min(t1.h) >= MIN_TEMPLATE_SIDE * 2 {
        let s2 = s1.resize(s1.w.div_ceil(2), s1.h.div_ceil(2));
        let t2 = t1.resize(t1.w.div_ceil(2), t1.h.div_ceil(2));
        search(&s2, &t2, 5)
            .into_iter()
            .filter_map(|(x, y, _)| refine(&s1, &t1, x * 2, y * 2, 3))
            .collect::<Vec<_>>()
    } else {
        search(&s1, &t1, 5)
    };
    candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
    let back = |v: f32| (v / work).round() as u32;
    candidates
        .into_iter()
        .map(|(x, y, score)| Found {
            x: back(x as f32 + t1.w as f32 / 2.0).min(screen.w.saturating_sub(1)),
            y: back(y as f32 + t1.h as f32 / 2.0).min(screen.h.saturating_sub(1)),
            score,
            w: back(t1.w as f32).max(1),
            h: back(t1.h as f32).max(1),
            scale: 1.0,
        })
        .collect()
}

/// How a picture step matches. Every part is optional and stored in the step's JSON only
/// when set, so steps that don't use them read and save exactly as before.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PictureMatch {
    /// Lowest similarity that counts as found; `None` uses [`MATCH_THRESHOLD`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<f32>,
    /// After a match, also compare its mean colour with the picture's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub check_colour: bool,
    /// Only look in this part of the screen: left, top, right, bottom, as 0..1 of the screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<[f32; 4]>,
}

impl PictureMatch {
    /// The similarity a spot needs, kept to a sensible range for hand-edited files.
    pub fn threshold(&self) -> f32 {
        self.min_score
            .filter(|v| v.is_finite())
            .map_or(MATCH_THRESHOLD, |v| v.clamp(0.3, 0.99))
    }

    /// The region to look in, or `None` for the whole screen (also for unusable regions).
    pub fn region(&self) -> Option<[f32; 4]> {
        clean_region(self.region?)
    }

    /// "strict match, checks colour, looks in top half", or `None` when all are default.
    pub fn describe(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.min_score.is_some() {
            parts.push(format!("{} match", strictness_label(self.min_score).to_lowercase()));
        }
        if self.check_colour {
            parts.push("checks colour".to_string());
        }
        if self.region.is_some() {
            parts.push(match region_label(self.region) {
                AROUND_CUT => "looks near where it was cut out".to_string(),
                half => format!("looks in the {}", half.to_lowercase()),
            });
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// "Loose", "Normal", "Strict", or the number for another value.
pub fn strictness_label(min_score: Option<f32>) -> String {
    STRICTNESS
        .iter()
        .find(|(_, v)| match (v, min_score) {
            (Some(a), Some(b)) => (a - b).abs() < 0.005,
            (a, b) => a.is_none() && b.is_none(),
        })
        .map(|(name, _)| name.to_string())
        .unwrap_or_else(|| format!("{:.2}", min_score.unwrap_or(MATCH_THRESHOLD)))
}

/// "Whole screen", one of [`LOOK_IN`], or [`AROUND_CUT`].
pub fn region_label(region: Option<[f32; 4]>) -> &'static str {
    match region {
        None => "Whole screen",
        Some(r) => LOOK_IN.iter().find(|(_, p)| *p == r).map_or(AROUND_CUT, |(name, _)| name),
    }
}

/// A usable region (clamped to the screen, at least 2% across), or `None` for the whole screen.
fn clean_region(r: [f32; 4]) -> Option<[f32; 4]> {
    if r.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let [l, t, rr, b] = r.map(|v| v.clamp(0.0, 1.0));
    if rr - l < 0.02 || b - t < 0.02 || (l <= 0.0 && t <= 0.0 && rr >= 1.0 && b >= 1.0) {
        return None;
    }
    Some([l, t, rr, b])
}

/// What [`look_for`] looks for, and how.
#[derive(Debug, Clone, Copy)]
pub struct Search<'a> {
    /// Similarity a spot needs.
    pub min_score: f32,
    /// Only spots whose centre is in this part of the screen (see [`PictureMatch::region`]).
    pub region: Option<[f32; 4]>,
    /// Sizes to try, relative to the expected size, in order, until one is found.
    pub scales: &'a [f32],
    /// The screen in colour (same size as the grayscale one) and the picture's mean colour:
    /// spots of another colour don't count.
    pub colour: Option<(&'a Rgb, [f32; 3])>,
}

/// What one look at a screen found.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Verdict {
    /// The spot to tap: similar enough, in the region, and of the right colour when checked.
    pub hit: Option<Found>,
    /// The most similar spot in the region, found or not ("best match 0.74, needs 0.80").
    pub best: Option<Found>,
    /// A spot was similar enough but had another colour.
    pub wrong_colour: bool,
}

/// Looks for `picture` on `screen` as `s` says: each size in turn (stopping at the first that
/// finds it), only in the region, and skipping spots of the wrong colour.
pub fn look_for(screen: &Gray, picture: &Gray, picture_screen_short_side: Option<u32>, s: &Search) -> Verdict {
    let full_short = screen.w.min(screen.h).max(1);
    let to_screen = expected_scale(full_short, picture_screen_short_side);
    let region = s.region.and_then(clean_region);
    let mut v = Verdict::default();
    for &scale in s.scales {
        let k = to_screen * scale;
        let (x0, y0, x1, y1) = match region {
            None => (0, 0, screen.w, screen.h),
            Some([l, t, r, b]) => {
                // Let the picture stick out of the region by half its size, so one whose
                // centre is inside can still be found.
                let (hw, hh) = (picture.w as f32 * k / 2.0, picture.h as f32 * k / 2.0);
                let px = |f: f32, len: u32, pad: f32| ((f * len as f32 + pad).round().max(0.0) as u32).min(len);
                (px(l, screen.w, -hw), px(t, screen.h, -hh), px(r, screen.w, hw), px(b, screen.h, hh))
            }
        };
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let part;
        let area = if (x0, y0, x1, y1) == (0, 0, screen.w, screen.h) {
            screen
        } else {
            part = screen.crop(x0, y0, x1 - x0, y1 - y0);
            &part
        };
        for mut f in spots(area, full_short, picture, k) {
            f.x += x0;
            f.y += y0;
            f.scale = scale;
            if let Some([l, t, r, b]) = region {
                let (fx, fy) = (f.x as f32 / screen.w as f32, f.y as f32 / screen.h as f32);
                if fx < l || fx > r || fy < t || fy > b {
                    continue;
                }
            }
            if v.best.is_none_or(|b| f.score > b.score) {
                v.best = Some(f);
            }
            if f.score < s.min_score {
                continue;
            }
            if let Some((rgb, want)) = s.colour {
                let got = rgb.mean(f.x.saturating_sub(f.w / 2), f.y.saturating_sub(f.h / 2), f.w, f.h);
                if colour_difference(got, want) > COLOUR_TOLERANCE {
                    v.wrong_colour = true;
                    continue;
                }
            }
            v.hit = Some(f);
            return v;
        }
    }
    v
}

/// Why a picture wasn't found, for the run log: "best match 0.74, needs 0.80", or that a
/// spot matched but had another colour. `None` when nothing could be compared.
pub fn miss_hint(best: Option<f32>, needs: f32, wrong_colour: bool) -> Option<String> {
    if wrong_colour {
        return Some("it matched, but in another colour".to_string());
    }
    // Rounded down, so a 0.799 never reads as "best match 0.80, needs 0.80".
    best.map(|b| format!("best match {:.2}, needs {needs:.2}", (b.max(-1.0) * 100.0).floor() / 100.0))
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

/// The name to save `picture` under, or why it can't be saved.
fn check_new_picture(name: &str, picture: &Gray) -> Result<String, String> {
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
    Ok(clean)
}

/// Saves a picture cut from a screenshot.
pub fn save_picture(name: &str, picture: &Gray, screen_short_side: u32) -> Result<String, String> {
    let clean = check_new_picture(name, picture)?;
    let dir = pictures_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let png = encode_png_gray(picture, screen_short_side)?;
    crate::atomic_write(&picture_path_in(&dir, &clean), &png)?;
    Ok(clean)
}

/// Where a picture was cut out: the box and the screen's size, in screen pixels. Saved next
/// to the picture as `<name>.json`, for "Look in: Around where it was cut out".
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CutInfo {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub screen_w: u32,
    pub screen_h: u32,
}

impl CutInfo {
    /// A region around the spot: the box grown on each side by its own longer side plus 5%
    /// of the screen's short side, rounded to 0.001.
    pub fn around(&self) -> [f32; 4] {
        let (sw, sh) = (self.screen_w.max(1) as f32, self.screen_h.max(1) as f32);
        let pad = self.w.max(self.h) as f32 + 0.05 * sw.min(sh);
        let frac = |v: f32, len: f32| ((v / len).clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
        [
            frac(self.x as f32 - pad, sw),
            frac(self.y as f32 - pad, sh),
            frac((self.x + self.w) as f32 + pad, sw),
            frac((self.y + self.h) as f32 + pad, sh),
        ]
    }
}

fn cut_path_in(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.json", clean_picture_name(name)))
}

/// Where the saved picture `name` was cut out, if that was recorded.
pub fn load_cut(name: &str) -> Option<CutInfo> {
    load_cut_in(&pictures_dir(), name)
}

fn load_cut_in(dir: &Path, name: &str) -> Option<CutInfo> {
    serde_json::from_slice(&fs::read(cut_path_in(dir, name)).ok()?).ok()
}

/// Saves a picture cut from a screenshot in colour, with where it was cut out.
pub fn save_colour_picture(
    name: &str,
    picture: &Rgb,
    screen_short_side: u32,
    cut: Option<CutInfo>,
) -> Result<String, String> {
    save_colour_picture_in(&pictures_dir(), name, picture, screen_short_side, cut)
}

fn save_colour_picture_in(
    dir: &Path,
    name: &str,
    picture: &Rgb,
    screen_short_side: u32,
    cut: Option<CutInfo>,
) -> Result<String, String> {
    let clean = check_new_picture(name, &picture.to_gray())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let png = encode_png_rgb(picture, screen_short_side)?;
    crate::atomic_write(&picture_path_in(dir, &clean), &png)?;
    let side = cut_path_in(dir, &clean);
    match cut {
        Some(cut) => {
            let json = serde_json::to_string(&cut).map_err(|e| e.to_string())?;
            // The picture is saved either way; only "Around where it was cut out" needs this.
            let _ = crate::atomic_write(&side, json.as_bytes());
        }
        None => {
            let _ = fs::remove_file(&side);
        }
    }
    Ok(clean)
}

pub fn load_picture(name: &str) -> Result<(Gray, Option<u32>), String> {
    let path = picture_path_in(&pictures_dir(), name);
    let bytes = fs::read(&path).map_err(|_| format!("Picture '{name}' isn't saved on this PC."))?;
    decode_png_gray(&bytes)
}

/// Loads a saved picture with its colour and where it was cut out.
pub fn load_full_picture(name: &str) -> Result<Picture, String> {
    load_full_picture_in(&pictures_dir(), name)
}

fn load_full_picture_in(dir: &Path, name: &str) -> Result<Picture, String> {
    let bytes = fs::read(picture_path_in(dir, name)).map_err(|_| format!("Picture '{name}' isn't saved on this PC."))?;
    let mut p = decode_picture(&bytes)?;
    p.cut = load_cut_in(dir, name);
    Ok(p)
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

    fn options(min_score: f32, region: Option<[f32; 4]>, scales: &[f32]) -> Search<'_> {
        Search { min_score, region, scales, colour: None }
    }

    #[test]
    fn strictness_decides_what_counts_and_the_miss_says_by_how_much() {
        // A worn copy of the picture (every 3rd pixel changed) scores well below a clean one.
        let pat = pattern(90, 60);
        let mut worn = pat.clone();
        for (i, p) in worn.px.iter_mut().enumerate() {
            if i % 3 == 0 {
                *p = 255 - *p / 2;
            }
        }
        let screen = scene(1080, 2400, 300, 900, &worn);
        let best = find(&screen, &pat, Some(1080)).expect("searched").score;
        assert!(best > 0.3 && best < 0.95, "{best}");
        let hit = look_for(&screen, &pat, Some(1080), &options(best - 0.02, None, &[1.0]));
        let f = hit.hit.expect("found when the bar is just below its score");
        assert!(f.x.abs_diff(345) <= 6 && f.y.abs_diff(930) <= 6, "{f:?}");
        let miss = look_for(&screen, &pat, Some(1080), &options(best + 0.02, None, &[1.0]));
        assert_eq!(miss.hit, None);
        assert_eq!(miss.best.map(|b| b.score), Some(best));
        let hint = miss_hint(miss.best.map(|b| b.score), best + 0.02, miss.wrong_colour).unwrap();
        assert!(hint.starts_with("best match ") && hint.contains(", needs "), "{hint}");
        assert_eq!(miss_hint(Some(0.7999), 0.80, false).unwrap(), "best match 0.79, needs 0.80");
        assert_eq!(miss_hint(None, 0.80, false), None);

        // Loose / Normal / Strict and hand-edited values.
        let m = |v: Option<f32>| PictureMatch { min_score: v, ..Default::default() };
        assert_eq!(m(None).threshold(), MATCH_THRESHOLD);
        assert_eq!(m(Some(0.7)).threshold(), 0.7);
        assert_eq!(m(Some(5.0)).threshold(), 0.99);
        assert_eq!(m(Some(f32::NAN)).threshold(), MATCH_THRESHOLD);
        let labels: Vec<String> = STRICTNESS.iter().map(|(_, v)| strictness_label(*v)).collect();
        assert_eq!(labels, ["Loose", "Normal", "Strict"]);
        assert_eq!(strictness_label(Some(0.85)), "0.85");
        assert_eq!(m(None).describe(), None);
        assert_eq!(m(Some(0.9)).describe().unwrap(), "strict match");
    }

    #[test]
    fn other_sizes_find_a_picture_shown_smaller_or_bigger() {
        let pat = pattern(120, 90);
        for (scale, at) in [(0.8f32, (500u32, 700u32)), (1.25, (200, 1500))] {
            let shown = pat.resize((120.0 * scale).round() as u32, (90.0 * scale).round() as u32);
            let screen = scene(1080, 2400, at.0, at.1, &shown);
            let usual = find(&screen, &pat, Some(1080)).expect("searched");
            assert!(usual.score < MATCH_THRESHOLD, "missed at the expected size: {usual:?}");
            let v = look_for(&screen, &pat, Some(1080), &options(MATCH_THRESHOLD, None, &SIZES));
            let f = v.hit.unwrap_or_else(|| panic!("found at {scale}: {v:?}"));
            assert_eq!(f.scale, scale);
            let centre = (at.0 + shown.w / 2, at.1 + shown.h / 2);
            assert!(f.x.abs_diff(centre.0) <= 6 && f.y.abs_diff(centre.1) <= 6, "{f:?} vs {centre:?}");
            assert!(f.w.abs_diff(shown.w) <= 4, "{f:?}");
        }
        // At the expected size the first size answers and the others aren't tried.
        let screen = scene(1080, 2400, 100, 100, &pat);
        let f = look_for(&screen, &pat, Some(1080), &options(MATCH_THRESHOLD, None, &SIZES)).hit.unwrap();
        assert_eq!(f.scale, 1.0);
    }

    /// A gray, noisy screen in colour with a button (a filled box with a white ring inside)
    /// of each given colour at each given spot.
    fn colour_scene(w: u32, h: u32, buttons: &[([u8; 3], u32, u32)]) -> Rgb {
        let mut seed = 777u32;
        let mut px = Vec::with_capacity((w * h * 3) as usize);
        for _ in 0..w * h {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let v = 100 + ((seed >> 16) % 40) as u8;
            px.extend([v, v, v]);
        }
        for &(rgb, bx, by) in buttons {
            for y in 0..60u32 {
                for x in 0..100u32 {
                    let d = (x as i32 - 50).pow(2) + (y as i32 - 30).pow(2);
                    let c = if (144..400).contains(&d) || (x / 10 == 7 && y > 15 && y < 45) { [255; 3] } else { rgb };
                    let i = (((by + y) * w + bx + x) * 3) as usize;
                    px[i..i + 3].copy_from_slice(&c);
                }
            }
        }
        Rgb::new(w, h, px)
    }

    #[test]
    fn colour_check_tells_a_red_button_from_a_green_one() {
        const RED: [u8; 3] = [220, 40, 40];
        const GREEN: [u8; 3] = [40, 180, 40];
        let red_shot = colour_scene(720, 1600, &[(RED, 300, 1200)]);
        let picture = red_shot.crop(300, 1200, 100, 60);
        let png = encode_png_rgb(&picture, 720).unwrap();
        let p = decode_picture(&png).unwrap();
        let want = p.colour.expect("a colour picture has a colour");
        assert_eq!(p.gray, picture.to_gray());

        // Both buttons on screen: in grayscale they look alike, the colour check picks red.
        let both = colour_scene(720, 1600, &[(GREEN, 100, 300), (RED, 500, 1000)]);
        let gray = both.to_gray();
        let plain = look_for(&gray, &p.gray, p.short_side, &options(MATCH_THRESHOLD, None, &[1.0]));
        assert!(plain.hit.is_some(), "grayscale alone finds a button: {plain:?}");
        let checked = Search { colour: Some((&both, want)), ..options(MATCH_THRESHOLD, None, &[1.0]) };
        let f = look_for(&gray, &p.gray, p.short_side, &checked).hit.expect("red found");
        assert!(f.x.abs_diff(550) <= 4 && f.y.abs_diff(1030) <= 4, "{f:?}");

        // Only the green one: matched in shape, refused for its colour, and the log says so.
        let green = colour_scene(720, 1600, &[(GREEN, 100, 300)]);
        let g = green.to_gray();
        let v = look_for(&g, &p.gray, p.short_side, &Search { colour: Some((&green, want)), ..checked });
        assert_eq!(v.hit, None);
        assert!(v.wrong_colour && v.best.unwrap().score > 0.95, "{v:?}");
        assert!(miss_hint(Some(0.97), 0.8, true).unwrap().contains("colour"));
    }

    #[test]
    fn colour_difference_ignores_small_changes_and_catches_other_colours() {
        let red = [220.0, 40.0, 40.0];
        assert_eq!(colour_difference(red, red), 0.0);
        assert!(colour_difference(red, [205.0, 45.0, 40.0]) < COLOUR_TOLERANCE, "video blur");
        assert!(colour_difference([10.0, 5.0, 5.0], [6.0, 6.0, 6.0]) < COLOUR_TOLERANCE, "dark noise");
        assert!(colour_difference(red, [40.0, 180.0, 40.0]) > 1.5, "red / green");
        assert!(colour_difference([240.0; 3], [240.0, 240.0, 40.0]) > COLOUR_TOLERANCE, "white / yellow");
        assert!(colour_difference([240.0; 3], [160.0; 3]) > COLOUR_TOLERANCE, "white / gray");
        assert!(colour_difference([128.0, 128.0, 140.0], [128.0; 3]) < COLOUR_TOLERANCE, "a slightly blue gray");
        let c = Rgb::new(2, 1, vec![0, 0, 0, 200, 100, 50]);
        assert_eq!(c.mean(0, 0, 2, 1), [100.0, 50.0, 25.0]);
        assert_eq!(c.mean(1, 0, 9, 9), [200.0, 100.0, 50.0], "clamped to the picture");
    }

    #[test]
    fn region_limits_where_it_looks() {
        // The same pattern near the top and near the bottom.
        let pat = pattern(90, 60);
        let mut screen = scene(1080, 2400, 500, 200, &pat);
        for y in 0..pat.h {
            for x in 0..pat.w {
                screen.px[((2000 + y) * 1080 + 100 + x) as usize] = pat.at(x, y);
            }
        }
        let at = |region| look_for(&screen, &pat, Some(1080), &options(MATCH_THRESHOLD, region, &[1.0])).hit;
        let top = at(Some(LOOK_IN[0].1)).expect("top");
        assert!(top.x.abs_diff(545) <= 6 && top.y.abs_diff(230) <= 6, "{top:?}");
        let bottom = at(Some(LOOK_IN[1].1)).expect("bottom");
        assert!(bottom.x.abs_diff(145) <= 6 && bottom.y.abs_diff(2030) <= 6, "{bottom:?}");
        assert_eq!(at(Some([0.6, 0.3, 1.0, 0.7])), None, "nothing in that part");
        // A picture straddling the edge of the region still counts when its centre is inside.
        let edge = at(Some([0.0, 0.0, 1.0, 230.0 / 2400.0 + 0.002])).expect("centre just inside");
        assert!(edge.y.abs_diff(230) <= 6, "{edge:?}");
        // Unusable regions mean the whole screen.
        assert_eq!(clean_region([0.0, 0.0, 1.0, 1.0]), None);
        assert_eq!(clean_region([0.5, 0.5, 0.5, 0.9]), None);
        assert_eq!(clean_region([f32::NAN, 0.0, 1.0, 1.0]), None);
        assert_eq!(clean_region([-1.0, 0.5, 2.0, 1.0]), Some([0.0, 0.5, 1.0, 1.0]));

        assert_eq!(region_label(None), "Whole screen");
        assert_eq!(region_label(Some([0.0, 0.5, 1.0, 1.0])), "Bottom half");
        assert_eq!(region_label(Some([0.1, 0.2, 0.3, 0.4])), AROUND_CUT);
        let cut = CutInfo { x: 500, y: 1000, w: 100, h: 60, screen_w: 1000, screen_h: 2000 };
        // Grown by 100 + 5% of 1000 = 150 px on each side.
        assert_eq!(cut.around(), [0.35, 0.425, 0.75, 0.605]);
        let corner = CutInfo { x: 0, y: 0, ..cut };
        assert_eq!(corner.around()[..2], [0.0, 0.0]);
    }

    #[test]
    fn colour_pictures_save_with_where_they_were_cut() {
        let dir = std::env::temp_dir().join(format!("mirrorpilot-colour-pictures-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let shot = colour_scene(200, 300, &[([30, 90, 220], 50, 100)]);
        let piece = shot.crop(50, 100, 100, 60);
        let cut = CutInfo { x: 50, y: 100, w: 100, h: 60, screen_w: 200, screen_h: 300 };
        let name = save_colour_picture_in(&dir, "Blue ok?", &piece, 200, Some(cut)).unwrap();
        assert_eq!(name, "Blue ok_");
        let p = load_full_picture_in(&dir, "Blue ok?").unwrap();
        assert_eq!((p.gray.w, p.gray.h, p.short_side, p.cut), (100, 60, Some(200), Some(cut)));
        let c = p.colour.unwrap();
        assert!(c[2] > c[0] && c[2] > c[1], "blue: {c:?}");
        // Saved again without a spot: the old one is dropped, not left pointing elsewhere.
        save_colour_picture_in(&dir, "Blue ok?", &piece, 200, None).unwrap();
        assert_eq!(load_full_picture_in(&dir, "Blue ok?").unwrap().cut, None);
        // Pictures cut out with 0.8 are grayscale: they load, without a colour.
        fs::write(picture_path_in(&dir, "old"), encode_png_gray(&piece.to_gray(), 200).unwrap()).unwrap();
        let old = load_full_picture_in(&dir, "old").unwrap();
        assert_eq!((old.colour, old.cut), (None, None));
        assert!(save_colour_picture_in(&dir, "flat", &Rgb::new(10, 10, vec![9; 300]), 200, None).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picture_names_are_safe_file_names() {
        assert_eq!(clean_picture_name("  Claim / reward?.png "), "Claim _ reward__png");
        assert_eq!(clean_picture_name("../x"), "___x");
    }
}

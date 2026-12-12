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

use std::borrow::Cow;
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
/// Range a picture's recorded screen short side is kept in. A shared picture can carry any
/// number, and a tiny one would scale the picture up enormously.
const SHORT_SIDE_RANGE: std::ops::RangeInclusive<u32> = 100..=10_000;

fn clamp_short_side(s: u32) -> u32 {
    s.clamp(*SHORT_SIDE_RANGE.start(), *SHORT_SIDE_RANGE.end())
}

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

    /// 4 bytes per pixel, fully opaque (for showing it).
    pub fn to_rgba(&self) -> Vec<u8> {
        self.px.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect()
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
        debug_assert_eq!(px.len(), w as usize * h as usize);
        Self { w, h, px }
    }

    #[cfg(test)]
    fn at(&self, x: u32, y: u32) -> u8 {
        self.px[y as usize * self.w as usize + x as usize]
    }

    /// The part of the picture inside the rectangle, clamped to the picture.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Gray {
        let mut out = Gray { w: 0, h: 0, px: Vec::new() };
        self.crop_into(x, y, w, h, &mut out);
        out
    }

    /// Like `crop`, into `out`, reusing its memory.
    pub fn crop_into(&self, x: u32, y: u32, w: u32, h: u32, out: &mut Gray) {
        let x = x.min(self.w);
        let y = y.min(self.h);
        let w = w.min(self.w - x);
        let h = h.min(self.h - y);
        let px = &mut out.px;
        px.clear();
        px.reserve(w as usize * h as usize);
        for row in y..y + h {
            let start = row as usize * self.w as usize + x as usize;
            px.extend_from_slice(&self.px[start..start + w as usize]);
        }
        (out.w, out.h) = (w, h);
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
        // Column spans are the same for every row: work them out once. Each new pixel is the
        // same integer sum as before, taken as column sums over its rows, then across.
        let xs: Vec<(usize, usize)> = (0..w)
            .map(|dx| span(dx, w, self.w))
            .map(|(a, b)| (a as usize, b as usize))
            .collect();
        let sw = self.w as usize;
        let mut cols = vec![0u32; sw];
        let mut px = Vec::with_capacity(w as usize * h as usize);
        for dy in 0..h {
            let (y0, y1) = span(dy, h, self.h);
            cols.fill(0);
            for row in self.px[y0 as usize * sw..y1 as usize * sw].chunks_exact(sw) {
                for (c, &p) in cols.iter_mut().zip(row) {
                    *c += p as u32;
                }
            }
            for &(x0, x1) in &xs {
                let sum: u64 = cols[x0..x1].iter().map(|&c| c as u64).sum();
                px.push((sum / ((y1 - y0) as u64 * (x1 - x0) as u64)) as u8);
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
    let n = w as usize * h as usize;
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
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for dy in 0..nh {
        let y0 = (dy as u64 * h as u64 / nh as u64) as u32;
        let y1 = (((dy + 1) as u64 * h as u64 / nh as u64) as u32).max(y0 + 1).min(h);
        for dx in 0..nw {
            let x0 = (dx as u64 * w as u64 / nw as u64) as u32;
            let x1 = (((dx + 1) as u64 * w as u64 / nw as u64) as u32).max(x0 + 1).min(w);
            let mut acc = [0u32; 4];
            for y in y0..y1 {
                let row = y as usize * w as usize * 4;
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
        .and_then(|t| t.text.trim().parse::<u32>().ok())
        .map(clamp_short_side);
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

/// Largest side of a PNG MirrorPilot decodes (phone screens and cut-outs are far smaller).
const MAX_PNG_SIDE: u32 = 16_384;
/// Largest number of pixels in a PNG MirrorPilot decodes (an 8K screen is about 33 million).
const MAX_PNG_PIXELS: u64 = 40_000_000;

/// Refuses a PNG whose header claims a size no screen or cut-out has, before anything is
/// allocated for it: a few bytes can claim 1,000,000 × 1,000,000 pixels.
fn check_png_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("The picture is empty".to_string());
    }
    if width > MAX_PNG_SIDE || height > MAX_PNG_SIDE || width as u64 * height as u64 > MAX_PNG_PIXELS {
        return Err(format!("Picture too large ({width} × {height} pixels)"));
    }
    Ok(())
}

fn read_frame(reader: &mut png::Reader<Cursor<&[u8]>>) -> Result<Frame, String> {
    let (width, height) = reader.info().size();
    check_png_size(width, height)?;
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

/// Similarity of `tm` at (`x`, `y`) in `s`, using integral images.
fn zncc_at(s: &Gray, ii: &Integral, tm: &Template, x: u32, y: u32) -> f32 {
    let (t, t_mean, t_norm) = (&tm.g, tm.mean, tm.norm);
    let n = t.w as f64 * t.h as f64;
    let (sum, sq) = ii.window(x, y, t.w, t.h);
    let s_var = sq - sum * sum / n;
    if s_var <= 1e-6 || t_norm <= 1e-6 {
        return -1.0;
    }
    let cross = cross(s, tm, x, y);
    let num = cross as f64 - t_mean as f64 * sum;
    (num / (s_var.sqrt() * t_norm as f64)) as f32
}

/// Sum of screen pixel times picture pixel, with the picture's top left at (`x`, `y`), exact.
fn cross(s: &Gray, tm: &Template, x: u32, y: u32) -> i64 {
    let (sw, tw, stride) = (s.w as usize, tm.g.w as usize, tm.stride);
    let start = y as usize * s.w as usize + x as usize;
    // Rows are read `stride` pixels wide: past the picture's width its padded rows are
    // zeros, so reading on into the screen adds nothing. Rows where that would run past the
    // screen's end (only at its bottom right) are added up at the picture's width instead.
    let padded = match s.px.len().checked_sub(start + stride) {
        Some(room) if stride <= 1 << 16 => (room / sw + 1).min(tm.g.h as usize),
        _ => 0,
    };
    let mut total = cross_rows(&s.px[start..], sw, &tm.rows[..padded * stride], stride);
    for (ty, tp) in tm.rows.chunks_exact(stride).enumerate().skip(padded) {
        let row = start + ty * sw;
        total += s.px[row..row + tw].iter().zip(tp).map(|(&p, &q)| p as u64 * q as u64).sum::<u64>();
    }
    total as i64
}

/// Sum of `s` times `t` for the rows of `t` (each `stride` wide, a multiple of 16 up to
/// 2^16) against rows `sw` apart in `s`, 16 pixels at a time with SSE2, which every x86_64
/// processor has. (The release build is optimised for size, so the compiler doesn't do
/// this by itself.)
#[cfg(target_arch = "x86_64")]
fn cross_rows(s: &[u8], sw: usize, t: &[u8], stride: usize) -> u64 {
    use std::arch::x86_64::*;
    let rows = t.len() / stride;
    assert!(stride.is_multiple_of(16) && stride <= 1 << 16 && t.len() == rows * stride);
    // Every load below stays inside `s` and `t`.
    assert!(rows == 0 || (rows - 1) * sw + stride <= s.len());
    unsafe {
        let zero = _mm_setzero_si128();
        let mut sums = zero;
        for r in 0..rows {
            let (sp, tp) = (s.as_ptr().add(r * sw), t.as_ptr().add(r * stride));
            let mut acc = zero;
            for i in (0..stride).step_by(16) {
                let a = _mm_loadu_si128(sp.add(i) as *const __m128i);
                let b = _mm_loadu_si128(tp.add(i) as *const __m128i);
                // Widen the bytes to 16 bits; madd multiplies them and adds pairs into 32 bits.
                let lo = _mm_madd_epi16(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero));
                let hi = _mm_madd_epi16(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero));
                acc = _mm_add_epi32(acc, _mm_add_epi32(lo, hi));
            }
            // Each 32-bit lane gained at most 4 products of at most 255 * 255 per 16 pixels:
            // at most 4,096 * 260,100 = 1,065,369,600 < 2^31 for a 2^16-wide row. Add the
            // lanes into the two 64-bit sums.
            sums = _mm_add_epi64(sums, _mm_unpacklo_epi32(acc, zero));
            sums = _mm_add_epi64(sums, _mm_unpackhi_epi32(acc, zero));
        }
        let mut out = [0u64; 2];
        _mm_storeu_si128(out.as_mut_ptr() as *mut __m128i, sums);
        out[0] + out[1]
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn cross_rows(s: &[u8], sw: usize, t: &[u8], stride: usize) -> u64 {
    t.chunks_exact(stride)
        .enumerate()
        .map(|(r, tp)| s[r * sw..r * sw + stride].iter().zip(tp).map(|(&p, &q)| p as u64 * q as u64).sum::<u64>())
        .sum()
}

/// Sums and sums of squares of all pixels above and left of each point, as exact integers.
/// (They were f64 sums once: every value and every step of `window` stays below 2^53 for
/// any screen under 10^11 pixels, so those were exact too, and converting the integer
/// results gives the very same f64 values.)
struct Integral {
    w: usize,
    sum: Vec<i64>,
    sq: Vec<i64>,
}

impl Integral {
    fn new(g: &Gray) -> Self {
        let w = g.w as usize + 1;
        let h = g.h as usize + 1;
        let mut sum = vec![0i64; w * h];
        let mut sq = vec![0i64; w * h];
        for (y, row) in g.px.chunks_exact((w - 1).max(1)).take(h - 1).enumerate() {
            // Row y + 1 is row y plus the running sums of picture row y.
            let (above, below) = sum.split_at_mut((y + 1) * w);
            let (above_q, below_q) = sq.split_at_mut((y + 1) * w);
            let cells = (below[1..w].iter_mut().zip(&above[y * w + 1..]))
                .zip(below_q[1..w].iter_mut().zip(&above_q[y * w + 1..]));
            let (mut rs, mut rq) = (0i64, 0i64);
            for (&p, ((s, &s_above), (q, &q_above))) in row.iter().zip(cells) {
                let p = p as i64;
                rs += p;
                rq += p * p;
                *s = s_above + rs;
                *q = q_above + rq;
            }
        }
        Self { w, sum, sq }
    }

    fn window(&self, x: u32, y: u32, w: u32, h: u32) -> (f64, f64) {
        let (x0, y0, x1, y1) = (x as usize, y as usize, (x + w) as usize, (y + h) as usize);
        let at = |v: &Vec<i64>, x: usize, y: usize| v[y * self.w + x];
        let f = |v: &Vec<i64>| (at(v, x1, y1) - at(v, x0, y1) - at(v, x1, y0) + at(v, x0, y0)) as f64;
        (f(&self.sum), f(&self.sq))
    }
}

fn stats(t: &Gray) -> (f32, f32) {
    let n = t.w as f64 * t.h as f64;
    let mean = t.px.iter().map(|&p| p as f64).sum::<f64>() / n;
    let norm = t.px.iter().map(|&p| (p as f64 - mean).powi(2)).sum::<f64>().sqrt();
    (mean as f32, norm as f32)
}

/// A shrunk picture with its brightness mean and norm.
#[derive(Debug, Clone)]
struct Template {
    g: Gray,
    mean: f32,
    norm: f32,
    /// The rows again, each padded with zeros to `stride` (a multiple of 16) for `dot`.
    rows: Vec<u8>,
    stride: usize,
}

impl Template {
    fn new(g: Gray) -> Self {
        let (mean, norm) = stats(&g);
        let w = (g.w as usize).max(1);
        let stride = w.div_ceil(16) * 16;
        let mut rows = vec![0u8; stride * g.h as usize];
        for (dst, src) in rows.chunks_exact_mut(stride).zip(g.px.chunks_exact(w)) {
            dst[..w].copy_from_slice(src);
        }
        Self { g, mean, norm, rows, stride }
    }
}

/// Best `keep` non-overlapping spots of `tm` in `s` (top-left corners), best first.
fn search(s: &Gray, tm: &Template, keep: usize) -> Vec<(u32, u32, f32)> {
    let t = &tm.g;
    if t.w > s.w || t.h > s.h {
        return Vec::new();
    }
    let ii = Integral::new(s);
    let mut best: Vec<(u32, u32, f32)> = Vec::new();
    for y in 0..=s.h - t.h {
        for x in 0..=s.w - t.w {
            let sc = zncc_at(s, &ii, tm, x, y);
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

/// Best score of `tm` in `s` near (`cx`, `cy`) (top-left), within `radius` pixels.
fn refine(s: &Gray, tm: &Template, cx: u32, cy: u32, radius: u32) -> Option<(u32, u32, f32)> {
    let t = &tm.g;
    if t.w > s.w || t.h > s.h {
        return None;
    }
    let (x0, x1) = (cx.saturating_sub(radius), (cx + radius).min(s.w - t.w));
    let (y0, y1) = (cy.saturating_sub(radius), (cy + radius).min(s.h - t.h));
    if x0 > x1 || y0 > y1 {
        return None;
    }
    // Integral image of just the area searched, not the whole screen (same exact sums).
    let area = s.crop(x0, y0, x1 - x0 + t.w, y1 - y0 + t.h);
    let ii = Integral::new(&area);
    let mut best: Option<(u32, u32, f32)> = None;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let sc = zncc_at(&area, &ii, tm, x - x0, y - y0);
            if best.is_none_or(|b| sc > b.2) {
                best = Some((x, y, sc));
            }
        }
    }
    best
}

/// A picture made ready to look for on screens of one size: shrunk to the working scale,
/// with its statistics worked out. A watch that looks many times keeps one instead of
/// redoing that work on every look.
#[derive(Debug, Clone)]
pub struct Prepared {
    screen: (u32, u32),
    /// Working scale: screen pixels to searched pixels.
    work: f32,
    /// Size the screen is shrunk to.
    s1: (u32, u32),
    t1: Template,
    /// Half-size picture for the coarse pass, when it stays big enough.
    t2: Option<Template>,
}

impl Prepared {
    /// Readies `picture` for `screen_w` x `screen_h` screens. `picture_screen_short_side` is
    /// the short side of the screen the picture was cut from (to rescale it for this phone).
    pub fn new(picture: &Gray, picture_screen_short_side: Option<u32>, screen_w: u32, screen_h: u32) -> Self {
        let screen_short = screen_w.min(screen_h).max(1);
        let to_screen = expected_scale(screen_short, picture_screen_short_side);
        Self::scaled(picture, to_screen, screen_short, screen_w, screen_h)
    }

    /// `picture` resized by `to_screen`, for `area_w` x `area_h` screens or parts of a screen
    /// whose short side is `full_short` (that sets how far both are shrunk).
    fn scaled(picture: &Gray, to_screen: f32, full_short: u32, area_w: u32, area_h: u32) -> Self {
        // Shrink so the screen's short side is ~WORK_SHORT_SIDE, but keep the picture big enough.
        let pic_short = (picture.w.min(picture.h) as f32 * to_screen).max(1.0);
        let mut work = (WORK_SHORT_SIDE as f32 / full_short.max(1) as f32).min(1.0);
        if pic_short * work < (MIN_TEMPLATE_SIDE * 2) as f32 {
            work = ((MIN_TEMPLATE_SIDE * 2) as f32 / pic_short).min(1.0);
        }
        let size = |v: u32, f: f32| ((v as f32 * f).round() as u32).max(1);
        let s1 = (size(area_w, work), size(area_h, work));
        // A picture bigger than the screen is never found: cap it at one pixel over, so an
        // oversized picture is never built (`find_prepared` then returns `None`).
        let t1 = picture.resize(
            size(picture.w, to_screen * work).min(s1.0 + 1),
            size(picture.h, to_screen * work).min(s1.1 + 1),
        );
        // Coarse pass at half that size when the picture stays big enough.
        let t2 = (t1.w.min(t1.h) >= MIN_TEMPLATE_SIDE * 2)
            .then(|| Template::new(t1.resize(t1.w.div_ceil(2), t1.h.div_ceil(2))));
        Self {
            screen: (area_w, area_h),
            work,
            s1,
            t1: Template::new(t1),
            t2,
        }
    }

    /// True when it was made for screens the size of `screen`.
    pub fn fits(&self, screen: &Gray) -> bool {
        self.screen == (screen.w, screen.h)
    }
}

/// Finds `picture` on `screen`. `picture_screen_short_side` is the short side of the screen
/// the picture was cut from (to rescale it for this phone). Returns the best spot, found or not.
pub fn find(screen: &Gray, picture: &Gray, picture_screen_short_side: Option<u32>) -> Option<Found> {
    find_prepared(screen, &Prepared::new(picture, picture_screen_short_side, screen.w, screen.h))
}

/// Like `find`, with the picture already readied for this screen's size (see `Prepared::fits`).
pub fn find_prepared(screen: &Gray, p: &Prepared) -> Option<Found> {
    // Of equally good spots the last one, as before the search could return several.
    spots_prepared(screen, p, 1).into_iter().max_by(|a, b| a.score.total_cmp(&b.score))
}

/// How much bigger the picture shows on a screen with this short side than where it was cut.
fn expected_scale(screen_short: u32, picture_screen_short_side: Option<u32>) -> f32 {
    picture_screen_short_side
        .filter(|&s| s > 0)
        .map(|s| screen_short as f32 / clamp_short_side(s) as f32)
        .unwrap_or(1.0)
}

/// The best few spots of `picture`, resized by `to_screen`, on `screen` (the whole screen or a
/// part of it), best first, in `screen` pixels. `full_short` is the short side of the whole
/// screen, which sets how far both are shrunk before searching.
fn spots(screen: &Gray, full_short: u32, picture: &Gray, to_screen: f32) -> Vec<Found> {
    spots_prepared(screen, &Prepared::scaled(picture, to_screen, full_short, screen.w, screen.h), 5)
}

/// Spots of a prepared picture on `screen`, best first; without a coarse pass, the search
/// keeps the best `keep`.
fn spots_prepared(screen: &Gray, p: &Prepared, keep: usize) -> Vec<Found> {
    assert!(p.fits(screen), "picture prepared for another screen size");
    let (t1, work) = (&p.t1.g, p.work);
    if t1.w > p.s1.0 || t1.h > p.s1.1 {
        return Vec::new();
    }
    let s1 = if p.s1 == (screen.w, screen.h) {
        Cow::Borrowed(screen)
    } else {
        Cow::Owned(screen.resize(p.s1.0, p.s1.1))
    };
    let mut candidates = if let Some(t2) = &p.t2 {
        let s2 = s1.resize(s1.w.div_ceil(2), s1.h.div_ceil(2));
        search(&s2, t2, 5)
            .into_iter()
            .filter_map(|(x, y, _)| refine(&s1, &p.t1, x * 2, y * 2, 3))
            .collect::<Vec<_>>()
    } else {
        search(&s1, &p.t1, keep)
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

pub(crate) fn load_cut_in(dir: &Path, name: &str) -> Option<CutInfo> {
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

pub(crate) fn save_colour_picture_in(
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
pub(crate) mod tests {
    use super::*;

    /// A tiny PNG whose header claims `w` × `h` grayscale pixels, with one byte of image data.
    pub(crate) fn png_claiming(w: u32, h: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &b in bytes {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend((data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend(kind);
            out.extend(data);
            let crc = crc32(&out[start..]);
            out.extend(crc.to_be_bytes());
        }
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend(w.to_be_bytes());
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([8, 0, 0, 0, 0]); // 8-bit grayscale, no interlace
        chunk(&mut png, b"IHDR", &ihdr);
        chunk(&mut png, b"IDAT", &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        chunk(&mut png, b"IEND", &[]);
        png
    }

    #[test]
    fn a_png_claiming_a_huge_size_is_refused_before_allocating() {
        // Before the size check, this 70-byte file asked for a 1 TB buffer and aborted.
        let bomb = png_claiming(1_000_000, 1_000_000);
        assert!(bomb.len() < 100);
        for result in [
            decode_picture(&bomb).map(|_| ()),
            decode_png_gray(&bomb).map(|_| ()),
            decode_png_rgba(&bomb).map(|_| ()),
        ] {
            let err = result.unwrap_err();
            assert!(err.contains("too large"), "{err}");
        }
        // One side over the limit, and too many pixels in total, are refused too.
        assert!(decode_picture(&png_claiming(MAX_PNG_SIDE + 1, 1)).unwrap_err().contains("too large"));
        assert!(decode_picture(&png_claiming(10_000, 10_000)).unwrap_err().contains("too large"));
        // A real screen size gets past the size check (and then fails on the missing data).
        let err = decode_picture(&png_claiming(1440, 3200)).unwrap_err();
        assert!(!err.contains("too large"), "{err}");
    }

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
    fn recorded_screen_size_is_kept_in_range() {
        let pat = pattern(33, 21);
        for (written, read) in [(1, 100), (99, 100), (100, 100), (10_000, 10_000), (4_000_000, 10_000)] {
            let png = encode_png_gray(&pat, written).unwrap();
            assert_eq!(decode_png_gray(&png).unwrap().1, Some(read), "{written}");
        }
    }

    #[test]
    fn a_picture_scaled_past_the_screen_is_not_searched() {
        // Recorded on a "1-pixel" screen: clamped to 100, so ×10.8 on a 1080-wide phone,
        // which is wider than the screen. No match, and no giant picture is built.
        let pat = pattern(200, 60);
        let screen = scene(1080, 2400, 0, 0, &Gray::new(1, 1, vec![120]));
        assert_eq!(find(&screen, &pat, Some(1)), None);
        assert_eq!(find(&screen, &pattern(400, 400), Some(100)), None);
        // Still found when the recorded size is sane.
        let screen = scene(1080, 2400, 300, 900, &pat);
        assert!(find(&screen, &pat, Some(1080)).is_some_and(|f| f.score > MATCH_THRESHOLD));
    }

    #[test]
    fn shrinking_keeps_the_shape_and_averages() {
        let rgba: Vec<u8> = (0..4 * 4).flat_map(|i| [if i % 2 == 0 { 0 } else { 200 }, 10, 20, 255]).collect();
        let (w, h, px) = shrink_rgba(4, 4, &rgba, 2, 10);
        assert_eq!((w, h), (2, 2));
        assert_eq!(&px[..4], &[100, 10, 20, 255]);
    }

    /// Deterministic pseudo-random numbers (xorshift64*).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
        }
    }

    /// A phone-like screen: a gradient, flat and noisy boxes, and a little noise everywhere.
    fn ui_screen(w: u32, h: u32, seed: u64) -> Gray {
        let mut r = Rng(seed);
        let mut v: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).map(move |x| ((x * 97 / w.max(1) + y * 131 / h.max(1)) % 256) as u8))
            .collect();
        for _ in 0..40 {
            let (bw, bh) = (8 + r.next() % (w / 3).max(1), 8 + r.next() % (h / 6).max(1));
            let (bx, by) = (r.next() % w.saturating_sub(bw).max(1), r.next() % h.saturating_sub(bh).max(1));
            let (base, noisy) = (r.next() % 256, r.next().is_multiple_of(2));
            for y in by..(by + bh).min(h) {
                for x in bx..(bx + bw).min(w) {
                    let n = if noisy { r.next() % 64 } else { 0 };
                    v[(y * w + x) as usize] = (base + n).min(255) as u8;
                }
            }
        }
        for p in v.iter_mut() {
            *p = p.saturating_add((r.next() % 6) as u8);
        }
        Gray::new(w, h, v)
    }

    fn noise(w: u32, h: u32, seed: u64) -> Gray {
        let mut r = Rng(seed);
        Gray::new(w, h, (0..w * h).map(|_| r.next() as u8).collect())
    }

    /// Inputs for the identical-results test, with the picture's screen short side.
    fn golden_cases() -> Vec<(&'static str, Gray, Gray, Option<u32>)> {
        let a = ui_screen(1080, 2400, 1);
        let grad = Gray::new(1080, 2400, (0..2400u32).flat_map(|y| (0..1080u32).map(move |x| ((x / 5 + y / 11) % 256) as u8)).collect());
        let small = ui_screen(240, 400, 8);
        let pat = pattern(90, 60);
        let mut cases = vec![
            ("1080x2400 pasted pattern", scene(1080, 2400, 700, 1500, &pat), pat.clone(), Some(1080)),
            ("720x1600 pasted smaller pattern", scene(720, 1600, 100, 300, &pattern(120, 90).resize(80, 60)), pattern(120, 90), Some(1080)),
            ("1080x2400 cut 100x100", a.clone(), a.crop(400, 1300, 100, 100), Some(1080)),
            ("1080x2400 cut 30x20 no size", a.clone(), a.crop(77, 2011, 30, 20), None),
            ("1080x2400 noise picture", a.clone(), noise(100, 100, 99), Some(1080)),
            ("1080x2400 flat picture", a.clone(), Gray::new(40, 40, vec![77; 1600]), Some(1080)),
            ("720x1600 from 1080 cut", a.resize(720, 1600), a.crop(600, 200, 120, 90), Some(1080)),
            ("720x1600 cut 80x60", ui_screen(720, 1600, 2), ui_screen(720, 1600, 2).crop(50, 900, 80, 60), Some(720)),
            ("2400x1080 cut 150x90", ui_screen(2400, 1080, 3), ui_screen(2400, 1080, 3).crop(1700, 300, 150, 90), Some(1080)),
            ("1600x720 cut 64x64 short 0", ui_screen(1600, 720, 4), ui_screen(1600, 720, 4).crop(10, 10, 64, 64), Some(0)),
            ("1080x2400 gradient", grad.clone(), grad.crop(500, 1000, 100, 100), Some(1080)),
            ("240x400 cut 10x8", small.clone(), small.crop(120, 300, 10, 8), Some(240)),
            ("flat screen", Gray::new(300, 500, vec![128; 150_000]), noise(50, 50, 5), Some(300)),
            ("picture bigger than screen", noise(300, 300, 6), noise(400, 50, 7), Some(300)),
        ];
        // Random screens with pictures cut at random spots.
        let sizes = [(1080, 2400), (720, 1600), (2400, 1080), (1440, 3200), (500, 900)];
        for seed in 10..20u64 {
            let mut r = Rng(seed);
            let (w, h) = sizes[seed as usize % sizes.len()];
            let s = ui_screen(w, h, seed);
            let (tw, th) = (12 + r.next() % 150, 12 + r.next() % 150);
            let t = s.crop(r.next() % (w - tw), r.next() % (h - th), tw, th);
            let short = [Some(w.min(h)), None, Some(w.min(h) * 3 / 2)][seed as usize % 3];
            cases.push(("random", s, t, short));
        }
        cases
    }

    /// `find` must give exactly what the original code gave (position and score bits).
    #[test]
    fn find_results_are_unchanged() {
        // Recorded from the code before the speed-ups (commit 12b713c).
        let expected: &[Option<(u32, u32, u32)>] = &[
            Some((746, 1530, 1063962444)), Some((140, 330, 1065252012)), Some((673, 1479, 1065141557)),
            Some((160, 1152, 1059352290)), Some((609, 2072, 1039201044)), Some((90, 20, 3212836864)),
            Some((440, 163, 1065120441)), Some((90, 930, 1065353216)), Some((1774, 345, 1065306321)),
            Some((933, 40, 1064663365)), Some((729, 1389, 1065326359)), Some((125, 304, 1065353215)),
            Some((122, 25, 3212836864)), None, Some((694, 1668, 1054794964)),
            Some((129, 1508, 1064742879)), Some((847, 799, 1058951846)), Some((1065, 325, 1065273678)),
            Some((41, 589, 1065247563)), Some((994, 1609, 1065102997)), Some((500, 1381, 1065347167)),
            Some((696, 704, 1065080149)), Some((190, 1886, 1065168903)), Some((470, 411, 1065039705)),
        ];
        let cases = golden_cases();
        assert_eq!(cases.len(), expected.len());
        for ((name, s, t, short), want) in cases.iter().zip(expected) {
            let got = find(s, t, *short).map(|f| (f.x, f.y, f.score.to_bits()));
            assert_eq!(got, *want, "{name}");
        }
    }

    /// `cross` against a plain sum, everywhere including the screen's bottom-right edge,
    /// with all-255 pixels for the largest sums.
    #[test]
    fn cross_is_exact() {
        let mut r = Rng(3);
        for (sw, sh, tw, th) in [(40, 30, 7, 5), (64, 20, 16, 16), (50, 50, 33, 9), (300, 4, 290, 3)] {
            for flat in [false, true] {
                let px = |n: u32, r: &mut Rng| (0..n).map(|_| if flat { 255 } else { r.next() as u8 }).collect();
                let s = Gray::new(sw, sh, px(sw * sh, &mut r));
                let tm = Template::new(Gray::new(tw, th, px(tw * th, &mut r)));
                for y in 0..=sh - th {
                    for x in 0..=sw - tw {
                        let want: i64 = (0..th)
                            .flat_map(|ty| (0..tw).map(move |tx| (tx, ty)))
                            .map(|(tx, ty)| s.at(x + tx, y + ty) as i64 * tm.g.at(tx, ty) as i64)
                            .sum();
                        assert_eq!(cross(&s, &tm, x, y), want, "{sw}x{sh} {tw}x{th} at {x},{y}");
                    }
                }
            }
        }
    }

    /// A picture readied once gives the same results on every screen of that size.
    #[test]
    fn prepared_pictures_give_the_same_results() {
        for (name, s, t, short) in golden_cases().into_iter().step_by(3) {
            let p = Prepared::new(&t, short, s.w, s.h);
            let other = ui_screen(s.w, s.h, 77);
            for screen in [&s, &other] {
                assert_eq!(find_prepared(screen, &p), find(screen, &t, short), "{name}");
            }
        }
    }

    /// Median time of 30 runs of `f`, in ms.
    fn median_ms(f: &mut dyn FnMut()) -> f64 {
        let mut t: Vec<f64> = (0..30)
            .map(|_| {
                let s = std::time::Instant::now();
                f();
                s.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        t.sort_by(f64::total_cmp);
        t[15]
    }

    /// `cargo test --release bench_find -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_find() {
        let big = ui_screen(1080, 2400, 1);
        let mid = ui_screen(720, 1600, 2);
        let cases = [
            ("1080x2400, 100x100", &big, big.crop(400, 1300, 100, 100), 1080),
            ("720x1600, 80x80", &mid, mid.crop(300, 700, 80, 80), 720),
            ("1080x2400, 30x20 (work 0.6)", &big, big.crop(77, 2011, 30, 20), 1080),
        ];
        for (name, s, t, short) in &cases {
            let ms = median_ms(&mut || {
                std::hint::black_box(find(s, t, Some(*short)));
            });
            println!("find {name}: median {ms:.2} ms");
        }
        let ms = median_ms(&mut || {
            std::hint::black_box(big.resize(288, 640));
        });
        println!("resize 1080x2400 to 288x640: median {ms:.2} ms");
    }

    /// What "Watch picture (fast)" does per look after copying the mirror window: cut the
    /// phone's screen out of the window and look for the picture. The old way shrinks the
    /// picture again and takes new memory every look.
    #[test]
    #[ignore]
    fn bench_find_watch_look() {
        // A 1080x2400 phone shown 600x1200 in a mirror window, with bars left and right.
        let phone = ui_screen(1080, 2400, 1);
        let shown = phone.resize(540, 1200);
        let mut window = Gray::new(600, 1200, vec![0; 600 * 1200]);
        for y in 0..1200usize {
            window.px[y * 600 + 30..y * 600 + 570].copy_from_slice(&shown.px[y * 540..(y + 1) * 540]);
        }
        let picture = phone.crop(400, 1300, 100, 100);
        let old = median_ms(&mut || {
            let look = window.crop(30, 0, 540, 1200);
            std::hint::black_box(find(&look, &picture, Some(1080)));
        });
        let prepared = Prepared::new(&picture, Some(1080), 540, 1200);
        let mut look = Gray::new(0, 0, Vec::new());
        let new = median_ms(&mut || {
            window.crop_into(30, 0, 540, 1200, &mut look);
            std::hint::black_box(find_prepared(&look, &prepared));
        });
        println!("watch look 540x1200, 100x100 picture: find each look {old:.2} ms, prepared {new:.2} ms");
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

//! Reads text from a phone screenshot with Windows' own offline text recognition
//! (`Windows.Media.Ocr`), for text steps on screens whose UI tree has no text: games, Flutter
//! and Canvas apps. Nothing is downloaded or sent anywhere; the engine ships with Windows and
//! reads the languages whose Windows OCR language pack is installed.
//!
//! The UI tree is always asked first. [`OcrMode`] says when a step also reads the screenshot
//! after the tree didn't have the text: `Auto` only when the tree has (almost) no text, so
//! ordinary apps cost nothing extra.

use crate::imagematch::Gray;
use serde::{Deserialize, Serialize};

/// When a text step also reads the text in a screenshot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrMode {
    /// Only the UI tree (what every text step did before this setting existed, so saved
    /// steps without it keep working the same).
    #[default]
    Never,
    /// Also the screenshot, but only when the UI tree has almost no text on screen.
    Auto,
    /// Also the screenshot whenever the UI tree doesn't have the text.
    Always,
}

/// `Auto` reads the screenshot when the UI tree has at most this many labelled elements.
pub const AUTO_MAX_LABELS: usize = 2;

/// Shortest text (letters and digits, after tidying) that is looked for in a screenshot: one
/// character would match almost anything.
const MIN_QUERY_CHARS: usize = 2;

impl OcrMode {
    /// In the order the editor offers them.
    pub const ALL: [OcrMode; 3] = [OcrMode::Auto, OcrMode::Always, OcrMode::Never];

    pub fn label(self) -> &'static str {
        match self {
            OcrMode::Never => "Never",
            OcrMode::Auto => "Auto",
            OcrMode::Always => "Always",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            OcrMode::Never => "Only the screen's text from Android (as before).",
            OcrMode::Auto => {
                "Also reads the text in a screenshot, but only when Android shows almost no text \
                 on screen (games, Flutter, Canvas). Costs nothing on ordinary apps."
            }
            OcrMode::Always => {
                "Also reads the text in a screenshot whenever Android's screen text doesn't have it. \
                 About 0.5–1.5 s more each time it's needed."
            }
        }
    }

    pub fn is_never(&self) -> bool {
        *self == OcrMode::Never
    }

    /// `"auto"`, `"always"` or `"never"` (any case).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "never" | "off" => Some(OcrMode::Never),
            "auto" => Some(OcrMode::Auto),
            "always" | "on" => Some(OcrMode::Always),
            _ => None,
        }
    }

    /// Whether to read the screenshot after the UI tree didn't have the text. `labels` is how
    /// many labelled elements the tree had, `None` when it couldn't be read at all.
    pub fn should_read(self, labels: Option<usize>) -> bool {
        match self {
            OcrMode::Never => false,
            OcrMode::Always => true,
            OcrMode::Auto => labels.is_none_or(|n| n <= AUTO_MAX_LABELS),
        }
    }
}

/// One recognised word, in screenshot pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Words Windows read as one line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub words: Vec<Word>,
}

/// Where `query` is in the recognised `lines`: `(centre_x, centre_y, the words as read)`.
///
/// Recognition mixes up some look-alike characters, so both sides are compared with those made
/// the same (`0`/`o`, `1`/`l`/`i`/`I`/`|`), ignoring case, spaces and punctuation at the ends of
/// words. `exact` wants whole words; otherwise any part of a line counts. Prefers a whole line,
/// then whole words, then the smallest box.
pub fn find_text(lines: &[Line], query: &str, exact: bool) -> Option<(u32, u32, String)> {
    let q: String = query.split_whitespace().map(tidy_word).collect();
    if q.chars().count() < MIN_QUERY_CHARS {
        return None;
    }
    // (priority, area, top, left, centre x, centre y, label)
    let mut best: Option<(u8, u64, u32, u32, u32, u32, String)> = None;
    for line in lines {
        // The line's tidied text without spaces, and for each character the word it came from.
        let mut text = String::new();
        let mut owner: Vec<usize> = Vec::new();
        let mut starts: Vec<usize> = Vec::new(); // char index where each kept word starts
        for (i, word) in line.words.iter().enumerate() {
            let t = tidy_word(&word.text);
            if t.is_empty() {
                continue;
            }
            starts.push(owner.len());
            for c in t.chars() {
                text.push(c);
                owner.push(i);
            }
        }
        let chars: Vec<char> = text.chars().collect();
        let qc: Vec<char> = q.chars().collect();
        if qc.len() > chars.len() {
            continue;
        }
        for at in 0..=chars.len() - qc.len() {
            if chars[at..at + qc.len()] != qc[..] {
                continue;
            }
            let end = at + qc.len(); // exclusive
            let starts_word = starts.contains(&at);
            let ends_word = end == chars.len() || starts.contains(&end);
            let whole_words = starts_word && ends_word;
            if exact && !whole_words {
                continue;
            }
            let priority = if at == 0 && end == chars.len() {
                0
            } else if whole_words {
                1
            } else {
                2
            };
            let (first, last) = (owner[at], owner[end - 1]);
            let words = &line.words[first..=last];
            let x1 = words.iter().map(|w| w.x).fold(f32::MAX, f32::min).max(0.0);
            let y1 = words.iter().map(|w| w.y).fold(f32::MAX, f32::min).max(0.0);
            let x2 = words.iter().map(|w| w.x + w.w).fold(0.0, f32::max);
            let y2 = words.iter().map(|w| w.y + w.h).fold(0.0, f32::max);
            if x2 <= x1 || y2 <= y1 {
                continue;
            }
            let area = ((x2 - x1) * (y2 - y1)) as u64;
            let (cx, cy) = (((x1 + x2) / 2.0).round() as u32, ((y1 + y2) / 2.0).round() as u32);
            let label = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            let key = (priority, area, y1 as u32, x1 as u32);
            let better = match &best {
                None => true,
                Some((p, a, t, l, ..)) => key < (*p, *a, *t, *l),
            };
            if better {
                best = Some((priority, area, key.2, key.3, cx, cy, label));
            }
        }
    }
    best.map(|(.., cx, cy, label)| (cx, cy, label))
}

/// A word as compared: lower case, look-alike characters made the same, punctuation at its
/// ends dropped.
fn tidy_word(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '0' => 'o',
            '1' | 'i' | '|' | '!' => 'l',
            c => c,
        })
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// One part of a screenshot to read: where it starts and the part of the long side it owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tile {
    start: u32,
    len: u32,
    /// Lines whose centre (along the long side) is in `own_from..own_to` are kept from it.
    own_from: u32,
    own_to: u32,
}

/// How much neighbouring tiles overlap, so a line cut by one edge is whole in the other.
const TILE_OVERLAP: u32 = 240;

/// Splits a long side of `total` pixels into tiles of at most `max` pixels.
fn tiles(total: u32, max: u32) -> Vec<Tile> {
    if total <= max || max <= TILE_OVERLAP * 2 {
        return vec![Tile { start: 0, len: total.min(max.max(1)), own_from: 0, own_to: total }];
    }
    let step = max - TILE_OVERLAP;
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let len = max.min(total - start);
        let last = start + len >= total;
        let own_from = if out.is_empty() { 0 } else { start + TILE_OVERLAP / 2 };
        let own_to = if last { total } else { start + len - TILE_OVERLAP / 2 };
        out.push(Tile { start, len, own_from, own_to });
        if last {
            return out;
        }
        start += step;
    }
}

/// `img` shrunk to `w` × `h` (averaging the pixels each new one covers).
fn shrink(img: &Gray, w: u32, h: u32) -> Gray {
    let (w, h) = (w.max(1), h.max(1));
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let sy1 = (y as u64 * img.h as u64 / h as u64) as u32;
        let sy2 = (((y + 1) as u64 * img.h as u64).div_ceil(h as u64) as u32).clamp(sy1 + 1, img.h);
        for x in 0..w {
            let sx1 = (x as u64 * img.w as u64 / w as u64) as u32;
            let sx2 = (((x + 1) as u64 * img.w as u64).div_ceil(w as u64) as u32).clamp(sx1 + 1, img.w);
            let mut sum = 0u32;
            for yy in sy1..sy2 {
                let row = (yy * img.w) as usize;
                for xx in sx1..sx2 {
                    sum += img.px[row + xx as usize] as u32;
                }
            }
            px.push((sum / ((sy2 - sy1) * (sx2 - sx1))) as u8);
        }
    }
    Gray { w, h, px }
}

/// The `x..x+w`, `y..y+h` part of `img`.
fn crop(img: &Gray, x: u32, y: u32, w: u32, h: u32) -> Gray {
    let mut px = Vec::with_capacity((w * h) as usize);
    for row in y..y + h {
        let from = (row * img.w + x) as usize;
        px.extend_from_slice(&img.px[from..from + w as usize]);
    }
    Gray { w, h, px }
}

/// The installed recognition language best for reading `query`: English for Latin letters,
/// Korean, Japanese or Chinese for those scripts. `None` means the Windows profile's language.
/// (An engine for one language reads others badly: a Chinese one turns English into Han.)
pub fn language_for(query: &str, installed: &[String]) -> Option<String> {
    let has = |f: fn(char) -> bool| query.chars().any(f);
    let hangul = |c: char| matches!(c, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}');
    let kana = |c: char| matches!(c, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}');
    let han = |c: char| matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}');
    let wanted: &[&str] = if has(hangul) {
        &["ko"]
    } else if has(kana) {
        &["ja"]
    } else if has(han) {
        &["zh", "ja"]
    } else if query.is_ascii() {
        &["en"]
    } else {
        &[]
    };
    wanted.iter().find_map(|w| {
        installed
            .iter()
            .find(|t| t.split('-').next().is_some_and(|l| l.eq_ignore_ascii_case(w)))
            .cloned()
    })
}

/// The recognition languages installed in Windows (`en-US`, `zh-Hans-CN`, ...).
pub fn languages() -> Result<Vec<String>, String> {
    engine::languages()
}

/// Reads every line of text in `img`, in `img`'s pixels, in the language best for `query`
/// (see [`language_for`]). A screenshot bigger than the engine takes (10,000 px on a side on
/// current Windows, 2,600 on older) is read in overlapping parts, so small text isn't shrunk;
/// only a short side bigger than that is shrunk.
pub fn read_lines(img: &Gray, query: &str) -> Result<Vec<Line>, String> {
    if img.w == 0 || img.h == 0 || img.px.len() < (img.w * img.h) as usize {
        return Err("The screenshot was empty".to_string());
    }
    let max = engine::max_dimension()?;
    let language = language_for(query, &engine::languages().unwrap_or_default());
    let short = img.w.min(img.h);
    let (img, scale) = if short > max {
        let s = max as f32 / short as f32;
        let (w, h) = (((img.w as f32 * s) as u32).max(1), ((img.h as f32 * s) as u32).max(1));
        (std::borrow::Cow::Owned(shrink(img, w.min(max).max(1), h.max(1))), s)
    } else {
        (std::borrow::Cow::Borrowed(img), 1.0)
    };
    let tall = img.h >= img.w;
    let long = if tall { img.h } else { img.w };
    let mut lines = Vec::new();
    for tile in tiles(long, max) {
        let part = match (tile.start, tile.len == long) {
            (0, true) => std::borrow::Cow::Borrowed(img.as_ref()),
            _ if tall => std::borrow::Cow::Owned(crop(&img, 0, tile.start, img.w, tile.len)),
            _ => std::borrow::Cow::Owned(crop(&img, tile.start, 0, tile.len, img.h)),
        };
        for mut line in engine::recognize(&part, language.as_deref())? {
            for w in &mut line.words {
                if tall {
                    w.y += tile.start as f32;
                } else {
                    w.x += tile.start as f32;
                }
            }
            let Some(mid) = line_middle(&line, tall) else { continue };
            if mid < tile.own_from as f32 || mid >= tile.own_to as f32 {
                continue;
            }
            for w in &mut line.words {
                w.x /= scale;
                w.y /= scale;
                w.w /= scale;
                w.h /= scale;
            }
            lines.push(line);
        }
    }
    Ok(lines)
}

/// The middle of a line along the long side.
fn line_middle(line: &Line, tall: bool) -> Option<f32> {
    let (lo, hi) = line.words.iter().fold((f32::MAX, f32::MIN), |(lo, hi), w| {
        let (a, len) = if tall { (w.y, w.h) } else { (w.x, w.w) };
        (lo.min(a), hi.max(a + len))
    });
    (hi >= lo).then_some((lo + hi) / 2.0)
}

#[cfg(windows)]
mod engine {
    use super::{Line, Word};
    use crate::imagematch::Gray;
    use std::sync::{Mutex, OnceLock};
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    /// Made the first time text in a language is read, then kept (`None` = the Windows
    /// profile's language). One reading at a time, so many phones waiting at once don't take
    /// every CPU core.
    static ENGINES: Mutex<Vec<(Option<String>, OcrEngine)>> = Mutex::new(Vec::new());

    const NO_LANGUAGE: &str = "Windows text recognition isn't available: add a language with \
        its optical character recognition (OCR) part in Windows Settings › Time & language › \
        Language & region";

    pub fn max_dimension() -> Result<u32, String> {
        static MAX: OnceLock<u32> = OnceLock::new();
        if let Some(m) = MAX.get() {
            return Ok(*m);
        }
        let m = OcrEngine::MaxImageDimension()
            .map_err(|e| format!("Windows text recognition isn't available ({})", e.message()))?;
        Ok(*MAX.get_or_init(|| m.max(1)))
    }

    pub fn languages() -> Result<Vec<String>, String> {
        static LANGS: OnceLock<Vec<String>> = OnceLock::new();
        if let Some(l) = LANGS.get() {
            return Ok(l.clone());
        }
        let list = OcrEngine::AvailableRecognizerLanguages()
            .map_err(|e| format!("Windows text recognition isn't available ({})", e.message()))?;
        let tags: Vec<String> = list
            .into_iter()
            .filter_map(|l| l.LanguageTag().ok().map(|t| t.to_string_lossy()))
            .collect();
        Ok(LANGS.get_or_init(|| tags).clone())
    }

    fn create(language: Option<&str>) -> Result<OcrEngine, String> {
        if let Some(tag) = language {
            if let Ok(e) = Language::CreateLanguage(&HSTRING::from(tag)).and_then(|l| OcrEngine::TryCreateFromLanguage(&l)) {
                return Ok(e);
            }
        }
        if let Ok(e) = OcrEngine::TryCreateFromUserProfileLanguages() {
            return Ok(e);
        }
        Language::CreateLanguage(&HSTRING::from("en-US"))
            .and_then(|l| OcrEngine::TryCreateFromLanguage(&l))
            .map_err(|_| NO_LANGUAGE.to_string())
    }

    pub fn recognize(img: &Gray, language: Option<&str>) -> Result<Vec<Line>, String> {
        let fail = |e: windows::core::Error| format!("Couldn't read the screenshot's text ({})", e.message());
        let key = language.map(str::to_string);
        let mut engines = ENGINES.lock().unwrap_or_else(|p| p.into_inner());
        if !engines.iter().any(|(k, _)| *k == key) {
            let e = create(language)?;
            engines.push((key.clone(), e));
        }
        let engine = &engines.iter().find(|(k, _)| *k == key).expect("made above").1;
        let writer = DataWriter::new().map_err(fail)?;
        writer.WriteBytes(&img.px[..(img.w * img.h) as usize]).map_err(fail)?;
        let buffer = writer.DetachBuffer().map_err(fail)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Gray8, img.w as i32, img.h as i32)
            .map_err(fail)?;
        let result = engine.RecognizeAsync(&bitmap).map_err(fail)?.join().map_err(fail)?;
        let mut out = Vec::new();
        for line in result.Lines().map_err(fail)? {
            let mut words = Vec::new();
            for word in line.Words().map_err(fail)? {
                let r = word.BoundingRect().map_err(fail)?;
                words.push(Word {
                    text: word.Text().map_err(fail)?.to_string_lossy(),
                    x: r.X,
                    y: r.Y,
                    w: r.Width,
                    h: r.Height,
                });
            }
            if !words.is_empty() {
                out.push(Line { words });
            }
        }
        Ok(out)
    }

    /// Drops the engines and the memory they hold (made again when next needed).
    pub fn release() {
        if let Ok(mut g) = ENGINES.lock() {
            g.clear();
        }
    }
}

#[cfg(not(windows))]
mod engine {
    use super::Line;
    use crate::imagematch::Gray;

    const NO_OCR: &str = "Reading text from a screenshot needs Windows";

    pub fn max_dimension() -> Result<u32, String> {
        Err(NO_OCR.to_string())
    }

    pub fn recognize(_img: &Gray, _language: Option<&str>) -> Result<Vec<Line>, String> {
        Err(NO_OCR.to_string())
    }

    pub fn languages() -> Result<Vec<String>, String> {
        Err(NO_OCR.to_string())
    }

    pub fn release() {}
}

/// Frees the text recognition engine's memory until it's next needed (after a run).
pub fn release() {
    engine::release();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: f32, y: f32, w: f32, h: f32) -> Word {
        Word { text: text.to_string(), x, y, w, h }
    }

    fn line(words: &[(&str, f32, f32)]) -> Line {
        // Each word 10 px per character wide, 20 px tall.
        Line {
            words: words
                .iter()
                .map(|(t, x, y)| word(t, *x, *y, 10.0 * t.chars().count() as f32, 20.0))
                .collect(),
        }
    }

    #[test]
    fn mode_defaults_to_never_and_reads_old_json() {
        assert_eq!(OcrMode::default(), OcrMode::Never);
        assert_eq!(serde_json::from_str::<OcrMode>("\"auto\"").unwrap(), OcrMode::Auto);
        assert_eq!(serde_json::to_string(&OcrMode::Always).unwrap(), "\"always\"");
        assert_eq!(OcrMode::parse(" Always "), Some(OcrMode::Always));
        assert_eq!(OcrMode::parse("maybe"), None);
    }

    #[test]
    fn auto_reads_only_when_the_tree_has_almost_no_text() {
        assert!(!OcrMode::Never.should_read(None));
        assert!(OcrMode::Always.should_read(Some(40)));
        assert!(OcrMode::Auto.should_read(None));
        assert!(OcrMode::Auto.should_read(Some(0)));
        assert!(OcrMode::Auto.should_read(Some(AUTO_MAX_LABELS)));
        assert!(!OcrMode::Auto.should_read(Some(AUTO_MAX_LABELS + 1)));
    }

    #[test]
    fn finds_a_word_and_taps_its_middle() {
        let lines = vec![line(&[("Settings", 100.0, 50.0)]), line(&[("Play", 300.0, 400.0)])];
        assert_eq!(find_text(&lines, "play", false), Some((320, 410, "Play".to_string())));
        assert_eq!(find_text(&lines, "Quit", false), None);
    }

    #[test]
    fn a_phrase_spans_words_and_covers_their_box() {
        let lines = vec![line(&[("Tap", 0.0, 0.0), ("to", 40.0, 0.0), ("start", 70.0, 0.0)])];
        // "to start": from x 40 to 120.
        assert_eq!(find_text(&lines, "to start", true), Some((80, 10, "to start".to_string())));
        // Recognition sometimes splits or joins words: spaces don't matter.
        assert_eq!(find_text(&lines, "tostart", false).map(|f| (f.0, f.1)), Some((80, 10)));
    }

    #[test]
    fn look_alike_characters_case_and_end_punctuation_dont_matter() {
        let lines = vec![line(&[("C0NTINUE!", 0.0, 0.0)]), line(&[("Sk|p", 0.0, 100.0)])];
        assert!(find_text(&lines, "Continue", true).is_some());
        assert!(find_text(&lines, "skip", true).is_some());
    }

    #[test]
    fn exact_wants_whole_words() {
        let lines = vec![line(&[("Playground", 0.0, 0.0)])];
        assert!(find_text(&lines, "play", false).is_some());
        assert_eq!(find_text(&lines, "play", true), None);
    }

    #[test]
    fn prefers_a_whole_line_then_whole_words() {
        let lines = vec![
            line(&[("Replay", 0.0, 0.0)]),              // part of a word
            line(&[("Play", 0.0, 100.0), ("now", 50.0, 100.0)]), // whole word in a longer line
            line(&[("Play", 0.0, 200.0)]),              // the whole line
        ];
        assert_eq!(find_text(&lines, "play", false).map(|f| f.1), Some(210));
        assert_eq!(find_text(&lines[..2], "play", false).map(|f| f.1), Some(110));
    }

    #[test]
    fn one_character_is_too_little_to_look_for() {
        let lines = vec![line(&[("X", 0.0, 0.0)])];
        assert_eq!(find_text(&lines, "x", true), None);
        assert_eq!(find_text(&lines, "  ", false), None);
    }

    #[test]
    fn tiles_cover_the_long_side_and_own_each_line_once() {
        assert_eq!(tiles(2400, 2600), vec![Tile { start: 0, len: 2400, own_from: 0, own_to: 2400 }]);
        let t = tiles(3200, 2600);
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].start, t[0].len), (0, 2600));
        assert_eq!(t[1].start + t[1].len, 3200);
        // Owned parts meet exactly, so a line in the overlap is kept once.
        assert_eq!(t[0].own_to, t[1].own_from);
        assert_eq!((t[0].own_from, t.last().unwrap().own_to), (0, 3200));
        let many = tiles(9000, 2600);
        assert!(many.windows(2).all(|p| p[0].own_to == p[1].own_from && p[1].start < p[0].start + p[0].len));
        assert_eq!(many.last().map(|t| t.start + t.len), Some(9000));
    }

    #[test]
    fn reads_in_the_language_of_the_text_looked_for() {
        let installed: Vec<String> = ["en-GB", "en-US", "zh-Hans-CN"].map(String::from).to_vec();
        assert_eq!(language_for("Play now", &installed).as_deref(), Some("en-GB"));
        assert_eq!(language_for("设置", &installed).as_deref(), Some("zh-Hans-CN"));
        // Japanese isn't installed: Windows' own choice.
        assert_eq!(language_for("はい", &installed), None);
        assert_eq!(language_for("Paramètres", &installed), None);
        assert_eq!(language_for("Play", &["zh-Hans-CN".to_string()]), None);
        assert_eq!(language_for("확인", &["ko-KR".to_string()]).as_deref(), Some("ko-KR"));
    }

    #[test]
    fn shrink_and_crop_keep_the_pixels() {
        let img = Gray { w: 4, h: 2, px: vec![0, 100, 200, 250, 0, 100, 200, 250] };
        assert_eq!(shrink(&img, 2, 1).px, vec![50, 225]);
        assert_eq!(crop(&img, 1, 1, 2, 1).px, vec![100, 200]);
    }

    /// Reads a real screenshot with Windows' engine. Run with
    /// `MP_TEST_OCR_PNG=path.png MP_TEST_OCR_TEXT=word cargo test ocr_reads_a_png -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ocr_reads_a_png() {
        let path = std::env::var("MP_TEST_OCR_PNG").expect("MP_TEST_OCR_PNG");
        let png = std::fs::read(&path).unwrap();
        let (gray, _) = crate::imagematch::decode_png_gray(&png).unwrap();
        let start = std::time::Instant::now();
        let text = std::env::var("MP_TEST_OCR_TEXT").unwrap_or_default();
        println!("languages {:?}, reading in {:?}", languages(), language_for(&text, &languages().unwrap_or_default()));
        let lines = read_lines(&gray, &text).unwrap();
        let first = start.elapsed();
        let start = std::time::Instant::now();
        let again = read_lines(&gray, &text).unwrap();
        println!("{}x{}: {} lines, first {first:?}, again {:?}", gray.w, gray.h, lines.len(), start.elapsed());
        for l in &lines {
            println!("  {}", l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
        }
        assert_eq!(lines, again);
        if let Ok(text) = std::env::var("MP_TEST_OCR_TEXT") {
            let hit = find_text(&lines, &text, false);
            println!("'{text}': {hit:?}");
            assert!(hit.is_some());
        }
    }
}

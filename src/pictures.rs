//! Pictures manager: the pictures saved for "Tap picture", "Watch picture", "If picture
//! shown" and "Wait until picture gone" steps, which automations use each one, renaming and
//! deleting them, and carrying them inside an automation export.
//!
//! Pictures are `<clean name>.png` in the data folder's `pictures` folder, with an optional
//! `<clean name>.json` saying where they were cut out (see [`imagematch`]). Steps name their
//! picture as typed; a step uses a picture when both names clean to the same file name, in
//! any case (Windows file names ignore case).
//!
//! Export format: the automation JSON as before, plus a `"pictures"` object at the end:
//! `{ "<clean name>": { "png_base64": "<PNG bytes>", "cut": { x, y, w, h, screen_w,
//! screen_h }? } }`. Older versions ignore the extra key, so they still import the
//! automation (without its pictures). Exports without `"pictures"` import as before.

use crate::automation::{without_pins, Automation, AutomationStore, HIDDEN_PIN};
use crate::backup::{base64_decode, base64_encode, free_picture_name, is_clean_picture_stem};
use crate::imagematch::{self, CutInfo};
use crate::{atomic_write, is_valid_png};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Biggest picture carried in an export or accepted from one.
pub const MAX_SHARED_PICTURE_BYTES: usize = 8 * 1024 * 1024;
/// Most pictures accepted from one import.
const MAX_SHARED_PICTURES: usize = 500;

/// One automation that uses a picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PictureUse {
    pub automation: String,
    pub automation_id: String,
    /// How many of its steps look for the picture.
    pub steps: usize,
}

/// A saved picture, as the manager lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PictureInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Size of the PNG file.
    pub file_bytes: u64,
    /// Saved in colour (cut out with 0.9 or later), so "Check colour" works with it.
    pub colour: bool,
    /// Where it was cut out is known, so "Around where it was cut out" works with it.
    pub has_cut: bool,
    /// Last change, in ms since 1970; lets the GUI notice a replaced picture.
    #[serde(skip)]
    pub modified_ms: u64,
    pub used_by: Vec<PictureUse>,
}

impl PictureInfo {
    pub fn unused(&self) -> bool {
        self.used_by.is_empty()
    }

    /// "12 steps in 3 automations"-style count of the steps that use it.
    pub fn step_count(&self) -> usize {
        self.used_by.iter().map(|u| u.steps).sum()
    }
}

/// The key two picture names share when they mean the same file.
pub fn picture_key(name: &str) -> String {
    imagematch::clean_picture_name(name).to_lowercase()
}

/// True when the step names `step_image` and `name` point at the same picture file.
pub fn same_picture(step_image: &str, name: &str) -> bool {
    let key = picture_key(name);
    !key.is_empty() && picture_key(step_image) == key
}

/// Which automations use each picture, by [`picture_key`].
pub fn usage_map(automations: &[Automation]) -> HashMap<String, Vec<PictureUse>> {
    let mut map: HashMap<String, Vec<PictureUse>> = HashMap::new();
    for a in automations {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for step in &a.steps {
            let Some(key) = step.picture().map(picture_key).filter(|k| !k.is_empty()) else {
                continue;
            };
            match counts.iter_mut().find(|(k, _)| *k == key) {
                Some((_, n)) => *n += 1,
                None => counts.push((key, 1)),
            }
        }
        for (key, steps) in counts {
            map.entry(key).or_default().push(PictureUse {
                automation: a.name.clone(),
                automation_id: a.id.clone(),
                steps,
            });
        }
    }
    map
}

/// The automations that use the picture `name`.
pub fn users_of(automations: &[Automation], name: &str) -> Vec<PictureUse> {
    usage_map(automations)
        .remove(&picture_key(name))
        .unwrap_or_default()
}

/// Pictures that steps look for but that aren't saved, with the automations that need them.
pub fn missing_pictures(
    automations: &[Automation],
    saved: &[PictureInfo],
) -> Vec<(String, Vec<PictureUse>)> {
    let have: HashSet<String> = saved.iter().map(|p| picture_key(&p.name)).collect();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for step in automations.iter().flat_map(|a| &a.steps) {
        if let Some(image) = step.picture() {
            let key = picture_key(image);
            if !key.is_empty() && !have.contains(&key) {
                names
                    .entry(key)
                    .or_insert_with(|| imagematch::clean_picture_name(image));
            }
        }
    }
    let mut map = usage_map(automations);
    names
        .into_iter()
        .map(|(key, name)| (name, map.remove(&key).unwrap_or_default()))
        .collect()
}

/// Width, height and whether it has colour, from a PNG file's header (no decoding).
fn png_header(path: &Path) -> Option<(u32, u32, bool)> {
    let mut head = [0u8; 26];
    fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    if !is_valid_png(&head) || &head[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    // Colour types 2 (RGB), 3 (palette) and 6 (RGBA) carry colour.
    Some((w, h, matches!(head[25], 2 | 3 | 6)))
}

/// Every saved picture with its size and users, sorted by name.
pub fn list_pictures(automations: &[Automation]) -> Vec<PictureInfo> {
    list_pictures_in(&imagematch::pictures_dir(), automations)
}

pub fn list_pictures_in(dir: &Path, automations: &[Automation]) -> Vec<PictureInfo> {
    let mut usage = usage_map(automations);
    let mut list: Vec<PictureInfo> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let path = e.path();
                    if !path.extension()?.eq_ignore_ascii_case("png") {
                        return None;
                    }
                    let name = path.file_stem()?.to_str()?.to_string();
                    let meta = e.metadata().ok()?;
                    let (width, height, colour) = png_header(&path).unwrap_or((0, 0, false));
                    let modified_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    Some(PictureInfo {
                        has_cut: dir.join(format!("{name}.json")).is_file(),
                        used_by: usage.remove(&picture_key(&name)).unwrap_or_default(),
                        name,
                        width,
                        height,
                        file_bytes: meta.len(),
                        colour,
                        modified_ms,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort_by_key(|p| p.name.to_lowercase());
    list
}

/// "12 KB"-style size.
pub fn size_label(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} bytes"),
        b if b < 1024 * 1024 => format!("{} KB", b.div_ceil(1024)),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

/// "Claim reward (2 steps), Daily (1 step)".
pub fn users_label(users: &[PictureUse]) -> String {
    users
        .iter()
        .map(|u| {
            let steps = if u.steps == 1 {
                "1 step".to_string()
            } else {
                format!("{} steps", u.steps)
            };
            format!("{} ({steps})", u.automation.trim())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The name a picture can be renamed to, or why not.
pub fn check_new_name(dir: &Path, old: &str, new: &str) -> Result<String, String> {
    let clean = imagematch::clean_picture_name(new);
    if clean.is_empty() {
        return Err("Give the picture a name.".into());
    }
    if !is_clean_picture_stem(&clean) {
        return Err(format!(
            "'{clean}' can't be a file name on Windows. Pick another name."
        ));
    }
    if !imagematch::picture_path_in(dir, old).is_file() {
        return Err(format!("Picture '{old}' isn't saved on this PC."));
    }
    let same_file = picture_key(old) == picture_key(&clean);
    if same_file && imagematch::clean_picture_name(old) == clean {
        return Err("That is already its name.".into());
    }
    if !same_file && imagematch::picture_path_in(dir, &clean).exists() {
        return Err(format!("A picture called '{clean}' is already saved. Pick another name, or delete that one first."));
    }
    Ok(clean)
}

/// Renames a saved picture (and where it was cut out). Steps are not changed: see
/// [`rename_in_steps`]. Returns the new clean name.
pub fn rename_picture_in(dir: &Path, old: &str, new: &str) -> Result<String, String> {
    let clean = check_new_name(dir, old, new)?;
    let from = imagematch::picture_path_in(dir, old);
    let to = imagematch::picture_path_in(dir, &clean);
    fs::rename(&from, &to).map_err(|e| format!("Couldn't rename the picture: {e}"))?;
    let cut_from = dir.join(format!("{}.json", imagematch::clean_picture_name(old)));
    if cut_from.is_file() {
        // The picture itself is renamed either way; only "Around where it was cut out" needs this.
        let _ = fs::rename(&cut_from, dir.join(format!("{clean}.json")));
    }
    Ok(clean)
}

pub fn rename_picture(old: &str, new: &str) -> Result<String, String> {
    rename_picture_in(&imagematch::pictures_dir(), old, new)
}

/// Points every step that uses the picture `old` at `new`. Returns how many steps changed.
pub fn rename_in_steps(automations: &mut [Automation], old: &str, new: &str) -> usize {
    let mut changed = 0;
    for step in automations.iter_mut().flat_map(|a| a.steps.iter_mut()) {
        if let Some(image) = step.picture_mut() {
            if same_picture(image, old) && image != new {
                *image = new.to_string();
                changed += 1;
            }
        }
    }
    changed
}

/// Deletes a saved picture and where it was cut out: to the Recycle Bin on Windows, so a
/// mistake can be undone there.
pub fn delete_picture_in(dir: &Path, name: &str) -> Result<(), String> {
    let path = imagematch::picture_path_in(dir, name);
    if !path.is_file() {
        return Err(format!("Picture '{name}' isn't saved on this PC."));
    }
    to_recycle_bin(&path).map_err(|e| format!("Couldn't delete '{name}': {e}"))?;
    let cut = dir.join(format!("{}.json", imagematch::clean_picture_name(name)));
    if cut.is_file() {
        let _ = to_recycle_bin(&cut);
    }
    Ok(())
}

pub fn delete_picture(name: &str) -> Result<(), String> {
    delete_picture_in(&imagematch::pictures_dir(), name)
}

/// Moves a file to the Recycle Bin (tests and other systems: removes it).
#[cfg(all(windows, not(test)))]
fn to_recycle_bin(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
        SHFILEOPSTRUCTW,
    };
    let full = std::path::absolute(path).map_err(|e| e.to_string())?;
    // A list of paths, each ending in a NUL, and one more NUL at the end.
    let mut from: Vec<u16> = full.as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as _,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `from` is double-NUL terminated and outlives the call; no window is used.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted != 0 || path.exists() {
        return Err(format!("Windows said no (code {rc})"));
    }
    Ok(())
}

#[cfg(not(all(windows, not(test))))]
fn to_recycle_bin(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------
// Export and import with pictures
// ---------------------------------------------------------------------------------------

/// An automation ready to share, with what went into it.
#[derive(Debug, Clone)]
pub struct Export {
    pub json: String,
    /// Pictures carried along.
    pub pictures: Vec<String>,
    /// Pictures its steps use that aren't saved on this PC (left out).
    pub missing: Vec<String>,
}

impl Export {
    /// "Copied … with 2 pictures"-style tail for a message, empty when there are none.
    pub fn pictures_note(&self) -> String {
        let mut note = match self.pictures.len() {
            0 => String::new(),
            1 => " with its picture".to_string(),
            n => format!(" with its {n} pictures"),
        };
        match self.missing.len() {
            0 => {}
            1 => note.push_str(&format!(
                ". Picture '{}' isn't saved on this PC, so it was left out",
                self.missing[0]
            )),
            n => note.push_str(&format!(
                ". {n} pictures aren't saved on this PC, so they were left out"
            )),
        }
        note
    }
}

/// The automation as shareable JSON: custom Unlock PINs hidden, the pictures its steps use
/// carried along.
pub fn export_automation(automation: &Automation) -> Result<Export, String> {
    export_automation_from(&imagematch::pictures_dir(), automation)
}

pub fn export_automation_from(dir: &Path, automation: &Automation) -> Result<Export, String> {
    let shared = without_pins(std::slice::from_ref(automation), HIDDEN_PIN);
    let mut pictures = serde_json::Map::new();
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    for image in automation.steps.iter().filter_map(|s| s.picture()) {
        let clean = imagematch::clean_picture_name(image);
        if clean.is_empty() || !seen.insert(clean.to_lowercase()) {
            continue;
        }
        match fs::read(imagematch::picture_path_in(dir, &clean)) {
            Ok(bytes) if is_valid_png(&bytes) && bytes.len() <= MAX_SHARED_PICTURE_BYTES => {
                let mut entry = serde_json::Map::new();
                entry.insert("png_base64".into(), Value::String(base64_encode(&bytes)));
                if let Some(cut) = imagematch::load_cut_in(dir, &clean) {
                    entry.insert("cut".into(), serde_json::json!(cut));
                }
                pictures.insert(clean, Value::Object(entry));
            }
            _ => missing.push(clean),
        }
    }
    let names = pictures.keys().cloned().collect();
    // The automation exactly as before (its own field order), then the pictures at the end.
    let mut json = serde_json::to_string_pretty(&shared[0]).map_err(|e| e.to_string())?;
    if !pictures.is_empty() && json.ends_with('}') {
        json.pop();
        let tail = serde_json::to_string(&Value::Object(pictures)).map_err(|e| e.to_string())?;
        json = format!("{},\n  \"pictures\": {tail}\n}}", json.trim_end());
    }
    Ok(Export {
        json,
        pictures: names,
        missing,
    })
}

/// A picture that came with an import.
#[derive(Debug, Clone, PartialEq)]
pub struct IncomingPicture {
    pub name: String,
    pub png: Vec<u8>,
    pub cut: Option<CutInfo>,
}

/// What an import text holds.
#[derive(Debug, Clone)]
pub struct Import {
    pub automations: Vec<Automation>,
    pub pictures: Vec<IncomingPicture>,
    /// Pictures in the text that were left out, with why.
    pub skipped: Vec<String>,
    /// How many imported automations had a schedule. Imports never keep one, so nothing
    /// someone else shared starts by itself on every phone.
    pub schedules_off: usize,
}

/// Reads one exported automation, a list of them, or a whole automations.json, with any
/// pictures carried along.
pub fn parse_import(text: &str) -> Result<Import, String> {
    let text = text.trim().trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;
    // Automations are read from the text with the same reader as automations.json (one
    // copy of the step reader in the program), the pictures from the parsed value.
    let bytes = text.as_bytes();
    let bad = |e: serde_json::Error| format!("Invalid JSON: {e}");
    let mut carriers: Vec<&Value> = vec![&value];
    let mut automations: Vec<Automation> =
        if value.get("automations").is_some() && value.get("steps").is_none() {
            carriers.extend(value["automations"].as_array().into_iter().flatten());
            serde_json::from_slice::<AutomationStore>(bytes)
                .map_err(bad)?
                .automations
        } else if let Some(list) = value.as_array() {
            carriers.extend(list);
            serde_json::from_slice(bytes).map_err(bad)?
        } else {
            vec![serde_json::from_slice(bytes).map_err(bad)?]
        };
    let mut schedules_off = 0;
    for auto in &mut automations {
        if auto.schedule_mins > 0 {
            auto.schedule_mins = 0;
            schedules_off += 1;
        }
    }
    let mut pictures: Vec<IncomingPicture> = Vec::new();
    let mut skipped = Vec::new();
    let mut seen = HashSet::new();
    for carrier in carriers {
        let Some(map) = carrier.get("pictures").and_then(Value::as_object) else {
            continue;
        };
        for (name, entry) in map {
            let clean = imagematch::clean_picture_name(name);
            if !is_clean_picture_stem(&clean) {
                skipped.push(format!("'{name}' (not a name MirrorPilot can save)"));
                continue;
            }
            if !seen.insert(clean.to_lowercase()) {
                continue;
            }
            if pictures.len() >= MAX_SHARED_PICTURES {
                skipped.push(format!("'{clean}' (too many pictures in one import)"));
                continue;
            }
            let png = entry
                .get("png_base64")
                .and_then(Value::as_str)
                .filter(|b64| b64.len() <= MAX_SHARED_PICTURE_BYTES / 3 * 4 + 4)
                .and_then(base64_decode)
                .filter(|b| is_valid_png(b) && imagematch::decode_picture(b).is_ok());
            let cut = entry
                .get("cut")
                .and_then(|c| serde_json::from_value::<CutInfo>(c.clone()).ok());
            match png {
                Some(png) => pictures.push(IncomingPicture {
                    name: clean,
                    png,
                    cut,
                }),
                None => skipped.push(format!("'{clean}' (damaged or too big)")),
            }
        }
    }
    Ok(Import {
        automations,
        pictures,
        skipped,
        schedules_off,
    })
}

/// Incoming pictures whose name is already saved here with a different picture.
pub fn import_conflicts(import: &Import) -> Vec<String> {
    import_conflicts_in(&imagematch::pictures_dir(), import)
}

pub fn import_conflicts_in(dir: &Path, import: &Import) -> Vec<String> {
    import
        .pictures
        .iter()
        .filter(|p| {
            fs::read(imagematch::picture_path_in(dir, &p.name)).is_ok_and(|old| old != p.png)
        })
        .map(|p| p.name.clone())
        .collect()
}

/// What to do with an incoming picture whose name is already saved with another picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameName {
    /// The incoming picture replaces the saved one (which goes to the Recycle Bin).
    Replace,
    /// Both are kept: the incoming one is saved as `name 2`, and the imported steps use it.
    KeepBoth,
    /// The saved one stays; the imported steps use it.
    KeepMine,
}

/// What saving an import's pictures did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportedPictures {
    pub saved: Vec<String>,
    /// Already saved here, exactly the same.
    pub already_here: Vec<String>,
    pub kept_mine: Vec<String>,
    /// (incoming name, name it was saved under).
    pub renamed: Vec<(String, String)>,
}

impl ImportedPictures {
    /// "with 2 pictures (1 kept as 'Reward 2')"-style tail for a message.
    pub fn note(&self) -> String {
        let n = self.saved.len() + self.renamed.len();
        let mut parts = Vec::new();
        match n {
            0 => {}
            1 => parts.push("1 picture saved".to_string()),
            n => parts.push(format!("{n} pictures saved")),
        }
        for (from, to) in &self.renamed {
            parts.push(format!("'{from}' kept as '{to}'"));
        }
        if !self.kept_mine.is_empty() {
            parts.push(format!("{} kept as you had them", self.kept_mine.len()));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!(" ({})", parts.join(", "))
        }
    }
}

/// Saves the pictures that came with `import`, settling same-name pictures with `same`.
/// With [`SameName::KeepBoth`] the imported automations' steps are changed to use the new
/// names, so save the pictures before adding the automations.
pub fn save_imported_pictures(
    import: &mut Import,
    same: SameName,
) -> Result<ImportedPictures, String> {
    save_imported_pictures_in(&imagematch::pictures_dir(), import, same)
}

pub fn save_imported_pictures_in(
    dir: &Path,
    import: &mut Import,
    same: SameName,
) -> Result<ImportedPictures, String> {
    let mut report = ImportedPictures::default();
    let mut taken: HashSet<String> = import
        .pictures
        .iter()
        .map(|p| p.name.to_lowercase())
        .collect();
    let mut renames: Vec<(String, String)> = Vec::new();
    for pic in &import.pictures {
        let path = imagematch::picture_path_in(dir, &pic.name);
        let name = match fs::read(&path) {
            Ok(old) if old == pic.png => {
                report.already_here.push(pic.name.clone());
                continue;
            }
            Ok(_) => match same {
                SameName::KeepMine => {
                    report.kept_mine.push(pic.name.clone());
                    continue;
                }
                SameName::KeepBoth => {
                    let new = free_picture_name(dir, &pic.name, &mut taken);
                    renames.push((pic.name.clone(), new.clone()));
                    new
                }
                SameName::Replace => {
                    // Keep the old one in the Recycle Bin; overwriting works either way.
                    let _ = to_recycle_bin(&path);
                    pic.name.clone()
                }
            },
            Err(_) => pic.name.clone(),
        };
        atomic_write(&imagematch::picture_path_in(dir, &name), &pic.png)?;
        let cut_path = dir.join(format!("{name}.json"));
        match &pic.cut {
            Some(cut) => {
                let json = serde_json::to_vec(cut).map_err(|e| e.to_string())?;
                let _ = atomic_write(&cut_path, &json);
            }
            None => {
                let _ = fs::remove_file(&cut_path);
            }
        }
        if name == pic.name {
            report.saved.push(name);
        }
    }
    for (from, to) in &renames {
        rename_in_steps(&mut import.automations, from, to);
    }
    report.renamed = renames;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::AutomationStep;
    use crate::imagematch::Rgb;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("mirrorpilot-pictures-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A small picture with detail, saved in colour as the Cut out dialog does.
    fn save(dir: &Path, name: &str, seed: u8) {
        let px: Vec<u8> = (0..16u32 * 12 * 3)
            .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed))
            .collect();
        let cut = CutInfo {
            x: 10,
            y: 20,
            w: 16,
            h: 12,
            screen_w: 1080,
            screen_h: 2400,
        };
        crate::imagematch::save_colour_picture_in(
            dir,
            name,
            &Rgb::new(16, 12, px),
            1080,
            Some(cut),
        )
        .unwrap();
    }

    fn tap(image: &str) -> AutomationStep {
        serde_json::from_value(serde_json::json!({ "kind": "tap_image", "image": image })).unwrap()
    }

    fn auto(id: &str, name: &str, steps: Vec<AutomationStep>) -> Automation {
        Automation {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            repeat: 1,
            schedule_mins: 0,
            excluded_serials: Vec::new(),
            steps: crate::automation::Step::list(steps),
            display: Default::default(),
        }
    }

    fn sample_automations() -> Vec<Automation> {
        let if_image: AutomationStep =
            serde_json::from_value(serde_json::json!({ "kind": "if_image", "image": "reward" }))
                .unwrap();
        let gone: AutomationStep = serde_json::from_value(
            serde_json::json!({ "kind": "wait_image_gone", "image": "Reward" }),
        )
        .unwrap();
        let end: AutomationStep =
            serde_json::from_value(serde_json::json!({ "kind": "end_if" })).unwrap();
        vec![
            auto("a1", "Claim", vec![tap("Reward"), if_image, gone, end]),
            auto("a2", "Daily", vec![tap("Reward?"), tap("Close")]),
        ]
    }

    #[test]
    fn lists_pictures_with_size_and_users() {
        let dir = temp_dir("list");
        save(&dir, "Reward", 1);
        save(&dir, "Close", 2);
        save(&dir, "Old", 3);
        fs::write(dir.join("notes.txt"), "not a picture").unwrap();
        let list = list_pictures_in(&dir, &sample_automations());
        let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Close", "Old", "Reward"]);
        let reward = &list[2];
        assert_eq!(
            (reward.width, reward.height, reward.colour, reward.has_cut),
            (16, 12, true, true)
        );
        assert!(reward.file_bytes > 0);
        // Names match in any case, and "Reward?" cleans to "Reward_", which is another file.
        assert_eq!(
            reward.used_by,
            [PictureUse {
                automation: "Claim".into(),
                automation_id: "a1".into(),
                steps: 3
            }]
        );
        assert_eq!(users_label(&reward.used_by), "Claim (3 steps)");
        assert!(list[1].unused() && !list[0].unused());
        let missing = missing_pictures(&sample_automations(), &list);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, "Reward_");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_moves_the_files_and_the_steps_follow() {
        let dir = temp_dir("rename");
        save(&dir, "Reward", 1);
        save(&dir, "Close", 2);
        assert!(check_new_name(&dir, "Reward", "close")
            .unwrap_err()
            .contains("already saved"));
        assert!(check_new_name(&dir, "Reward", "Reward")
            .unwrap_err()
            .contains("already its name"));
        assert!(check_new_name(&dir, "Reward", "  ").is_err());
        assert!(check_new_name(&dir, "Reward", "CON")
            .unwrap_err()
            .contains("can't be a file name"));
        assert!(check_new_name(&dir, "Gone", "New")
            .unwrap_err()
            .contains("isn't saved"));
        assert_eq!(
            rename_picture_in(&dir, "Reward", "Gift box!").unwrap(),
            "Gift box_"
        );
        assert!(!dir.join("Reward.png").exists() && !dir.join("Reward.json").exists());
        assert!(dir.join("Gift box_.png").is_file() && dir.join("Gift box_.json").is_file());
        // Only the case changes: allowed, same file.
        assert_eq!(rename_picture_in(&dir, "close", "CLOSE").unwrap(), "CLOSE");
        let mut list = sample_automations();
        assert_eq!(rename_in_steps(&mut list, "Reward", "Gift box_"), 3);
        assert_eq!(list[0].steps[0].picture(), Some("Gift box_"));
        assert_eq!(list[0].steps[2].picture(), Some("Gift box_"));
        assert_eq!(
            list[1].steps[0].picture(),
            Some("Reward?"),
            "another picture is left alone"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_removes_the_picture_and_its_cut() {
        let dir = temp_dir("delete");
        save(&dir, "Reward", 1);
        delete_picture_in(&dir, "reward").unwrap();
        assert!(!dir.join("Reward.png").exists() && !dir.join("Reward.json").exists());
        assert!(delete_picture_in(&dir, "Reward").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_carries_pictures_and_import_restores_them() {
        let src = temp_dir("export-src");
        save(&src, "Reward", 1);
        let mut list = sample_automations();
        list[0].steps.insert(
            0,
            serde_json::from_value(serde_json::json!({ "kind": "unlock", "pin": "1234" })).unwrap(),
        );
        let export = export_automation_from(&src, &list[0]).unwrap();
        assert_eq!(export.pictures, ["Reward"]);
        assert!(export.missing.is_empty());
        assert!(!export.json.contains("1234"), "custom PINs stay hidden");
        // The readable part comes first, the pictures last.
        assert!(export.json.find("\"steps\"").unwrap() < export.json.find("\"pictures\"").unwrap());
        let daily = export_automation_from(&src, &list[1]).unwrap();
        assert_eq!(daily.missing, ["Reward_", "Close"]);
        assert!(
            !daily.json.contains("\"pictures\""),
            "no pictures, no key: reads exactly as before"
        );
        assert!(daily.pictures_note().contains("2 pictures aren't saved"));

        // Another PC without the picture.
        let dst = temp_dir("export-dst");
        let mut import = parse_import(&export.json).unwrap();
        assert_eq!(import.automations.len(), 1);
        assert_eq!(import.pictures.len(), 1);
        assert!(import_conflicts_in(&dst, &import).is_empty());
        let rep = save_imported_pictures_in(&dst, &mut import, SameName::Replace).unwrap();
        assert_eq!(rep.saved, ["Reward"]);
        assert_eq!(
            fs::read(dst.join("Reward.png")).unwrap(),
            fs::read(src.join("Reward.png")).unwrap()
        );
        assert!(
            dst.join("Reward.json").is_file(),
            "where it was cut out comes along"
        );

        // The same import again: nothing to ask, nothing written.
        let mut again = parse_import(&export.json).unwrap();
        assert!(import_conflicts_in(&dst, &again).is_empty());
        let rep = save_imported_pictures_in(&dst, &mut again, SameName::Replace).unwrap();
        assert_eq!(rep.already_here, ["Reward"]);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn same_name_pictures_are_replaced_kept_or_both_kept() {
        let src = temp_dir("same-src");
        save(&src, "Reward", 1);
        let export = export_automation_from(&src, &sample_automations()[0]).unwrap();
        for (same, tag) in [
            (SameName::Replace, "r"),
            (SameName::KeepMine, "m"),
            (SameName::KeepBoth, "b"),
        ] {
            let dst = temp_dir(&format!("same-dst-{tag}"));
            save(&dst, "Reward", 9);
            let mine = fs::read(dst.join("Reward.png")).unwrap();
            let mut import = parse_import(&export.json).unwrap();
            assert_eq!(import_conflicts_in(&dst, &import), ["Reward"]);
            let rep = save_imported_pictures_in(&dst, &mut import, same).unwrap();
            let now = fs::read(dst.join("Reward.png")).unwrap();
            let steps: Vec<_> = import.automations[0]
                .steps
                .iter()
                .filter_map(|s| s.picture())
                .collect();
            match same {
                SameName::Replace => {
                    assert_ne!(now, mine);
                    assert_eq!(rep.saved, ["Reward"]);
                    assert_eq!(steps, ["Reward", "reward", "Reward"]);
                }
                SameName::KeepMine => {
                    assert_eq!(now, mine);
                    assert_eq!(rep.kept_mine, ["Reward"]);
                }
                SameName::KeepBoth => {
                    assert_eq!(now, mine);
                    assert!(dst.join("Reward 2.png").is_file());
                    assert_eq!(
                        rep.renamed,
                        [("Reward".to_string(), "Reward 2".to_string())]
                    );
                    assert_eq!(
                        steps,
                        ["Reward 2", "Reward 2", "Reward 2"],
                        "imported steps use the new name"
                    );
                    assert!(rep.note().contains("'Reward' kept as 'Reward 2'"));
                }
            }
            let _ = fs::remove_dir_all(&dst);
        }
        let _ = fs::remove_dir_all(&src);
    }

    #[test]
    fn old_exports_and_stores_still_import() {
        // An export from before pictures were carried.
        let old = r#"{"id":"x","name":"Old","steps":[{"kind":"tap_image","image":"Reward"}]}"#;
        let import = parse_import(old).unwrap();
        assert_eq!(import.automations[0].name, "Old");
        assert!(import.pictures.is_empty() && import.skipped.is_empty());
        // A list, and a whole automations.json with a BOM.
        assert_eq!(
            parse_import(&format!("[{old},{old}]"))
                .unwrap()
                .automations
                .len(),
            2
        );
        let store = format!("\u{feff}{{\"automations\":[{old}]}}");
        assert_eq!(parse_import(&store).unwrap().automations.len(), 1);
        assert!(parse_import("{nope")
            .unwrap_err()
            .starts_with("Invalid JSON"));
        assert!(parse_import(r#"{"name":"no steps"}"#).is_err());
    }

    #[test]
    fn bad_pictures_in_an_import_are_left_out() {
        let text = r#"{"id":"x","name":"A","steps":[],"pictures":{
            "..\\evil":{"png_base64":"iVBORw0KGgo="},
            "CON":{"png_base64":"iVBORw0KGgo="},
            "Junk":{"png_base64":"not base64"},
            "Fake":{"png_base64":"iVBORw0KGgoAAAAA"}}}"#;
        let import = parse_import(text).unwrap();
        assert!(import.pictures.is_empty());
        assert_eq!(import.skipped.len(), 4, "{:?}", import.skipped);
    }

    #[test]
    fn a_picture_claiming_a_huge_size_is_left_out_of_an_import() {
        let bomb = base64_encode(&imagematch::tests::png_claiming(1_000_000, 1_000_000));
        let text = format!(r#"{{"id":"x","name":"A","steps":[],"pictures":{{"big":{{"png_base64":"{bomb}"}}}}}}"#);
        let import = parse_import(&text).unwrap();
        assert!(import.pictures.is_empty());
        assert_eq!(import.skipped, vec!["'big' (damaged or too big)".to_string()]);
    }

    #[test]
    fn imported_automations_never_keep_a_schedule() {
        let text = r#"{"automations":[
            {"id":"a","name":"Every hour","steps":[],"schedule_mins":60},
            {"id":"b","name":"By hand","steps":[]}]}"#;
        let import = parse_import(text).unwrap();
        assert_eq!(import.schedules_off, 1);
        assert!(import.automations.iter().all(|a| a.schedule_mins == 0));
        let one = parse_import(r#"{"id":"c","name":"Solo","steps":[],"schedule_mins":5}"#).unwrap();
        assert_eq!((one.schedules_off, one.automations[0].schedule_mins), (1, 0));
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_label(900), "900 bytes");
        assert_eq!(size_label(12 * 1024 + 1), "13 KB");
        assert_eq!(size_label(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}

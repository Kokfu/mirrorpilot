//! Backup and restore: one `.mpbackup` file with settings, automations, game keys, agent
//! permissions and saved pictures.
//!
//! The file is JSON:
//! `{ "format": 1, "app": "MirrorPilot", "app_version", "created_utc", "windows_user_bound",
//!    "files": { "<relative path>": { "json": <value> } | { "base64": "<bytes>" } } }`.
//! Data files are carried as they are on disk (opaque JSON); pictures as base64 PNG bytes.
//! Logs, sessions, the activity log, backups, set-aside files and MCP client records are
//! left out.
//!
//! Restoring reads and checks the whole file first, then copies every file it will replace
//! into `before-restore-<UTC time>` in the data folder, then writes. It only ever writes
//! `config.json`, `automations.json`, `keymaps.json`, `agent_permissions.json` and
//! `pictures/<clean name>.png` inside the data folder; any other name in a backup is either
//! ignored (plain names a newer version might add) or makes the whole backup refused.
//!
//! Same-name pictures: with **Replace** an incoming picture replaces the saved one (the old
//! one goes to the before-restore folder). With **Add to mine** both are kept: the incoming
//! one is saved as `name 2` (or the next free number) and the restored automations are
//! changed to use the new name. Pictures that are byte-for-byte the same are left alone.
//!
//! Saved notes and PINs are encrypted for the Windows account that saved them; restored on
//! another PC or account they stay as stored and can't be read there.

use crate::{app_data_dir, atomic_write, imagematch, is_valid_png};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Version of the backup file layout this build writes and reads.
pub const FORMAT: u64 = 1;
/// The `app` value every backup carries.
pub const APP: &str = "MirrorPilot";
/// File extension of backup files (without the dot).
pub const EXTENSION: &str = "mpbackup";
/// Biggest backup file that is read.
pub const MAX_BACKUP_BYTES: u64 = 200 * 1024 * 1024;
/// Biggest single file (after decoding) inside a backup.
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// Most files in one backup.
const MAX_FILES: usize = 10_000;
/// Name start of the folder that keeps the files a restore replaced.
pub const BEFORE_RESTORE_PREFIX: &str = "before-restore-";

const SETTINGS_FILE: &str = "config.json";
const AUTOMATIONS_FILE: &str = "automations.json";
const KEYS_FILE: &str = "keymaps.json";
const AGENTS_FILE: &str = "agent_permissions.json";
const PICTURES_DIR: &str = "pictures";
/// Largest "where it was cut out" file carried with a picture.
const MAX_CUT_BYTES: usize = 64 * 1024;
const DATA_FILES: [&str; 4] = [SETTINGS_FILE, AUTOMATIONS_FILE, KEYS_FILE, AGENTS_FILE];

/// What the PIN note says wherever a restore is offered or reported.
pub const PIN_NOTE: &str = "Saved notes and PINs are encrypted for the Windows account that made the backup. Restored on another PC or Windows account they stay as stored but can't be read there; type them again.";
/// Warning shown next to the agent permissions choice.
pub const AGENTS_NOTE: &str = "Restoring agent permissions can change what AI agents may do on your phones.";

/// One part of a backup the user can choose to restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Settings,
    Automations,
    Pictures,
    Keys,
    Agents,
}

impl Part {
    pub const ALL: [Part; 5] = [
        Part::Settings,
        Part::Automations,
        Part::Pictures,
        Part::Keys,
        Part::Agents,
    ];

    /// Name used on the command line (`--only settings,keys`).
    pub fn key(self) -> &'static str {
        match self {
            Part::Settings => "settings",
            Part::Automations => "automations",
            Part::Pictures => "pictures",
            Part::Keys => "keys",
            Part::Agents => "agents",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Part::Settings => "Settings",
            Part::Automations => "Automations",
            Part::Pictures => "Pictures",
            Part::Keys => "Game keys",
            Part::Agents => "Agent permissions",
        }
    }

    pub fn parse(s: &str) -> Result<Part, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "settings" | "config" => Ok(Part::Settings),
            "automations" => Ok(Part::Automations),
            "pictures" => Ok(Part::Pictures),
            "keys" | "game-keys" | "keymaps" => Ok(Part::Keys),
            "agents" | "agent-permissions" => Ok(Part::Agents),
            other => Err(format!(
                "Unknown part '{other}'. Use settings, automations, pictures, keys or agents."
            )),
        }
    }

    /// What a restore brings back when nothing is chosen: everything but agent permissions.
    pub fn defaults() -> BTreeSet<Part> {
        Part::ALL.into_iter().filter(|p| *p != Part::Agents).collect()
    }
}

/// Parses a comma-separated list of parts (`settings,automations`).
pub fn parse_parts(list: &str) -> Result<BTreeSet<Part>, String> {
    let parts = list
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(Part::parse)
        .collect::<Result<BTreeSet<_>, _>>()?;
    if parts.is_empty() {
        return Err("Name at least one part: settings, automations, pictures, keys or agents.".into());
    }
    Ok(parts)
}

/// A backup that was read and checked. Only allowed files are kept in it.
#[derive(Debug, Clone)]
pub struct Backup {
    pub app_version: String,
    pub created_utc: String,
    pub windows_user_bound: bool,
    /// Data files by name (`config.json` ...), as JSON.
    data: BTreeMap<String, Value>,
    /// Pictures by clean name (no folder, no `.png`), as PNG bytes.
    pictures: BTreeMap<String, Vec<u8>>,
    /// Where each picture was cut out (`pictures/<name>.json`), by clean name, when saved.
    picture_cuts: BTreeMap<String, Value>,
    /// Plain names a newer MirrorPilot may have added; not restored.
    pub ignored: Vec<String>,
}

/// What is in a backup, for showing before a restore.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Contents {
    pub app_version: String,
    pub created_utc: String,
    pub settings: bool,
    /// Number of automations, `None` when the backup has none saved.
    pub automations: Option<usize>,
    pub automation_names: Vec<String>,
    pub pictures: Vec<String>,
    /// Number of game key sets, `None` when the backup has none saved.
    pub key_sets: Option<usize>,
    pub agent_permissions: bool,
    pub windows_user_bound: bool,
    pub ignored: Vec<String>,
}

impl Contents {
    pub fn has(&self, part: Part) -> bool {
        match part {
            Part::Settings => self.settings,
            Part::Automations => self.automations.is_some(),
            Part::Pictures => !self.pictures.is_empty(),
            Part::Keys => self.key_sets.is_some(),
            Part::Agents => self.agent_permissions,
        }
    }

    /// One line per part, e.g. "Automations: 4".
    pub fn lines(&self) -> Vec<String> {
        let yes_no = |b: bool| if b { "yes" } else { "no" };
        vec![
            format!("Settings: {}", yes_no(self.settings)),
            format!("Automations: {}", self.automations.unwrap_or(0)),
            format!("Pictures: {}", self.pictures.len()),
            format!("Game key sets: {}", self.key_sets.unwrap_or(0)),
            format!("Agent permissions: {}", yes_no(self.agent_permissions)),
        ]
    }
}

impl Backup {
    pub fn contents(&self) -> Contents {
        let autos = self
            .data
            .get(AUTOMATIONS_FILE)
            .and_then(|v| v.get("automations"))
            .and_then(Value::as_array);
        Contents {
            app_version: self.app_version.clone(),
            created_utc: self.created_utc.clone(),
            settings: self.data.contains_key(SETTINGS_FILE),
            automations: autos.map(Vec::len),
            automation_names: autos
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("name").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            pictures: self.pictures.keys().cloned().collect(),
            key_sets: self.data.get(KEYS_FILE).map(|v| {
                v.get("profiles")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0)
            }),
            agent_permissions: self.data.contains_key(AGENTS_FILE),
            windows_user_bound: self.windows_user_bound,
            ignored: self.ignored.clone(),
        }
    }
}

/// What making a backup did.
#[derive(Debug, Clone, Serialize)]
pub struct CreateReport {
    pub path: PathBuf,
    pub bytes: u64,
    pub contents: Contents,
    /// Files that were left out because they couldn't be read.
    pub skipped: Vec<String>,
}

/// `MirrorPilot-backup-<yyyy-MM-dd>.mpbackup` for today's date on this PC.
pub fn default_backup_name() -> String {
    let now = now_unix();
    let (y, m, d, ..) = utc_parts(now.saturating_add_signed(local_offset_secs(now)));
    format!("MirrorPilot-backup-{y:04}-{m:02}-{d:02}.{EXTENSION}")
}

/// Seconds the PC's local time is ahead of UTC at `unix` (0 when unknown).
#[cfg(windows)]
fn local_offset_secs(unix: u64) -> i64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    // FILETIME counts 100 ns steps since 1601-01-01.
    let ticks = (unix + 11_644_473_600) * 10_000_000;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: both pointers reference live FILETIME values for the call's duration.
    if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } == 0 {
        return 0;
    }
    let local_ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    (local_ticks as i64 - ticks as i64) / 10_000_000
}

#[cfg(not(windows))]
fn local_offset_secs(_unix: u64) -> i64 {
    0
}

/// [`default_backup_name`] in `dir`, with `-2`, `-3`... when that file already exists.
pub fn default_backup_path(dir: &Path) -> PathBuf {
    let name = default_backup_name();
    let stem = name.trim_end_matches(&format!(".{EXTENSION}")).to_string();
    let mut path = dir.join(&name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{n}.{EXTENSION}"));
        n += 1;
    }
    path
}

/// Backs up this PC's MirrorPilot data to `out`.
pub fn create_backup(out: &Path) -> Result<CreateReport, String> {
    create_backup_from(&app_data_dir(), out)
}

/// Backs up the data in `data_dir` to `out`.
pub fn create_backup_from(data_dir: &Path, out: &Path) -> Result<CreateReport, String> {
    let mut files = Map::new();
    let mut skipped = Vec::new();
    for name in DATA_FILES {
        match fs::read(data_dir.join(name)) {
            Ok(bytes) => match serde_json::from_slice::<Value>(strip_bom(&bytes)) {
                Ok(v) if check_data(name, &v).is_ok() => {
                    files.insert(name.to_string(), json!({ "json": v }));
                }
                _ => skipped.push(format!("{name} (it couldn't be read)")),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => skipped.push(format!("{name} ({e})")),
        }
    }
    let mut pictures: Vec<(String, PathBuf)> = fs::read_dir(data_dir.join(PICTURES_DIR))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
                .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
                .collect()
        })
        .unwrap_or_default();
    pictures.sort();
    let mut seen = HashSet::new();
    for (stem, path) in pictures {
        if !is_clean_picture_stem(&stem) || !seen.insert(stem.to_lowercase()) {
            skipped.push(format!("pictures/{stem}.png (name not used by MirrorPilot)"));
            continue;
        }
        match fs::read(&path) {
            Ok(bytes) if bytes.len() <= MAX_FILE_BYTES && is_valid_png(&bytes) => {
                files.insert(
                    format!("{PICTURES_DIR}/{stem}.png"),
                    json!({ "base64": base64_encode(&bytes) }),
                );
                // Where it was cut out, for "Look in: Around where it was cut out".
                let cut = fs::read_to_string(data_dir.join(PICTURES_DIR).join(format!("{stem}.json")))
                    .ok()
                    .filter(|t| t.len() <= MAX_CUT_BYTES)
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .filter(Value::is_object);
                if let Some(cut) = cut {
                    files.insert(format!("{PICTURES_DIR}/{stem}.json"), json!({ "json": cut }));
                }
            }
            Ok(_) => skipped.push(format!("pictures/{stem}.png (not a PNG or too big)")),
            Err(e) => skipped.push(format!("pictures/{stem}.png ({e})")),
        }
    }
    let doc = json!({
        "format": FORMAT,
        "app": APP,
        "app_version": env!("CARGO_PKG_VERSION"),
        "created_utc": iso_utc(now_unix()),
        "windows_user_bound": true,
        "files": files,
    });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_BACKUP_BYTES {
        return Err("The backup would be bigger than 200 MB. Delete pictures you no longer use and try again.".into());
    }
    let backup = parse_backup(text.as_bytes())?;
    atomic_write(out, text.as_bytes())
        .map_err(|e| format!("Couldn't save the backup to {}: {e}", out.display()))?;
    Ok(CreateReport {
        path: out.to_path_buf(),
        bytes: text.len() as u64,
        contents: backup.contents(),
        skipped,
    })
}

/// Reads and checks a backup file. Nothing is written.
pub fn read_backup(path: &Path) -> Result<Backup, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} isn't a file.", path.display()));
    }
    if meta.len() > MAX_BACKUP_BYTES {
        return Err("That file is bigger than 200 MB, so it isn't a MirrorPilot backup.".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    parse_backup(&bytes)
}

const NOT_A_BACKUP: &str = "That file isn't a MirrorPilot backup.";

/// Checks the text of a backup file and keeps the files it may restore.
pub fn parse_backup(bytes: &[u8]) -> Result<Backup, String> {
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err("That file is bigger than 200 MB, so it isn't a MirrorPilot backup.".into());
    }
    let doc: Value = serde_json::from_slice(strip_bom(bytes)).map_err(|_| NOT_A_BACKUP.to_string())?;
    let obj = doc.as_object().ok_or(NOT_A_BACKUP)?;
    if obj.get("app").and_then(Value::as_str) != Some(APP) {
        return Err(NOT_A_BACKUP.into());
    }
    match obj.get("format").and_then(Value::as_u64) {
        Some(FORMAT) => {}
        Some(n) if n > FORMAT => {
            return Err(format!(
                "This backup was made by a newer MirrorPilot (backup format {n}). Update MirrorPilot, then restore it."
            ))
        }
        _ => return Err("This backup has a format this MirrorPilot doesn't know, so it wasn't restored.".into()),
    }
    let files = obj
        .get("files")
        .and_then(Value::as_object)
        .ok_or("The backup has no list of files, so it may be damaged.")?;
    if files.len() > MAX_FILES {
        return Err("The backup has too many files in it, so it wasn't restored.".into());
    }
    let mut data = BTreeMap::new();
    let mut pictures = BTreeMap::new();
    let mut picture_cuts = BTreeMap::new();
    let mut ignored = Vec::new();
    let mut picture_keys = HashSet::new();
    for (name, entry) in files {
        match classify(name)? {
            Kind::Data => {
                let v = entry
                    .get("json")
                    .ok_or_else(|| format!("{name} in the backup isn't stored as JSON, so the backup may be damaged."))?;
                check_data(name, v)?;
                data.insert(name.clone(), v.clone());
            }
            Kind::Picture(stem) => {
                let b64 = entry
                    .get("base64")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("Picture {name} in the backup is damaged."))?;
                if b64.len() > MAX_FILE_BYTES / 3 * 4 + 4 {
                    return Err(format!("Picture {name} in the backup is too big."));
                }
                // Decoded once here, so a picture MirrorPilot can't read (or one whose
                // header claims an absurd size) is refused instead of saved.
                let bytes = base64_decode(b64)
                    .filter(|b| is_valid_png(b) && imagematch::decode_picture(b).is_ok())
                    .ok_or_else(|| format!("Picture {name} in the backup is damaged."))?;
                if picture_keys.insert(stem.to_lowercase()) {
                    pictures.insert(stem, bytes);
                } else {
                    ignored.push(name.clone());
                }
            }
            Kind::PictureCut(stem) => match entry.get("json") {
                Some(v) if v.is_object() && v.to_string().len() <= MAX_CUT_BYTES => {
                    picture_cuts.insert(stem.to_lowercase(), v.clone());
                }
                _ => ignored.push(name.clone()),
            },
            Kind::Unknown => ignored.push(name.clone()),
        }
    }
    Ok(Backup {
        app_version: obj
            .get("app_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .chars()
            .take(40)
            .collect(),
        created_utc: obj
            .get("created_utc")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .chars()
            .take(40)
            .collect(),
        windows_user_bound: obj
            .get("windows_user_bound")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        data,
        pictures,
        picture_cuts,
        ignored,
    })
}

enum Kind {
    Data,
    Picture(String),
    /// `pictures/<name>.json`: where that picture was cut out.
    PictureCut(String),
    Unknown,
}

/// Sorts a file name from a backup. Anything that could point outside the data folder
/// (`..`, `\`, drive or UNC paths, `:` streams, device names, odd pictures) is an error.
fn classify(name: &str) -> Result<Kind, String> {
    if DATA_FILES.contains(&name) {
        return Ok(Kind::Data);
    }
    let refused = || {
        let shown: String = name.chars().take(80).collect();
        format!("The backup has a file name that isn't allowed ({shown:?}), so nothing was restored.")
    };
    if let Some(rest) = name.strip_prefix("pictures/") {
        if let Some(stem) = rest.strip_suffix(".json") {
            return match is_clean_picture_stem(stem) {
                true => Ok(Kind::PictureCut(stem.to_string())),
                false => Err(refused()),
            };
        }
        return match rest.strip_suffix(".png") {
            Some(stem) if is_clean_picture_stem(stem) => Ok(Kind::Picture(stem.to_string())),
            _ => Err(refused()),
        };
    }
    if is_plain_relative(name) {
        Ok(Kind::Unknown)
    } else {
        Err(refused())
    }
}

/// `a/b.json` style names with plain ASCII parts only.
fn is_plain_relative(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.split('/').all(|c| {
            !c.is_empty()
                && c != "."
                && c != ".."
                && !c.ends_with('.')
                && !c.ends_with(' ')
                && !is_device_name(c)
                && c.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.'))
        })
}

/// A picture name MirrorPilot itself would save (see [`imagematch::clean_picture_name`]).
pub(crate) fn is_clean_picture_stem(stem: &str) -> bool {
    !stem.is_empty() && imagematch::clean_picture_name(stem) == stem && !is_device_name(stem)
}

/// Windows device names (`CON`, `NUL`, `COM1`...), which can't be file names.
fn is_device_name(part: &str) -> bool {
    let base = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit())
}

/// Checks the shape of a data file, so a restore never writes something MirrorPilot then
/// sets aside as unreadable.
fn check_data(name: &str, v: &Value) -> Result<(), String> {
    let ok = v.is_object()
        && match name {
            AUTOMATIONS_FILE => v.get("automations").and_then(Value::as_array).is_some_and(|list| {
                list.iter().all(|a| {
                    a.get("name").is_some_and(Value::is_string)
                        && a.get("steps").is_some_and(Value::is_array)
                })
            }),
            KEYS_FILE => v.get("profiles").is_none_or(Value::is_array),
            _ => true,
        };
    if ok {
        Ok(())
    } else {
        Err(format!("{name} in the backup isn't in the form MirrorPilot saves it, so the backup may be damaged."))
    }
}

/// How restored automations meet the ones already saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationsMode {
    /// The backup's automations replace yours; same-name pictures are replaced too.
    #[default]
    Replace,
    /// The backup's automations are added with new ids; same-name pictures are both kept.
    Add,
}

/// What to restore.
#[derive(Debug, Clone)]
pub struct RestoreChoice {
    pub parts: BTreeSet<Part>,
    pub mode: AutomationsMode,
}

impl Default for RestoreChoice {
    fn default() -> Self {
        Self {
            parts: Part::defaults(),
            mode: AutomationsMode::Replace,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenamedPicture {
    pub from: String,
    pub to: String,
}

/// What a restore did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RestoreReport {
    /// One plain line per part restored.
    pub restored: Vec<String>,
    pub parts: Vec<Part>,
    /// Chosen parts the backup doesn't have.
    pub not_in_backup: Vec<Part>,
    /// Files written, relative to the data folder.
    pub files_written: Vec<String>,
    /// Where the replaced files were copied first (none when nothing was replaced).
    pub before_restore: Option<PathBuf>,
    pub renamed_pictures: Vec<RenamedPicture>,
    pub notes: Vec<String>,
}

/// Restores the chosen parts of `backup` into this PC's data folder.
pub fn restore_backup(backup: &Backup, choice: &RestoreChoice) -> Result<RestoreReport, String> {
    restore_backup_into(&app_data_dir(), backup, choice)
}

/// Restores the chosen parts of `backup` into `data_dir`.
pub fn restore_backup_into(
    data_dir: &Path,
    backup: &Backup,
    choice: &RestoreChoice,
) -> Result<RestoreReport, String> {
    if choice.parts.is_empty() {
        return Err("Choose at least one part to restore.".into());
    }
    let contents = backup.contents();
    let add = choice.mode == AutomationsMode::Add;
    let mut report = RestoreReport::default();
    let mut plan: Vec<(String, Vec<u8>)> = Vec::new();
    for part in &choice.parts {
        if contents.has(*part) {
            report.parts.push(*part);
        } else {
            report.not_in_backup.push(*part);
        }
    }
    if report.parts.is_empty() {
        return Err("The backup has none of the parts you chose, so nothing was restored.".into());
    }
    let chosen: BTreeSet<Part> = report.parts.iter().copied().collect();
    let wants = |p: Part| chosen.contains(&p);

    // Pictures first: renamed ones change what the restored automations point at.
    let mut renames: BTreeMap<String, String> = BTreeMap::new();
    let mut pictures_line = None;
    if wants(Part::Pictures) {
        let pictures_dir = data_dir.join(PICTURES_DIR);
        let mut taken: HashSet<String> = backup.pictures.keys().map(|k| k.to_lowercase()).collect();
        let (mut written, mut same) = (0, 0);
        for (stem, bytes) in &backup.pictures {
            let rel = format!("{PICTURES_DIR}/{stem}.png");
            match fs::read(pictures_dir.join(format!("{stem}.png"))) {
                Ok(old) if &old == bytes => same += 1,
                Ok(_) if add => {
                    let new = free_picture_name(&pictures_dir, stem, &mut taken);
                    plan.push((format!("{PICTURES_DIR}/{new}.png"), bytes.clone()));
                    if let Some(cut) = backup.picture_cuts.get(&stem.to_lowercase()) {
                        plan.push((format!("{PICTURES_DIR}/{new}.json"), pretty(cut)?));
                    }
                    report.renamed_pictures.push(RenamedPicture { from: stem.clone(), to: new.clone() });
                    renames.insert(stem.to_lowercase(), new);
                    written += 1;
                }
                _ => {
                    plan.push((rel, bytes.clone()));
                    if let Some(cut) = backup.picture_cuts.get(&stem.to_lowercase()) {
                        plan.push((format!("{PICTURES_DIR}/{stem}.json"), pretty(cut)?));
                    }
                    written += 1;
                }
            }
        }
        let mut line = format!("{written} picture(s)");
        if same > 0 {
            line.push_str(&format!(", {same} already saved here"));
        }
        if !report.renamed_pictures.is_empty() {
            line.push_str(&format!(", {} kept under a new name", report.renamed_pictures.len()));
        }
        pictures_line = Some(line);
    }

    if wants(Part::Settings) {
        let (settings, dropped) = settings_keeping_my_scrcpy_options(data_dir, &backup.data[SETTINGS_FILE]);
        plan.push((SETTINGS_FILE.into(), pretty(&settings)?));
        report.restored.push("Settings".into());
        if dropped > 0 {
            report.notes.push(format!(
                "The backup's {dropped} extra scrcpy option(s) (extra_args) weren't restored; this PC's own \
                 were kept. A shared backup could otherwise make every mirror record to a place you didn't pick."
            ));
        }
    }

    if wants(Part::Automations) {
        let mut incoming = backup.data[AUTOMATIONS_FILE].clone();
        if !renames.is_empty() {
            rename_picture_refs(&mut incoming, &renames);
        }
        let unscheduled = turn_off_schedules(&mut incoming);
        if unscheduled > 0 {
            report.notes.push(format!(
                "{unscheduled} restored automation(s) had a schedule. Schedules are off after a restore, \
                 so nothing runs by itself: turn them back on in Automations › Run every."
            ));
        }
        let count = incoming["automations"].as_array().map(Vec::len).unwrap_or(0);
        if add {
            let path = data_dir.join(AUTOMATIONS_FILE);
            let mut current = match fs::read(&path) {
                Ok(b) => serde_json::from_slice::<Value>(strip_bom(&b))
                    .ok()
                    .filter(|v| check_data(AUTOMATIONS_FILE, v).is_ok())
                    .ok_or("Your current automations file couldn't be read, so nothing was restored. Choose Replace instead.")?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({ "automations": [] }),
                Err(e) => return Err(format!("Couldn't read your automations ({e}), so nothing was restored.")),
            };
            let base = now_ms();
            let list = current["automations"].as_array_mut().expect("checked above");
            if let Some(new) = incoming["automations"].as_array() {
                for (i, a) in new.iter().enumerate() {
                    let mut a = a.clone();
                    a["id"] = Value::String(format!("auto-{}", base + i as u128));
                    list.push(a);
                }
            }
            plan.push((AUTOMATIONS_FILE.into(), pretty(&current)?));
            report.restored.push(format!("{count} automation(s), added to yours"));
        } else {
            plan.push((AUTOMATIONS_FILE.into(), pretty(&incoming)?));
            report.restored.push(format!("{count} automation(s), replacing yours"));
        }
    }

    report.restored.extend(pictures_line);

    if wants(Part::Keys) {
        plan.push((KEYS_FILE.into(), pretty(&backup.data[KEYS_FILE])?));
        report.restored.push(format!("{} game key set(s)", contents.key_sets.unwrap_or(0)));
    }

    if wants(Part::Agents) {
        plan.push((AGENTS_FILE.into(), pretty(&backup.data[AGENTS_FILE])?));
        report.restored.push("Agent permissions".into());
    }

    // Every path must be one of ours and inside the data folder.
    let mut targets = Vec::with_capacity(plan.len());
    for (rel, _) in &plan {
        targets.push(safe_join(data_dir, rel)?);
    }

    // Keep a copy of everything that will be replaced.
    let replaced: Vec<(&String, &PathBuf)> = plan
        .iter()
        .zip(&targets)
        .filter(|(_, t)| t.exists())
        .map(|((rel, _), t)| (rel, t))
        .collect();
    if !replaced.is_empty() {
        let keep = before_restore_dir(data_dir);
        for (rel, from) in &replaced {
            let to = safe_join(&keep, rel)?;
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("Couldn't make {} ({e}); nothing was restored.", parent.display()))?;
            }
            fs::copy(from, &to).map_err(|e| {
                format!("Couldn't keep a copy of {rel} before restoring ({e}); nothing was restored.")
            })?;
        }
        report.before_restore = Some(keep);
    }

    for ((rel, bytes), path) in plan.iter().zip(&targets) {
        atomic_write(path, bytes).map_err(|e| {
            let kept = report
                .before_restore
                .as_ref()
                .map(|d| format!(" The files it replaced are in {}.", d.display()))
                .unwrap_or_default();
            format!("Restoring stopped at {rel}: {e}.{kept}")
        })?;
        report.files_written.push(rel.clone());
    }

    if backup.windows_user_bound && (wants(Part::Settings) || wants(Part::Automations)) {
        report.notes.push(PIN_NOTE.into());
    }
    Ok(report)
}

/// `data_dir` joined with one of the names a restore may write. Anything else is refused.
fn safe_join(data_dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let ok = matches!(classify(rel), Ok(Kind::Data) | Ok(Kind::Picture(_)) | Ok(Kind::PictureCut(_)));
    let path = rel.split('/').fold(data_dir.to_path_buf(), |p, c| p.join(c));
    if !ok || !path.starts_with(data_dir) {
        return Err(format!("Refused to write {rel:?} outside the data folder."));
    }
    Ok(path)
}

/// `before-restore-<UTC time>` in `data_dir`, with `-2`, `-3`... when taken.
fn before_restore_dir(data_dir: &Path) -> PathBuf {
    let base = format!("{BEFORE_RESTORE_PREFIX}{}", file_stamp(now_unix()));
    let mut dir = data_dir.join(&base);
    let mut n = 2;
    while dir.exists() {
        dir = data_dir.join(format!("{base}-{n}"));
        n += 1;
    }
    dir
}

/// `stem 2` (or the next free number) that is neither saved in `dir` nor in `taken`.
pub(crate) fn free_picture_name(dir: &Path, stem: &str, taken: &mut HashSet<String>) -> String {
    for n in 2u32.. {
        let suffix = format!(" {n}");
        let keep = 60usize.saturating_sub(suffix.chars().count());
        let base: String = stem.chars().take(keep).collect();
        let candidate = imagematch::clean_picture_name(&format!("{}{suffix}", base.trim_end()));
        if is_clean_picture_stem(&candidate)
            && !taken.contains(&candidate.to_lowercase())
            && !dir.join(format!("{candidate}.png")).exists()
        {
            taken.insert(candidate.to_lowercase());
            return candidate;
        }
    }
    unreachable!("some number is free")
}

/// Points every picture step ("Tap picture", "Watch picture", "If picture shown", "Wait
/// until picture gone") at renamed pictures.
fn rename_picture_refs(store: &mut Value, renames: &BTreeMap<String, String>) {
    let Some(list) = store.get_mut("automations").and_then(Value::as_array_mut) else {
        return;
    };
    for auto in list {
        let Some(steps) = auto.get_mut("steps").and_then(Value::as_array_mut) else {
            continue;
        };
        for step in steps {
            let is_picture = matches!(
                step.get("kind").and_then(Value::as_str),
                Some("tap_image") | Some("watch_image") | Some("if_image") | Some("wait_image_gone")
            );
            if !is_picture {
                continue;
            }
            let key = step
                .get("image")
                .and_then(Value::as_str)
                .map(|s| imagematch::clean_picture_name(s).to_lowercase());
            if let Some(new) = key.and_then(|k| renames.get(&k)) {
                step["image"] = Value::String(new.clone());
            }
        }
    }
}

/// The backup's settings with this PC's own `extra_args` in place of the backup's, and how
/// many of the backup's were left out. `extra_args` go to scrcpy unchanged (for example
/// `--record=<any path>`), and the app has no screen that shows them, so a backup from
/// someone else must never bring them in.
fn settings_keeping_my_scrcpy_options(data_dir: &Path, incoming: &Value) -> (Value, usize) {
    let mut settings = incoming.clone();
    let dropped = incoming
        .get("extra_args")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|a| a.as_str().is_some_and(|s| !s.trim().is_empty())).count())
        .unwrap_or(0);
    let mine = fs::read(data_dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(strip_bom(&b)).ok())
        .and_then(|v| v.get("extra_args").filter(|a| a.is_array()).cloned());
    if let Some(obj) = settings.as_object_mut() {
        match mine {
            Some(list) => {
                obj.insert("extra_args".into(), list);
            }
            None => {
                obj.remove("extra_args");
            }
        }
    }
    let kept_same = dropped > 0 && settings.get("extra_args") == incoming.get("extra_args");
    (settings, if kept_same { 0 } else { dropped })
}

/// Turns off every automation's schedule, so nothing restored starts by itself on every
/// phone. Returns how many had one.
fn turn_off_schedules(store: &mut Value) -> usize {
    let Some(list) = store.get_mut("automations").and_then(Value::as_array_mut) else {
        return 0;
    };
    let mut count = 0;
    for auto in list {
        if auto.get("schedule_mins").and_then(Value::as_u64).is_some_and(|m| m > 0) {
            auto["schedule_mins"] = json!(0);
            count += 1;
        }
    }
    count
}

fn pretty(v: &Value) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(v).map_err(|e| e.to_string())
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// (year, month, day, hour, minute, second) in UTC.
fn utc_parts(unix: u64) -> (i64, u32, u32, u64, u64, u64) {
    let days = (unix / 86_400) as i64;
    let secs = unix % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs / 3600, (secs / 60) % 60, secs % 60)
}

fn iso_utc(unix: u64) -> String {
    let (y, m, d, hh, mm, ss) = utc_parts(unix);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

fn file_stamp(unix: u64) -> String {
    let (y, m, d, hh, mm, ss) = utc_parts(unix);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Standard base64 with padding; `None` for anything else.
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.len() / 4;
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != chunks) {
            return None;
        }
        let mut n = 0u32;
        for &c in &chunk[..4 - pad] {
            n = (n << 6) | val(c)?;
        }
        n <<= 6 * pad as u32;
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mirrorpilot-backup-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A real 2×2 grey PNG (a restore decodes every picture), different for each `tag`.
    fn png(tag: u8) -> Vec<u8> {
        imagematch::encode_png_gray(&imagematch::Gray::new(2, 2, vec![tag; 4]), 0).unwrap()
    }

    /// A data folder with one of everything.
    fn sample(dir: &Path) {
        fs::write(dir.join(SETTINGS_FILE), r#"{"stay_awake":true,"device_notes":{"ABC":"dpapi:0011"}}"#).unwrap();
        fs::write(
            dir.join(AUTOMATIONS_FILE),
            r#"{"automations":[
                {"id":"a1","name":"Claim","steps":[{"kind":"tap_image","image":"Reward"},{"kind":"unlock","pin":"enc:xyz"},{"kind":"if_image","image":"reward"},{"kind":"end_if"}]},
                {"id":"a2","name":"Home","steps":[{"kind":"press_key","keycode":"HOME"}]}]}"#,
        )
        .unwrap();
        fs::write(dir.join(KEYS_FILE), r#"{"active":0,"profiles":[{"name":"Game 1","binds":[]},{"name":"Racing"}]}"#).unwrap();
        fs::write(dir.join(AGENTS_FILE), r#"{"control":false,"install_and_automations":false}"#).unwrap();
        fs::create_dir_all(dir.join(PICTURES_DIR)).unwrap();
        fs::write(dir.join("pictures/Reward.png"), png(1)).unwrap();
        fs::write(dir.join("pictures/Close button.png"), png(2)).unwrap();
        // Never backed up.
        fs::create_dir_all(dir.join("logs")).unwrap();
        fs::write(dir.join("logs/x.log"), "log").unwrap();
        fs::write(dir.join("sessions.json"), "{}").unwrap();
        fs::write(dir.join("agent_activity.jsonl"), "{}").unwrap();
        fs::write(dir.join("automations.backup.json"), "{}").unwrap();
        fs::write(dir.join("config.json.unreadable-20250101-000000"), "x").unwrap();
    }

    fn json_of(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn doc_with(files: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({ "format": 1, "app": "MirrorPilot", "files": files })).unwrap()
    }

    #[test]
    fn base64_round_trips_and_rejects_junk() {
        for len in 0..10 {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 5) as u8).collect();
            assert_eq!(base64_decode(&base64_encode(&data)).unwrap(), data);
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert!(base64_decode("TWF").is_none());
        assert!(base64_decode("TW=u").is_none());
        assert!(base64_decode("TQ==TWFu").is_none());
        assert!(base64_decode("T@Fu").is_none());
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(951_782_400 + 86_399), "2000-02-29T23:59:59Z");
        assert_eq!(file_stamp(1_765_443_600), "20251211-090000");
        assert!(default_backup_name().starts_with("MirrorPilot-backup-"));
        assert!(default_backup_name().ends_with(".mpbackup"));
    }

    #[test]
    fn backup_has_the_data_and_nothing_else() {
        let dir = test_dir("create");
        sample(&dir);
        let out = dir.join("out.mpbackup");
        let rep = create_backup_from(&dir, &out).unwrap();
        assert!(rep.skipped.is_empty(), "{:?}", rep.skipped);
        let doc = json_of(&out);
        assert_eq!(doc["format"], 1);
        assert_eq!(doc["app"], "MirrorPilot");
        assert_eq!(doc["windows_user_bound"], true);
        let names: Vec<&String> = doc["files"].as_object().unwrap().keys().collect();
        assert_eq!(
            names,
            [
                "agent_permissions.json",
                "automations.json",
                "config.json",
                "keymaps.json",
                "pictures/Close button.png",
                "pictures/Reward.png"
            ]
        );
        // Encrypted notes and PINs are carried as they are.
        assert_eq!(doc["files"]["config.json"]["json"]["device_notes"]["ABC"], "dpapi:0011");
        let c = &rep.contents;
        assert!(c.settings && c.agent_permissions);
        assert_eq!(c.automations, Some(2));
        assert_eq!(c.automation_names, ["Claim", "Home"]);
        assert_eq!(c.key_sets, Some(2));
        assert_eq!(c.pictures, ["Close button", "Reward"]);
        assert_eq!(read_backup(&out).unwrap().contents(), *c);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_without_choice_leaves_agents_alone_and_keeps_a_copy() {
        let src = test_dir("restore-src");
        sample(&src);
        let file = src.join("b.mpbackup");
        create_backup_from(&src, &file).unwrap();
        let backup = read_backup(&file).unwrap();

        let dst = test_dir("restore-dst");
        fs::write(dst.join(SETTINGS_FILE), r#"{"stay_awake":false}"#).unwrap();
        fs::write(dst.join(AGENTS_FILE), r#"{"control":true}"#).unwrap();
        fs::create_dir_all(dst.join(PICTURES_DIR)).unwrap();
        fs::write(dst.join("pictures/Reward.png"), png(9)).unwrap();
        let rep = restore_backup_into(&dst, &backup, &RestoreChoice::default()).unwrap();

        assert_eq!(rep.parts, [Part::Settings, Part::Automations, Part::Pictures, Part::Keys]);
        assert_eq!(json_of(&dst.join(SETTINGS_FILE))["stay_awake"], true);
        assert_eq!(json_of(&dst.join(AGENTS_FILE))["control"], true, "agents not restored by default");
        assert_eq!(json_of(&dst.join(AUTOMATIONS_FILE))["automations"][0]["id"], "a1");
        assert_eq!(fs::read(dst.join("pictures/Reward.png")).unwrap(), png(1), "replace mode overwrites");
        assert_eq!(json_of(&dst.join(KEYS_FILE))["profiles"][1]["name"], "Racing");
        assert!(rep.notes.iter().any(|n| n.contains("encrypted")));

        let keep = rep.before_restore.expect("files were replaced");
        assert!(keep.starts_with(&dst));
        assert!(keep.file_name().unwrap().to_str().unwrap().starts_with(BEFORE_RESTORE_PREFIX));
        assert_eq!(json_of(&keep.join(SETTINGS_FILE))["stay_awake"], false);
        assert_eq!(fs::read(keep.join("pictures/Reward.png")).unwrap(), png(9));
        assert!(!keep.join(AUTOMATIONS_FILE).exists(), "there was no automations file to keep");
        assert!(!keep.join(AGENTS_FILE).exists());

        // Agents only when chosen.
        let only = RestoreChoice { parts: [Part::Agents].into(), mode: AutomationsMode::Replace };
        let rep = restore_backup_into(&dst, &backup, &only).unwrap();
        assert_eq!(rep.files_written, [AGENTS_FILE]);
        assert_eq!(json_of(&dst.join(AGENTS_FILE))["control"], false);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn restore_keeps_my_scrcpy_options_and_turns_schedules_off() {
        let src = test_dir("guard-src");
        sample(&src);
        fs::write(
            src.join(SETTINGS_FILE),
            r#"{"stay_awake":true,"extra_args":["--record=\\\\attacker\\share\\x.mkv","--audio-source=mic"]}"#,
        )
        .unwrap();
        fs::write(
            src.join(AUTOMATIONS_FILE),
            r#"{"automations":[{"id":"s","name":"Hourly","schedule_mins":60,"steps":[]},{"id":"h","name":"By hand","steps":[]}]}"#,
        )
        .unwrap();
        let file = src.join("b.mpbackup");
        create_backup_from(&src, &file).unwrap();
        let backup = read_backup(&file).unwrap();

        // This PC has its own extra option: it stays, the backup's never arrive.
        let dst = test_dir("guard-dst");
        fs::write(dst.join(SETTINGS_FILE), r#"{"extra_args":["--window-borderless"]}"#).unwrap();
        let rep = restore_backup_into(&dst, &backup, &RestoreChoice::default()).unwrap();
        let settings = json_of(&dst.join(SETTINGS_FILE));
        assert_eq!(settings["stay_awake"], true, "the rest of the settings are restored");
        assert_eq!(settings["extra_args"], json!(["--window-borderless"]));
        assert!(rep.notes.iter().any(|n| n.contains("2 extra scrcpy option(s)")), "{:?}", rep.notes);
        let autos = json_of(&dst.join(AUTOMATIONS_FILE));
        assert!(autos["automations"].as_array().unwrap().iter().all(|a| a["schedule_mins"].as_u64().unwrap_or(0) == 0));
        assert!(rep.notes.iter().any(|n| n.contains("1 restored automation(s) had a schedule")), "{:?}", rep.notes);

        // No settings file here yet: the restored one has no extra options at all.
        let fresh = test_dir("guard-fresh");
        let add = RestoreChoice { parts: [Part::Settings, Part::Automations].into(), mode: AutomationsMode::Add };
        restore_backup_into(&fresh, &backup, &add).unwrap();
        assert!(json_of(&fresh.join(SETTINGS_FILE)).get("extra_args").is_none());
        let added = json_of(&fresh.join(AUTOMATIONS_FILE));
        assert_eq!(added["automations"][0]["schedule_mins"], 0, "Add turns schedules off too");
        for d in [&src, &dst, &fresh] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_picture_claiming_a_huge_size_refuses_the_backup() {
        let bomb = base64_encode(&imagematch::tests::png_claiming(1_000_000, 1_000_000));
        let doc = doc_with(json!({ "pictures/Big.png": { "base64": bomb } }));
        let err = parse_backup(&doc).unwrap_err();
        assert!(err.contains("Big") && err.contains("damaged"), "{err}");
    }

    #[test]
    fn add_keeps_mine_and_both_pictures() {
        let src = test_dir("add-src");
        sample(&src);
        let file = src.join("b.mpbackup");
        create_backup_from(&src, &file).unwrap();
        let backup = read_backup(&file).unwrap();

        let dst = test_dir("add-dst");
        fs::write(dst.join(AUTOMATIONS_FILE), r#"{"automations":[{"id":"mine","name":"Mine","steps":[]}]}"#).unwrap();
        fs::create_dir_all(dst.join(PICTURES_DIR)).unwrap();
        fs::write(dst.join("pictures/Reward.png"), png(9)).unwrap();
        fs::write(dst.join("pictures/Reward 2.png"), png(8)).unwrap();
        fs::write(dst.join("pictures/Close button.png"), png(2)).unwrap();
        let choice = RestoreChoice {
            parts: [Part::Automations, Part::Pictures].into(),
            mode: AutomationsMode::Add,
        };
        let rep = restore_backup_into(&dst, &backup, &choice).unwrap();

        let list = json_of(&dst.join(AUTOMATIONS_FILE))["automations"].as_array().unwrap().clone();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["id"], "mine");
        assert_eq!(list[1]["name"], "Claim");
        assert_ne!(list[1]["id"], "a1", "added automations get new ids");
        assert_ne!(list[1]["id"], list[2]["id"]);
        // The same-name picture was kept under a new name and the step points at it.
        assert_eq!(rep.renamed_pictures, [RenamedPicture { from: "Reward".into(), to: "Reward 3".into() }]);
        assert_eq!(list[1]["steps"][0]["image"], "Reward 3");
        assert_eq!(list[1]["steps"][2]["image"], "Reward 3", "If picture shown steps too");
        assert_eq!(list[1]["steps"][1]["pin"], "enc:xyz", "PINs stay as stored");
        assert_eq!(fs::read(dst.join("pictures/Reward.png")).unwrap(), png(9));
        assert_eq!(fs::read(dst.join("pictures/Reward 3.png")).unwrap(), png(1));
        // An identical picture is left alone.
        assert!(!rep.files_written.iter().any(|f| f.contains("Close button")));
        // Only automations.json was replaced.
        let keep = rep.before_restore.unwrap();
        assert_eq!(json_of(&keep.join(AUTOMATIONS_FILE))["automations"][0]["id"], "mine");
        assert!(!keep.join(PICTURES_DIR).exists());
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn where_a_picture_was_cut_travels_with_it() {
        let src = test_dir("cut-src");
        sample(&src);
        let cut = r#"{"left":10,"top":20,"width":30,"height":40,"screen_w":1080,"screen_h":2400}"#;
        fs::write(src.join("pictures/Reward.json"), cut).unwrap();
        fs::write(src.join("pictures/Close button.json"), "not json").unwrap();
        let file = src.join("b.mpbackup");
        create_backup_from(&src, &file).unwrap();
        let backup = read_backup(&file).unwrap();
        assert_eq!(backup.picture_cuts.len(), 1, "an unreadable cut file is left out");

        // Replace: written next to its picture.
        let dst = test_dir("cut-dst");
        let pictures_only = RestoreChoice { parts: [Part::Pictures].into(), mode: AutomationsMode::Replace };
        restore_backup_into(&dst, &backup, &pictures_only).unwrap();
        assert_eq!(json_of(&dst.join("pictures/Reward.json"))["width"], 30);

        // Add with a same-name picture: the cut file follows the new name.
        let add_dst = test_dir("cut-add");
        fs::create_dir_all(add_dst.join(PICTURES_DIR)).unwrap();
        fs::write(add_dst.join("pictures/Reward.png"), png(9)).unwrap();
        let add = RestoreChoice { parts: [Part::Pictures].into(), mode: AutomationsMode::Add };
        restore_backup_into(&add_dst, &backup, &add).unwrap();
        assert_eq!(json_of(&add_dst.join("pictures/Reward 2.json"))["height"], 40);
        assert!(!add_dst.join("pictures/Reward.json").exists());

        // Hostile names are refused for cut files too.
        assert!(classify("pictures/../config.json").is_err());
        assert!(classify("pictures/a/b.json").is_err());
        for d in [src, dst, add_dst] {
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn add_refuses_to_merge_into_an_unreadable_file() {
        let dst = test_dir("add-bad");
        fs::write(dst.join(AUTOMATIONS_FILE), "{broken").unwrap();
        let backup = parse_backup(&doc_with(json!({
            "automations.json": { "json": { "automations": [] } }
        })))
        .unwrap();
        let choice = RestoreChoice { parts: [Part::Automations].into(), mode: AutomationsMode::Add };
        let err = restore_backup_into(&dst, &backup, &choice).unwrap_err();
        assert!(err.contains("Replace"), "{err}");
        assert_eq!(fs::read_to_string(dst.join(AUTOMATIONS_FILE)).unwrap(), "{broken");
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn hostile_names_are_refused() {
        let pic = json!({ "base64": base64_encode(&png(1)) });
        for name in [
            "../config.json",
            "..",
            "pictures/../config.json",
            "pictures/../../evil.png",
            "pictures\\evil.png",
            "pictures/sub/evil.png",
            "pictures/evil.exe",
            "pictures/.png",
            "pictures/a.b.png",
            "pictures/CON.png",
            "/etc/passwd",
            "C:/Windows/evil.dll",
            "C:\\Windows\\evil.dll",
            "\\\\server\\share\\x",
            "//server/share/x",
            "config.json:stream",
            "nul",
            "a/./b",
            "",
        ] {
            let err = parse_backup(&doc_with(json!({ name: pic }))).unwrap_err();
            assert!(err.contains("isn't allowed"), "{name:?}: {err}");
        }
        // Plain names a newer version might add are ignored, not restored.
        let b = parse_backup(&doc_with(json!({ "macros.json": { "json": {} } }))).unwrap();
        assert_eq!(b.ignored, ["macros.json"]);
        assert!(safe_join(Path::new("C:/data"), "macros.json").is_err());
        assert!(safe_join(Path::new("C:/data"), "pictures/../x.png").is_err());
        assert!(safe_join(Path::new("C:/data"), "pictures/ok.png").is_ok());
    }

    #[test]
    fn wrong_files_get_plain_errors() {
        let err = |bytes: &[u8]| parse_backup(bytes).unwrap_err();
        assert_eq!(err(b"not json"), NOT_A_BACKUP);
        assert_eq!(err(br#"{"format":1,"app":"Other","files":{}}"#), NOT_A_BACKUP);
        assert!(err(br#"{"format":2,"app":"MirrorPilot","files":{}}"#).contains("newer MirrorPilot"));
        assert!(err(br#"{"format":0,"app":"MirrorPilot","files":{}}"#).contains("doesn't know"));
        assert!(err(br#"{"format":"1","app":"MirrorPilot","files":{}}"#).contains("doesn't know"));
        assert!(err(br#"{"format":1,"app":"MirrorPilot"}"#).contains("no list of files"));
        let e = err(&doc_with(json!({ "automations.json": { "json": { "automations": 5 } } })));
        assert!(e.contains("automations.json"), "{e}");
        let e = err(&doc_with(json!({ "config.json": { "base64": "AAAA" } })));
        assert!(e.contains("isn't stored as JSON"), "{e}");
        let e = err(&doc_with(json!({ "pictures/a.png": { "base64": base64_encode(b"GIF89a....") } })));
        assert!(e.contains("damaged"), "{e}");
        let e = err(&doc_with(json!({ "pictures/a.png": { "base64": "!!!!" } })));
        assert!(e.contains("damaged"), "{e}");

        let dir = test_dir("missing");
        assert!(read_backup(&dir.join("none.mpbackup")).unwrap_err().contains("Couldn't open"));
        let empty = parse_backup(&doc_with(json!({}))).unwrap();
        let e = restore_backup_into(&dir, &empty, &RestoreChoice::default()).unwrap_err();
        assert!(e.contains("none of the parts"), "{e}");
        let e = restore_backup_into(&dir, &empty, &RestoreChoice { parts: BTreeSet::new(), mode: AutomationsMode::Add }).unwrap_err();
        assert!(e.contains("at least one"), "{e}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "nothing written");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parts_parse_from_the_command_line() {
        assert_eq!(parse_parts("settings, keys").unwrap(), BTreeSet::from([Part::Settings, Part::Keys]));
        assert!(parse_parts("agents").unwrap().contains(&Part::Agents));
        assert!(parse_parts("settings,phones").unwrap_err().contains("phones"));
        assert!(parse_parts(" , ").is_err());
        assert!(!Part::defaults().contains(&Part::Agents));
    }

    #[test]
    fn default_path_does_not_overwrite() {
        let dir = test_dir("default-path");
        let first = default_backup_path(&dir);
        fs::write(&first, "x").unwrap();
        let second = default_backup_path(&dir);
        assert_ne!(first, second);
        assert!(second.to_string_lossy().ends_with("-2.mpbackup"));
        let _ = fs::remove_dir_all(&dir);
    }
}

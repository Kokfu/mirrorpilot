//! Update check (is a newer MirrorPilot or scrcpy out?) and installing an update.
//!
//! The check is off by default in the GUI (Settings › Updates) and runs on demand with
//! `mirrorpilot update-check`. It asks GitHub's public releases API for the latest version
//! numbers, using Windows' own `curl.exe` (no extra dependency), with a fixed User-Agent
//! and nothing else about the user or their phones. The check itself never downloads
//! anything.
//!
//! Installing happens only when asked (Settings › Updates › Update now, or
//! `mirrorpilot update`), see [`update_now`]: the release zip is downloaded from
//! github.com/Kokfu/mirrorpilot/releases, checked against the SHA-256 published with it,
//! unpacked with Windows' own `tar.exe`, and the `install.ps1` inside is run with `-Update`.
//! That moves running program files aside instead of refusing, so MirrorPilot, its mirrors
//! and any `mirrorpilot mcp` connection keep running; the new version starts on restart.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Latest MirrorPilot release.
pub const APP_RELEASES_API: &str = "https://api.github.com/repos/Kokfu/mirrorpilot/releases/latest";
/// Latest scrcpy release.
pub const SCRCPY_RELEASES_API: &str =
    "https://api.github.com/repos/Genymobile/scrcpy/releases/latest";
/// The only identifying header sent: which program is asking.
pub const USER_AGENT: &str = "MirrorPilot-update-check";
/// Seconds before a check gives up.
pub const TIMEOUT_SECS: u32 = 10;
/// The daily check runs at most this often.
pub const DAILY_SECS: u64 = 24 * 60 * 60;

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub url: String,
}

/// What the check found for one program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateStatus {
    UpToDate {
        installed: String,
        latest: String,
    },
    Available {
        installed: String,
        latest: String,
        /// The release page on github.com (checked by [`is_safe_github_url`]).
        url: String,
    },
    /// The program isn't installed (scrcpy), so there's nothing to compare.
    NotInstalled {
        latest: String,
        url: String,
    },
    /// Couldn't check; `reason` is in plain words.
    Failed {
        reason: String,
    },
}

impl UpdateStatus {
    /// One line for people: "MirrorPilot 0.9.0 is available (you have 0.8.0)".
    pub fn describe(&self, name: &str) -> String {
        match self {
            UpdateStatus::UpToDate { installed, .. } => {
                format!("{name} {installed}: you're up to date.")
            }
            UpdateStatus::Available {
                installed, latest, ..
            } => format!("{name} {latest} is available (you have {installed})."),
            UpdateStatus::NotInstalled { latest, .. } => {
                format!("{name} isn't installed; the latest is {latest}.")
            }
            UpdateStatus::Failed { reason } => format!("{name}: couldn't check ({reason})."),
        }
    }

    /// The release page to offer, when there is something newer to get.
    pub fn download_url(&self) -> Option<&str> {
        match self {
            UpdateStatus::Available { url, .. } | UpdateStatus::NotInstalled { url, .. } => {
                Some(url)
            }
            _ => None,
        }
    }
}

/// Result of one update check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateReport {
    pub checked_at_unix: u64,
    pub mirrorpilot: UpdateStatus,
    pub scrcpy: UpdateStatus,
}

/// Reads `tag_name` and `html_url` from a GitHub "latest release" reply.
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "GitHub's reply wasn't understood".to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("GitHub's reply had no version number")?;
    let url = v
        .get("html_url")
        .and_then(|t| t.as_str())
        .unwrap_or_default()
        .trim();
    if !is_safe_github_url(url) {
        return Err("GitHub's reply had an unexpected download link".to_string());
    }
    Ok(Release {
        tag: tag.to_string(),
        url: url.to_string(),
    })
}

/// True for a plain `https://github.com/...` page address: no other host, no user info,
/// port, spaces, quotes or other characters a shell or browser could treat specially.
pub fn is_safe_github_url(url: &str) -> bool {
    let Some(path) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    !path.is_empty()
        && url.len() <= 300
        && !path.starts_with('/')
        && !path.contains("..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | '+'))
}

/// A version like `v3.3.4`, `0.8.0` or `1.0.0-beta.2`: its numbers, and whether it is a
/// pre-release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub numbers: Vec<u64>,
    pub prerelease: bool,
}

/// Parses a version or release tag. `None` when it doesn't start with a number.
pub fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim();
    let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
    let (core, pre) = match s.find(['-', '+']) {
        Some(i) => (&s[..i], s[i..].starts_with('-')),
        None => (s, false),
    };
    let mut numbers = Vec::new();
    for part in core.split('.') {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            break;
        }
        numbers.push(digits.parse().ok()?);
        if digits.len() != part.len() {
            break;
        }
    }
    (!numbers.is_empty()).then_some(Version {
        numbers,
        prerelease: pre,
    })
}

/// Orders versions: numbers first (missing parts count as 0), then a pre-release before
/// the release with the same numbers.
pub fn compare_versions(a: &Version, b: &Version) -> std::cmp::Ordering {
    let len = a.numbers.len().max(b.numbers.len());
    for i in 0..len {
        let x = a.numbers.get(i).copied().unwrap_or(0);
        let y = b.numbers.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    b.prerelease.cmp(&a.prerelease)
}

/// True when `latest` is newer than `installed`. Unreadable versions count as not newer.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    match (parse_version(latest), parse_version(installed)) {
        (Some(l), Some(i)) => compare_versions(&l, &i) == std::cmp::Ordering::Greater,
        _ => false,
    }
}

/// Compares an installed version with the latest release.
pub fn status_for(installed: Option<&str>, latest: &Release) -> UpdateStatus {
    let latest_ver = latest.tag.trim_start_matches(['v', 'V']).to_string();
    match installed {
        None => UpdateStatus::NotInstalled {
            latest: latest_ver,
            url: latest.url.clone(),
        },
        Some(inst) if is_newer(&latest.tag, inst) => UpdateStatus::Available {
            installed: inst.to_string(),
            latest: latest_ver,
            url: latest.url.clone(),
        },
        Some(inst) => UpdateStatus::UpToDate {
            installed: inst.to_string(),
            latest: latest_ver,
        },
    }
}

/// Turns curl's result into the reply body, or a plain-words reason. curl is run with
/// `--write-out "\n%{http_code}"`, so the last line of `stdout` is the HTTP status.
pub fn interpret_curl(exit_code: Option<i32>, stdout: &str) -> Result<String, String> {
    match exit_code {
        Some(0) => {}
        Some(6) => return Err("no internet connection, or the name couldn't be looked up".into()),
        Some(7) => return Err("couldn't reach GitHub; you may be offline".into()),
        Some(28) => return Err("GitHub didn't answer in time".into()),
        Some(35) | Some(60) => return Err("the secure connection to GitHub failed".into()),
        Some(23) => return Err("the download couldn't be saved; is the disk full?".into()),
        Some(63) => return Err("the download was bigger than expected".into()),
        Some(n) => return Err(format!("the download tool stopped with error {n}")),
        None => return Err("the download tool was stopped".into()),
    }
    let trimmed = stdout.trim_end();
    let (body, status) = match trimmed.rfind('\n') {
        Some(i) => (&trimmed[..i], trimmed[i + 1..].trim()),
        None => ("", trimmed.trim()),
    };
    match status {
        "200" => Ok(body.to_string()),
        "404" => Err("no release has been published yet".into()),
        "403" | "429" => Err("GitHub asked to wait; try again later".into()),
        "" => Err("GitHub's reply was empty".into()),
        other => Err(format!("GitHub answered with status {other}")),
    }
}

/// Windows' own curl (System32), when present.
fn system_curl() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let path = PathBuf::from(root).join("System32").join("curl.exe");
    path.is_file().then_some(path)
}

/// curl with the options every request uses: HTTPS only (redirects too), a time limit, a
/// size limit and the fixed User-Agent, and nothing from a `.curlrc`.
fn curl_command(timeout_secs: u32, max_bytes: u64, accept: &str) -> Result<Command, String> {
    let curl = system_curl().ok_or("Windows' curl.exe wasn't found")?;
    let mut cmd = crate::new_hidden_command(&curl);
    // -q first: ignore any .curlrc, so nothing else is added to the request.
    cmd.args(["-q", "--silent", "--show-error", "--location"])
        .args([
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "3",
        ])
        .args(["--max-time", &timeout_secs.to_string()])
        .args(["--max-filesize", &max_bytes.to_string()])
        .args(["-H", &format!("User-Agent: {USER_AGENT}")])
        .args(["-H", &format!("Accept: {accept}")])
        .args(["--write-out", "\n%{http_code}"])
        .stdin(std::process::Stdio::null());
    Ok(cmd)
}

/// The body of `url` as text.
fn curl_text(url: &str, max_bytes: u64, accept: &str) -> Result<String, String> {
    let out = curl_command(TIMEOUT_SECS, max_bytes, accept)?
        .arg(url)
        .output()
        .map_err(|e| format!("couldn't run curl.exe ({e})"))?;
    interpret_curl(out.status.code(), &String::from_utf8_lossy(&out.stdout))
}

/// Saves `url` to `dest`.
fn curl_download(url: &str, dest: &Path) -> Result<(), String> {
    let out = curl_command(DOWNLOAD_TIMEOUT_SECS, MAX_ZIP_BYTES, "application/octet-stream")?
        .arg("--output")
        .arg(dest)
        .arg(url)
        .output()
        .map_err(|e| format!("couldn't run curl.exe ({e})"))?;
    interpret_curl(out.status.code(), &String::from_utf8_lossy(&out.stdout)).map(|_| ())
}

/// Asks GitHub for the latest release of one repository (`api_url`).
pub fn fetch_latest(api_url: &str) -> Result<Release, String> {
    parse_release(&curl_text(api_url, 2_000_000, "application/vnd.github+json")?)
}

/// Full version from `scrcpy --version`'s first line ("scrcpy 3.3.4 <https://...>").
pub fn parse_scrcpy_full_version(first_line: &str) -> Option<String> {
    let word = first_line.split_whitespace().nth(1)?;
    parse_version(word)?;
    Some(word.trim_start_matches(['v', 'V']).to_string())
}

/// Installed scrcpy version with every part ("3.3.4"), `None` when scrcpy isn't found.
pub fn installed_scrcpy_version() -> Option<String> {
    let path = crate::find_scrcpy()?;
    let out = crate::new_hidden_command(&path)
        .arg("--version")
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .and_then(parse_scrcpy_full_version)
}

/// Runs the whole check (MirrorPilot and scrcpy). Takes up to about 20 seconds offline.
pub fn check_for_updates() -> UpdateReport {
    let installed = installed_version();
    let mirrorpilot = match fetch_latest(APP_RELEASES_API) {
        Ok(r) => status_for(Some(&installed), &r),
        Err(reason) => UpdateStatus::Failed { reason },
    };
    let scrcpy = match fetch_latest(SCRCPY_RELEASES_API) {
        Ok(r) => status_for(installed_scrcpy_version().as_deref(), &r),
        Err(reason) => UpdateStatus::Failed { reason },
    };
    UpdateReport {
        checked_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        mirrorpilot,
        scrcpy,
    }
}

/// True when the daily check is due: switched on and not run in the last day.
pub fn daily_check_due(enabled: bool, last_check_unix: u64, now_unix: u64) -> bool {
    enabled && (last_check_unix > now_unix || now_unix - last_check_unix >= DAILY_SECS)
}

/// Opens a release page in the browser. Only plain github.com addresses are opened.
pub fn open_download_page(url: &str) -> Result<(), String> {
    if !is_safe_github_url(url) {
        return Err("That link isn't a github.com page, so it wasn't opened.".to_string());
    }
    #[cfg(windows)]
    let spawned = std::process::Command::new("explorer.exe").arg(url).spawn();
    #[cfg(not(windows))]
    let spawned = std::process::Command::new("xdg-open").arg(url).spawn();
    spawned
        .map(|_| ())
        .map_err(|e| format!("Couldn't open the browser: {e}"))
}


// ---------------------------------------------------------------------------------------
// Installing an update: Settings › Updates › Update now, and `mirrorpilot update`.
// ---------------------------------------------------------------------------------------

/// Release files are only downloaded from here.
pub const DOWNLOAD_PREFIX: &str = "https://github.com/Kokfu/mirrorpilot/releases/download/";
/// The biggest release zip accepted (0.9.0's is about 4 MB).
pub const MAX_ZIP_BYTES: u64 = 200 * 1024 * 1024;
/// Seconds before a zip download gives up.
pub const DOWNLOAD_TIMEOUT_SECS: u32 = 300;
/// Files every release zip has, checked before anything is installed.
pub const RELEASE_FILES: [&str; 3] = ["install.ps1", "mirrorpilot.exe", "mirrorpilot-gui.exe"];
/// Program files `install.ps1 -Update` may set aside as `<name>.old-<time>`.
pub const PROGRAM_FILES: [&str; 4] = [
    "mirrorpilot.exe",
    "mirrorpilot-gui.exe",
    "adb-mirror.exe",
    "adb-mirror-gui.exe",
];
/// The one-line updater for copies that can't update themselves.
pub const UPDATE_ONE_LINER: &str = "irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex";

/// The running version, as compared with releases.
pub fn installed_version() -> String {
    // Debug builds only: pretend to be another version, to try updating by hand.
    if cfg!(debug_assertions) {
        if let Ok(v) = std::env::var("MIRRORPILOT_TEST_VERSION") {
            if parse_version(&v).is_some() {
                return v;
            }
        }
    }
    env!("CARGO_PKG_VERSION").to_string()
}

/// Where a release's Windows zip and its SHA-256 file are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseDownload {
    /// "0.10.0"
    pub version: String,
    /// The release page on github.com.
    pub page_url: String,
    pub zip_url: String,
    pub sha256_url: String,
}

/// True for a file of a MirrorPilot release: `https://github.com/Kokfu/mirrorpilot/releases/download/...`
/// with only plain characters after it.
pub fn is_release_download_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(DOWNLOAD_PREFIX) else {
        return false;
    };
    !rest.is_empty()
        && url.len() <= 300
        && !rest.contains("..")
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | '+'))
}

/// Reads the Windows zip and its `.sha256` from a GitHub "latest release" reply. The zip
/// named with the version comes first; the one without (`mirrorpilot-windows-x64.zip`,
/// from 0.10 on) is the fallback.
pub fn parse_release_download(json: &str) -> Result<ReleaseDownload, String> {
    let release = parse_release(json)?;
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "GitHub's reply wasn't understood".to_string())?;
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let url_of = |name: &str| {
        assets
            .iter()
            .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))
            .and_then(|a| a.get("browser_download_url"))
            .and_then(|u| u.as_str())
            .map(|u| u.trim().to_string())
    };
    let names = [
        format!("mirrorpilot-{}-windows-x64.zip", release.tag),
        "mirrorpilot-windows-x64.zip".to_string(),
    ];
    let (zip_url, sha256_url) = names
        .iter()
        .find_map(|n| Some((url_of(n)?, url_of(&format!("{n}.sha256"))?)))
        .ok_or(
            "this release has no Windows zip with a SHA-256 file yet; try again in a few minutes",
        )?;
    if !is_release_download_url(&zip_url) || !is_release_download_url(&sha256_url) {
        return Err("GitHub's reply had an unexpected download link".to_string());
    }
    Ok(ReleaseDownload {
        version: release.tag.trim_start_matches(['v', 'V']).to_string(),
        page_url: release.url,
        zip_url,
        sha256_url,
    })
}

/// The hash in a `.sha256` file (its first word, 64 hex digits), in capitals.
pub fn parse_sha256_file(text: &str) -> Option<String> {
    let first = text.trim_start_matches('\u{feff}').split_whitespace().next()?;
    (first.len() == 64 && first.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| first.to_ascii_uppercase())
}

/// SHA-256 of `data` in capital hex, from Windows' own cryptography (CNG).
#[cfg(windows)]
pub fn sha256_hex(data: &[u8]) -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let len = u32::try_from(data.len()).map_err(|_| "the file is too big to check".to_string())?;
    let mut out = [0u8; 32];
    // SAFETY: `data` is valid for `len` bytes and `out` for 32; SHA-256 takes no secret.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            data.as_ptr(),
            len,
            out.as_mut_ptr(),
            out.len() as u32,
        )
    };
    if status != 0 {
        return Err(format!("Windows couldn't compute the checksum (0x{status:08X})"));
    }
    Ok(out.iter().map(|b| format!("{b:02X}")).collect())
}

#[cfg(not(windows))]
pub fn sha256_hex(_data: &[u8]) -> Result<String, String> {
    Err("checking downloads needs Windows".to_string())
}

/// How the running copy of MirrorPilot was installed, which decides how it's updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// Installed by `install.ps1` into this folder: Update now can update it.
    Installer(PathBuf),
    /// WinGet's portable install: `winget upgrade` updates it.
    WinGet,
    /// Run from an unzipped release or a build folder: nothing to update in place.
    Unpacked(PathBuf),
}

impl InstallKind {
    /// What `dir` (the folder the programs are in) looks like. `install.ps1` copies
    /// `uninstall.ps1` but not itself, while an unzipped release has both.
    pub fn of_folder(dir: &Path) -> InstallKind {
        let lower = dir.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
        if lower.contains("\\microsoft\\winget\\") {
            InstallKind::WinGet
        } else if dir.join("uninstall.ps1").is_file()
            && !dir.join("install.ps1").is_file()
            && dir.join("mirrorpilot.exe").is_file()
        {
            InstallKind::Installer(dir.to_path_buf())
        } else {
            InstallKind::Unpacked(dir.to_path_buf())
        }
    }

    /// The running program's install.
    pub fn current() -> InstallKind {
        let dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        InstallKind::of_folder(&dir)
    }

    /// Why Update now can't update this copy, in plain words (`None` when it can).
    pub fn why_not(&self) -> Option<String> {
        match self {
            InstallKind::Installer(_) => None,
            InstallKind::WinGet => Some(
                "MirrorPilot was installed with WinGet; update it in a terminal with\n  winget upgrade Kokfu.MirrorPilot"
                    .to_string(),
            ),
            InstallKind::Unpacked(dir) => Some(format!(
                "this copy runs from {}, which isn't an installed MirrorPilot, so it can't update \
                 itself; install the new version with install.ps1 from its zip, or in PowerShell with\n  {}",
                dir.display(),
                UPDATE_ONE_LINER
            )),
        }
    }
}

/// What [`update_now`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateOutcome {
    UpToDate {
        installed: String,
    },
    Installed {
        previous: String,
        version: String,
        install_dir: String,
        /// What's new: the release page on github.com.
        url: String,
    },
}

/// Downloads and installs the latest MirrorPilot over this install. `progress` gets a
/// short line for each stage. Takes a few seconds on a normal connection; MirrorPilot
/// keeps running, and the new version starts the next time it's opened.
pub fn update_now(progress: &mut dyn FnMut(&str)) -> Result<UpdateOutcome, String> {
    let dir = match InstallKind::current() {
        InstallKind::Installer(dir) => dir,
        other => return Err(other.why_not().unwrap_or_default()),
    };
    let installed = installed_version();
    progress("Checking GitHub for the latest version…");
    let body = curl_text(APP_RELEASES_API, 2_000_000, "application/vnd.github+json")?;
    let release = parse_release_download(&body)?;
    if !is_newer(&release.version, &installed) {
        return Ok(UpdateOutcome::UpToDate { installed });
    }
    // Debug builds only: install a zip built locally instead of the download.
    let test_zip = std::env::var_os("MIRRORPILOT_TEST_UPDATE_ZIP")
        .filter(|_| cfg!(debug_assertions))
        .map(PathBuf::from);
    let staging = new_staging_dir()?;
    let result = (|| {
        progress(&format!("Downloading MirrorPilot {}…", release.version));
        let zip = staging.join("mirrorpilot.zip");
        let want = match &test_zip {
            Some(local) => {
                std::fs::copy(local, &zip).map_err(|e| format!("couldn't copy the test zip: {e}"))?;
                let data = std::fs::read(&zip).map_err(|e| e.to_string())?;
                sha256_hex(&data)?
            }
            None => {
                curl_download(&release.zip_url, &zip)?;
                let text = curl_text(&release.sha256_url, 10_000, "application/octet-stream")?;
                parse_sha256_file(&text).ok_or(
                    "the release's SHA-256 file wasn't understood, so the download wasn't installed",
                )?
            }
        };
        let expect = test_zip.is_none().then_some(release.version.as_str());
        // Debug builds only: more install.ps1 switches ("|" between them), to try an update
        // without touching PATH, shortcuts or Settings > Apps.
        let test_args = std::env::var("MIRRORPILOT_TEST_INSTALL_ARGS")
            .ok()
            .filter(|_| cfg!(debug_assertions))
            .unwrap_or_default();
        let extra: Vec<&str> = test_args.split('|').filter(|a| !a.is_empty()).collect();
        install_from_zip(&zip, &want, expect, &dir, &staging, &extra, progress)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result?;
    crate::applog::info(&format!(
        "Updated MirrorPilot {installed} to {} in {}",
        release.version,
        dir.display()
    ));
    Ok(UpdateOutcome::Installed {
        previous: installed,
        version: release.version,
        install_dir: dir.display().to_string(),
        url: release.page_url,
    })
}

/// A new, empty folder under %TEMP% for one update.
fn new_staging_dir() -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "mirrorpilot-update-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("couldn't make a folder for the download: {e}"))?;
    Ok(dir)
}

/// Checks `zip` against `want_sha256`, unpacks it into `staging\files`, checks it is a
/// MirrorPilot release (of version `expect_version`, when given) and runs its
/// `install.ps1 -Update -InstallDir <install_dir>` (plus `extra_args`). Returns what the
/// installer printed.
pub fn install_from_zip(
    zip: &Path,
    want_sha256: &str,
    expect_version: Option<&str>,
    install_dir: &Path,
    staging: &Path,
    extra_args: &[&str],
    progress: &mut dyn FnMut(&str),
) -> Result<String, String> {
    progress("Checking the download…");
    let data = std::fs::read(zip).map_err(|e| format!("couldn't read the download: {e}"))?;
    if !sha256_hex(&data)?.eq_ignore_ascii_case(want_sha256.trim()) {
        return Err(
            "the download doesn't match its published SHA-256, so it wasn't installed; try again later"
                .to_string(),
        );
    }
    drop(data);
    let files = staging.join("files");
    std::fs::create_dir_all(&files).map_err(|e| format!("couldn't unpack the download: {e}"))?;
    extract_zip(zip, &files)?;
    for f in RELEASE_FILES {
        if !files.join(f).is_file() {
            return Err(format!("the release zip has no {f}, so nothing was installed"));
        }
    }
    if let Some(want) = expect_version {
        let got = program_version(&files.join("mirrorpilot.exe"))
            .ok_or("the downloaded MirrorPilot didn't start, so it wasn't installed")?;
        if got != want {
            return Err(format!(
                "the download is MirrorPilot {got}, not {want}, so it wasn't installed"
            ));
        }
    }
    progress("Installing…");
    run_installer(&files.join("install.ps1"), install_dir, extra_args)
}

/// Windows' own tar (System32), which unpacks zip files.
fn system_tar() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let path = PathBuf::from(root).join("System32").join("tar.exe");
    path.is_file().then_some(path)
}

fn extract_zip(zip: &Path, dest: &Path) -> Result<(), String> {
    let tar = system_tar().ok_or("Windows' tar.exe wasn't found, so the download can't be unpacked")?;
    // bsdtar refuses absolute paths and ".." in archives unless asked (-P).
    let out = crate::new_hidden_command(&tar)
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(dest)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("couldn't run tar.exe ({e})"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "the download couldn't be unpacked ({})",
            why.lines().next().unwrap_or("tar.exe failed").trim()
        ));
    }
    Ok(())
}

/// "0.9.0" from `<exe> --version` ("mirrorpilot 0.9.0").
fn program_version(exe: &Path) -> Option<String> {
    let out = crate::new_hidden_command(exe)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let word = text.split_whitespace().last()?;
    parse_version(word).map(|_| word.to_string())
}

/// Windows PowerShell 5.1 (System32), which every Windows 10 and 11 has.
fn system_powershell() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let path = PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    path.is_file().then_some(path)
}

fn run_installer(script: &Path, install_dir: &Path, extra_args: &[&str]) -> Result<String, String> {
    let ps = system_powershell().ok_or("Windows PowerShell wasn't found")?;
    let out = crate::new_hidden_command(&ps)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .arg("-InstallDir")
        .arg(install_dir)
        .arg("-Update")
        .args(extra_args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("couldn't run the installer ({e})"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        crate::applog::warn(&format!("Update install failed: {}", stderr.trim()));
        return Err(format!(
            "the installer stopped: {}. Your current version is still installed",
            installer_error(&stderr)
        ));
    }
    Ok(stdout)
}

/// The message of a PowerShell error (`C:\...\install.ps1 : <message>` on the first line).
pub fn installer_error(stderr: &str) -> String {
    let first = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("unknown error");
    let msg = match first.find(".ps1 : ") {
        Some(i) => &first[i + ".ps1 : ".len()..],
        None => first,
    };
    msg.trim().trim_end_matches('.').to_string()
}

/// True for a program file a past update set aside: `mirrorpilot-gui.exe.old-20261218093000`.
pub fn is_set_aside_file(name: &str) -> bool {
    PROGRAM_FILES.iter().any(|p| {
        name.strip_prefix(p)
            .and_then(|rest| rest.strip_prefix(".old-"))
            .is_some_and(|stamp| !stamp.is_empty() && stamp.chars().all(|c| c.is_ascii_digit()))
    })
}

/// Deletes program files a past update set aside in `dir` (ones still in use stay).
/// Returns how many were deleted.
pub fn remove_set_aside_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| is_set_aside_file(&e.file_name().to_string_lossy()))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

/// Starts the installed `mirrorpilot-gui.exe` in `install_dir`, told to wait until this
/// process has ended (only one window may run). The caller then closes its own window.
pub fn restart_gui(install_dir: &Path) -> Result<(), String> {
    let gui = install_dir.join("mirrorpilot-gui.exe");
    if !gui.is_file() {
        return Err(format!("{} wasn't found", gui.display()));
    }
    Command::new(&gui)
        .arg(AFTER_UPDATE_FLAG)
        .arg(std::process::id().to_string())
        .current_dir(install_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't start the new version: {e}"))
}

/// `mirrorpilot-gui --after-update <pid>`: wait for that process to end before starting.
pub const AFTER_UPDATE_FLAG: &str = "--after-update";

/// The process id after [`AFTER_UPDATE_FLAG`] in the program's arguments.
pub fn after_update_pid(args: &[String]) -> Option<u32> {
    let i = args.iter().position(|a| a == AFTER_UPDATE_FLAG)?;
    args.get(i + 1)?.parse().ok()
}

/// Waits up to `timeout_ms` for process `pid` to end (returns at once if it's gone).
#[cfg(windows)]
pub fn wait_for_exit(pid: u32, timeout_ms: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: the handle is checked and closed; waiting on a process handle is harmless.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, timeout_ms);
            CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
pub fn wait_for_exit(_pid: u32, _timeout_ms: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    const LATEST_APP: &str = r#"{
        "url": "https://api.github.com/repos/Kokfu/mirrorpilot/releases/1",
        "html_url": "https://github.com/Kokfu/mirrorpilot/releases/tag/v0.9.0",
        "tag_name": "v0.9.0",
        "name": "MirrorPilot 0.9.0",
        "draft": false,
        "prerelease": false,
        "assets": []
    }"#;

    const LATEST_SCRCPY: &str = r#"{"tag_name":"v3.3.4","html_url":"https://github.com/Genymobile/scrcpy/releases/tag/v3.3.4"}"#;

    #[test]
    fn reads_tag_and_page_from_a_release() {
        let r = parse_release(LATEST_APP).unwrap();
        assert_eq!(r.tag, "v0.9.0");
        assert_eq!(
            r.url,
            "https://github.com/Kokfu/mirrorpilot/releases/tag/v0.9.0"
        );
        assert_eq!(parse_release(LATEST_SCRCPY).unwrap().tag, "v3.3.4");
    }

    #[test]
    fn odd_replies_are_refused() {
        assert!(parse_release("not json").is_err());
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_err());
        assert!(parse_release(r#"{"tag_name":"v1","html_url":"https://evil.example/x"}"#).is_err());
        assert!(parse_release(r#"{"tag_name":"","html_url":"https://github.com/a/b"}"#).is_err());
    }

    #[test]
    fn only_plain_github_pages_are_opened() {
        assert!(is_safe_github_url(
            "https://github.com/Kokfu/mirrorpilot/releases/tag/v0.9.0"
        ));
        assert!(is_safe_github_url(
            "https://github.com/Genymobile/scrcpy/releases/tag/v3.3.4"
        ));
        for bad in [
            "http://github.com/Kokfu/mirrorpilot",
            "https://github.com.evil.example/x",
            "https://github.com@evil.example/x",
            "https://evil.example/https://github.com/",
            "https://github.com/",
            "https://github.com//evil.example",
            "https://github.com/a b",
            "https://github.com/a\"b",
            "https://github.com/a&calc",
            "https://github.com/../x",
            "https://github.com:8443/x",
            "file:///C:/Windows",
        ] {
            assert!(!is_safe_github_url(bad), "{bad}");
        }
        assert!(open_download_page("https://evil.example/").is_err());
    }

    #[test]
    fn versions_compare_like_semver() {
        assert!(is_newer("v0.9.0", "0.8.0"));
        assert!(is_newer("0.8.1", "0.8.0"));
        assert!(is_newer("v1.0", "0.99.9"));
        assert!(is_newer("v0.10.0", "0.9.0"), "numbers, not text");
        assert!(!is_newer("v0.8.0", "0.8.0"));
        assert!(!is_newer("0.8", "0.8.0"), "missing parts are 0");
        assert!(!is_newer("v0.7.9", "0.8.0"));
        assert!(
            is_newer("0.9.0", "0.9.0-beta.1"),
            "release after its pre-release"
        );
        assert!(!is_newer("0.9.0-beta.1", "0.9.0"));
        assert!(
            !is_newer("0.9.0+build5", "0.9.0"),
            "build metadata isn't newer"
        );
        assert!(!is_newer("nightly", "0.8.0"), "unreadable is never newer");
        assert!(is_newer("v3.3.4", "3.3"));
        assert!(!is_newer("v3.3.4", "3.3.4"));
        assert_eq!(
            parse_version("V2.4rc1"),
            Some(Version {
                numbers: vec![2, 4],
                prerelease: false
            })
        );
    }

    #[test]
    fn status_says_what_to_do() {
        let app = parse_release(LATEST_APP).unwrap();
        let s = status_for(Some("0.8.0"), &app);
        assert_eq!(
            s,
            UpdateStatus::Available {
                installed: "0.8.0".into(),
                latest: "0.9.0".into(),
                url: "https://github.com/Kokfu/mirrorpilot/releases/tag/v0.9.0".into(),
            }
        );
        assert_eq!(
            s.describe("MirrorPilot"),
            "MirrorPilot 0.9.0 is available (you have 0.8.0)."
        );
        assert!(s.download_url().is_some());
        let s = status_for(Some("0.9.0"), &app);
        assert_eq!(
            s.describe("MirrorPilot"),
            "MirrorPilot 0.9.0: you're up to date."
        );
        assert!(s.download_url().is_none());
        let s = status_for(None, &parse_release(LATEST_SCRCPY).unwrap());
        assert_eq!(
            s.describe("scrcpy"),
            "scrcpy isn't installed; the latest is 3.3.4."
        );
        let f = UpdateStatus::Failed {
            reason: "no release has been published yet".into(),
        };
        assert_eq!(
            f.describe("MirrorPilot"),
            "MirrorPilot: couldn't check (no release has been published yet)."
        );
    }

    #[test]
    fn curl_results_become_plain_reasons() {
        let ok = format!("{LATEST_APP}\n200");
        assert_eq!(interpret_curl(Some(0), &ok).unwrap(), LATEST_APP);
        assert_eq!(
            interpret_curl(Some(0), "{\"message\":\"Not Found\"}\n404").unwrap_err(),
            "no release has been published yet"
        );
        assert!(interpret_curl(Some(0), "{}\n403")
            .unwrap_err()
            .contains("try again later"));
        assert!(interpret_curl(Some(0), "{}\n500")
            .unwrap_err()
            .contains("500"));
        assert!(interpret_curl(Some(0), "").is_err());
        assert!(interpret_curl(Some(6), "")
            .unwrap_err()
            .contains("internet"));
        assert!(interpret_curl(Some(7), "").unwrap_err().contains("offline"));
        assert!(interpret_curl(Some(28), "")
            .unwrap_err()
            .contains("in time"));
        assert!(interpret_curl(None, "").is_err());
    }

    #[test]
    fn scrcpy_version_line_keeps_every_part() {
        assert_eq!(
            parse_scrcpy_full_version("scrcpy 3.3.4 <https://github.com/Genymobile/scrcpy>"),
            Some("3.3.4".into())
        );
        assert_eq!(parse_scrcpy_full_version("scrcpy 2.0"), Some("2.0".into()));
        assert_eq!(parse_scrcpy_full_version("garbage"), None);
        assert_eq!(parse_scrcpy_full_version("scrcpy dev"), None);
    }

    #[test]
    fn daily_check_runs_once_a_day_and_only_when_on() {
        let now = 1_797_066_303;
        assert!(!daily_check_due(false, 0, now));
        assert!(daily_check_due(true, 0, now));
        assert!(!daily_check_due(true, now - 3600, now));
        assert!(daily_check_due(true, now - DAILY_SECS, now));
        assert!(
            daily_check_due(true, now + 999, now),
            "a clock set back doesn't block it"
        );
    }

    #[test]
    fn old_settings_load_with_the_check_off() {
        let old = r#"{"always_on_top":true,"stay_awake":true,"device_aliases":{}}"#;
        let cfg: crate::MirrorOptions = serde_json::from_str(old).unwrap();
        assert!(!cfg.check_updates);
        assert_eq!(cfg.last_update_check, 0);
        assert!(cfg.always_on_top);
        let d = crate::MirrorOptions::default();
        assert!(!d.check_updates, "off by default");
        let json = serde_json::to_string(&crate::MirrorOptions {
            check_updates: true,
            last_update_check: 42,
            ..d
        })
        .unwrap();
        let back: crate::MirrorOptions = serde_json::from_str(&json).unwrap();
        assert!(back.check_updates);
        assert_eq!(back.last_update_check, 42);
    }

    fn release_json(tag: &str, assets: &[&str]) -> String {
        let assets: Vec<serde_json::Value> = assets
            .iter()
            .map(|n| {
                serde_json::json!({
                    "name": n,
                    "browser_download_url": format!("{DOWNLOAD_PREFIX}{tag}/{n}"),
                })
            })
            .collect();
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/Kokfu/mirrorpilot/releases/tag/{tag}"),
            "assets": assets,
        })
        .to_string()
    }

    #[test]
    fn finds_the_windows_zip_and_its_checksum() {
        let r = parse_release_download(&release_json(
            "v0.10.0",
            &[
                "mirrorpilot-v0.10.0-windows-x64.zip",
                "mirrorpilot-v0.10.0-windows-x64.zip.sha256",
                "mirrorpilot-windows-x64.zip",
                "mirrorpilot-windows-x64.zip.sha256",
                "update.ps1",
            ],
        ))
        .unwrap();
        assert_eq!(r.version, "0.10.0");
        assert_eq!(
            r.zip_url,
            format!("{DOWNLOAD_PREFIX}v0.10.0/mirrorpilot-v0.10.0-windows-x64.zip")
        );
        assert_eq!(r.sha256_url, format!("{}.sha256", r.zip_url));
        assert_eq!(r.page_url, "https://github.com/Kokfu/mirrorpilot/releases/tag/v0.10.0");

        // Only the name without the version.
        let r = parse_release_download(&release_json(
            "v0.11.0",
            &["mirrorpilot-windows-x64.zip", "mirrorpilot-windows-x64.zip.sha256"],
        ))
        .unwrap();
        assert!(r.zip_url.ends_with("/mirrorpilot-windows-x64.zip"));

        // A zip without a checksum isn't used.
        let none = parse_release_download(&release_json(
            "v0.10.0",
            &["mirrorpilot-v0.10.0-windows-x64.zip"],
        ));
        assert!(none.unwrap_err().contains("SHA-256"));
        assert!(parse_release_download(LATEST_APP).is_err(), "no assets yet");
    }

    #[test]
    fn downloads_come_only_from_mirrorpilot_releases() {
        assert!(is_release_download_url(&format!("{DOWNLOAD_PREFIX}v1.0.0/a.zip")));
        for bad in [
            "https://github.com/Kokfu/mirrorpilot/releases/download/",
            "https://github.com/Other/mirrorpilot/releases/download/v1/a.zip",
            "http://github.com/Kokfu/mirrorpilot/releases/download/v1/a.zip",
            "https://github.com/Kokfu/mirrorpilot/releases/download/../../x.zip",
            "https://github.com/Kokfu/mirrorpilot/releases/download/v1/a.zip?x=1",
            "https://github.com/Kokfu/mirrorpilot/releases/download/v1/a b.zip",
            "https://objects.githubusercontent.com/a.zip",
        ] {
            assert!(!is_release_download_url(bad), "{bad}");
        }
        let json = release_json("v0.10.0", &[]).replace(
            "\"assets\":[]",
            r#""assets":[{"name":"mirrorpilot-v0.10.0-windows-x64.zip","browser_download_url":"https://evil.example/a.zip"},{"name":"mirrorpilot-v0.10.0-windows-x64.zip.sha256","browser_download_url":"https://evil.example/a.sha256"}]"#,
        );
        assert!(parse_release_download(&json)
            .unwrap_err()
            .contains("unexpected download link"));
    }

    #[test]
    fn checksum_files_and_hashes() {
        let h = "d1729aaff43cba3639f5b68712392bab74319f530640b76b019e1dd31a6ca2f1";
        assert_eq!(parse_sha256_file(&format!("{h}\r\n")).unwrap(), h.to_uppercase());
        assert_eq!(
            parse_sha256_file(&format!("\u{feff}{h}  mirrorpilot.zip\n")).unwrap(),
            h.to_uppercase()
        );
        assert_eq!(parse_sha256_file("not a hash"), None);
        assert_eq!(parse_sha256_file(&h[..63]), None);
        assert_eq!(parse_sha256_file(""), None);
        #[cfg(windows)]
        {
            assert_eq!(
                sha256_hex(b"abc").unwrap(),
                "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
            );
            assert_eq!(
                sha256_hex(b"").unwrap(),
                "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855"
            );
        }
    }

    #[test]
    fn install_kind_follows_the_folder() {
        let base = std::env::temp_dir().join(format!("mp-kind-{}", std::process::id()));
        let installed = base.join("Programs").join("MirrorPilot");
        let unzipped = base.join("Downloads").join("mirrorpilot-v0.9.0");
        for d in [&installed, &unzipped] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("mirrorpilot.exe"), b"").unwrap();
            std::fs::write(d.join("uninstall.ps1"), b"").unwrap();
        }
        std::fs::write(unzipped.join("install.ps1"), b"").unwrap();
        assert_eq!(
            InstallKind::of_folder(&installed),
            InstallKind::Installer(installed.clone())
        );
        assert!(InstallKind::of_folder(&installed).why_not().is_none());
        assert_eq!(
            InstallKind::of_folder(&unzipped),
            InstallKind::Unpacked(unzipped.clone())
        );
        assert!(InstallKind::of_folder(&unzipped)
            .why_not()
            .unwrap()
            .contains(UPDATE_ONE_LINER));
        let winget = Path::new(
            r"C:\Users\a\AppData\Local\Microsoft\WinGet\Packages\Kokfu.MirrorPilot_Microsoft.Winget.Source_8wekyb3d8bbwe",
        );
        assert_eq!(InstallKind::of_folder(winget), InstallKind::WinGet);
        assert!(InstallKind::of_folder(winget)
            .why_not()
            .unwrap()
            .contains("winget upgrade Kokfu.MirrorPilot"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn set_aside_files_are_recognised_and_removed() {
        assert!(is_set_aside_file("mirrorpilot-gui.exe.old-20261218093000"));
        assert!(is_set_aside_file("adb-mirror.exe.old-1"));
        for keep in [
            "mirrorpilot.exe",
            "mirrorpilot.exe.old-",
            "mirrorpilot.exe.old-abc",
            "notes.txt.old-20261218093000",
            "uninstall.ps1",
        ] {
            assert!(!is_set_aside_file(keep), "{keep}");
        }
        let dir = std::env::temp_dir().join(format!("mp-aside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["mirrorpilot.exe", "mirrorpilot.exe.old-20261218093000", "readme.old-1"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        assert_eq!(remove_set_aside_files(&dir), 1);
        assert!(dir.join("mirrorpilot.exe").is_file());
        assert!(dir.join("readme.old-1").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installer_errors_lose_the_script_path() {
        let stderr = "C:\\Temp\\x\\files\\install.ps1 : Install folder must not be the data folder (C:\\a).\r\nAt line:1 char:1\r\n+ ...";
        assert_eq!(
            installer_error(stderr),
            "Install folder must not be the data folder (C:\\a)"
        );
        assert_eq!(installer_error("\n  plain message.\n"), "plain message");
        assert_eq!(installer_error(""), "unknown error");
    }

    #[test]
    fn after_update_flag_carries_the_old_process() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            after_update_pid(&args(&["gui.exe", AFTER_UPDATE_FLAG, "1234"])),
            Some(1234)
        );
        assert_eq!(after_update_pid(&args(&["gui.exe"])), None);
        assert_eq!(after_update_pid(&args(&["gui.exe", AFTER_UPDATE_FLAG])), None);
        assert_eq!(after_update_pid(&args(&["gui.exe", AFTER_UPDATE_FLAG, "x"])), None);
    }

    #[test]
    fn download_failures_are_plain() {
        assert!(interpret_curl(Some(63), "").unwrap_err().contains("bigger"));
        assert!(interpret_curl(Some(23), "").unwrap_err().contains("disk"));
        assert_eq!(interpret_curl(Some(0), "\n200").unwrap(), "");
    }
}

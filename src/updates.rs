//! Update check: is a newer MirrorPilot or scrcpy out?
//!
//! Off by default in the GUI (Settings › Updates) and run on demand by
//! `mirrorpilot update-check`. It asks GitHub's public releases API for the latest version
//! numbers, using Windows' own `curl.exe` (no extra dependency), with a fixed User-Agent
//! and nothing else about the user or their phones. It never downloads or installs
//! anything: a newer version only comes with a link to its github.com release page.

use serde::Serialize;
use std::path::PathBuf;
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

/// Asks GitHub for the latest release of one repository (`api_url`).
pub fn fetch_latest(api_url: &str) -> Result<Release, String> {
    let curl = system_curl().ok_or("Windows' curl.exe wasn't found")?;
    let out = crate::new_hidden_command(&curl)
        // -q first: ignore any .curlrc, so nothing else is added to the request.
        .args(["-q", "--silent", "--show-error", "--location"])
        .args([
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "3",
        ])
        .args(["--max-time", &TIMEOUT_SECS.to_string()])
        .args(["--max-filesize", "2000000"])
        .args(["-H", &format!("User-Agent: {USER_AGENT}")])
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["--write-out", "\n%{http_code}"])
        .arg(api_url)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("couldn't run curl.exe ({e})"))?;
    let body = interpret_curl(out.status.code(), &String::from_utf8_lossy(&out.stdout))?;
    parse_release(&body)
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
    let installed = env!("CARGO_PKG_VERSION");
    let mirrorpilot = match fetch_latest(APP_RELEASES_API) {
        Ok(r) => status_for(Some(installed), &r),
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
}

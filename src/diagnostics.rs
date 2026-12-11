//! The diagnostics report (Settings › Diagnostics › Copy report, `mirrorpilot doctor
//! --report`): versions, Windows version, data folder, doctor recommendations, how many
//! phones, and the last app-log lines. Meant to be pasted into a bug report, so it leaves
//! out anything private: no notes, PINs, settings contents or file paths with the user
//! name, and phone serials, names and Wi-Fi addresses are replaced with "phone 1" ... .

use crate::applog;

/// How many app-log lines the report ends with.
pub const REPORT_LOG_LINES: usize = 50;

/// Replaces each `(private, stand-in)` pair in `text`, longest first (so a serial that
/// contains another isn't half replaced). Empty or very short values are skipped.
pub fn scrub(text: &str, replacements: &[(String, String)]) -> String {
    let mut pairs: Vec<&(String, String)> = replacements
        .iter()
        .filter(|(from, _)| from.trim().chars().count() >= 3)
        .collect();
    pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let mut out = text.to_string();
    for (from, to) in pairs {
        out = out.replace(from.as_str(), to);
    }
    out
}

/// Stand-ins for what could identify the user: the profile folders (as `%LOCALAPPDATA%`
/// and `%USERPROFILE%`), phone serials and names (`phone N`) and saved Wi-Fi addresses
/// (`address N`).
fn private_replacements() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for var in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        if let Ok(v) = std::env::var(var) {
            out.push((v, format!("%{var}%")));
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        out.push((user, "<user>".to_string()));
    }
    let cfg = crate::load_config();
    let mut serials: Vec<String> = cfg.device_aliases.keys().cloned().collect();
    serials.extend(cfg.device_notes.keys().cloned());
    serials.extend(crate::active_sessions().into_iter().map(|s| s.serial));
    if let Ok(devices) = crate::list_devices() {
        serials.extend(devices.into_iter().map(|d| d.serial));
    }
    serials.sort();
    serials.dedup();
    for (i, serial) in serials.iter().enumerate() {
        let stand_in = format!("phone {}", i + 1);
        if let Some(alias) = cfg.device_aliases.get(serial) {
            out.push((alias.clone(), stand_in.clone()));
        }
        out.push((serial.clone(), stand_in));
    }
    for (i, host) in cfg.saved_wifi_hosts.iter().enumerate() {
        out.push((host.clone(), format!("address {}", i + 1)));
        if let Some((ip, _)) = host.rsplit_once(':') {
            out.push((ip.to_string(), format!("address {}", i + 1)));
        }
    }
    out
}

/// Builds the report. Runs the doctor checks (asks adb and scrcpy), so it takes a moment.
pub fn build_report() -> String {
    let doctor = crate::run_doctor();
    let cfg = crate::load_config();
    let replacements = private_replacements();
    let mut r = String::new();
    let mut line = |s: String| {
        r.push_str(&s);
        r.push('\n');
    };
    line(format!("{} diagnostics report", crate::brand::PRODUCT_NAME));
    line(format!(
        "Created: {}",
        applog::utc_timestamp(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        )
    ));
    line(format!("MirrorPilot: {}", doctor.version));
    line(format!(
        "Windows: {}",
        applog::windows_version().unwrap_or_else(|| "unknown".to_string())
    ));
    line(format!(
        "adb: {}",
        match (&doctor.adb_found, &doctor.adb_version) {
            (true, Some(v)) => crate::adb_version().unwrap_or_else(|| v.clone()),
            (true, None) => "found, version unknown".to_string(),
            (false, _) => "missing".to_string(),
        }
    ));
    line(format!(
        "scrcpy: {}{}",
        match (&doctor.scrcpy_found, &doctor.scrcpy_version) {
            (true, Some(v)) =>
                crate::updates::parse_scrcpy_full_version(v).unwrap_or_else(|| v.clone()),
            (true, None) => "found, version unknown".to_string(),
            (false, _) => "missing".to_string(),
        },
        if doctor.scrcpy_outdated {
            " (too old)"
        } else {
            ""
        }
    ));
    line(format!(
        "Data folder: {} ({})",
        doctor.data_folder,
        if doctor.data_folder_writable {
            "writable"
        } else {
            "NOT writable"
        }
    ));
    line(format!(
        "Phones: {} online, {} waiting for 'Allow USB debugging', {} mirror(s) open",
        doctor.online_devices, doctor.unauthorized_devices, doctor.active_mirrors
    ));
    line(format!(
        "Saved: {} phone name(s), {} note(s), {} Wi-Fi address(es)",
        cfg.device_aliases.len(),
        cfg.device_notes.len() + cfg.locked_notes.len(),
        cfg.saved_wifi_hosts.len()
    ));
    line(format!(
        "Automations: {}",
        crate::automation::load_automations().len()
    ));
    line(format!(
        "AI agents: {}",
        if doctor.agent_paused {
            "paused"
        } else {
            "allowed"
        }
    ));
    line(format!(
        "Update check: {}",
        if cfg.check_updates { "on" } else { "off" }
    ));
    line(format!("Set-aside files: {}", doctor.set_aside_files.len()));
    let crashes = applog::crash_reports();
    line(format!(
        "Crash reports: {}{}",
        crashes.len(),
        crashes
            .last()
            .map(|n| format!(" (newest {n})"))
            .unwrap_or_default()
    ));
    line(String::new());
    line("Recommendations:".to_string());
    if doctor.recommendations.is_empty() {
        line("- none".to_string());
    }
    for rec in &doctor.recommendations {
        line(format!("- {rec}"));
    }
    line(String::new());
    line(format!("Last {REPORT_LOG_LINES} app-log lines:"));
    let tail = applog::tail_lines(REPORT_LOG_LINES);
    if tail.is_empty() {
        line("(empty)".to_string());
    }
    for l in tail {
        line(l);
    }
    scrub(&r, &replacements)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_replaces_longest_first_and_skips_tiny_values() {
        let reps = vec![
            ("R58M".to_string(), "phone 1".to_string()),
            ("R58M12345".to_string(), "phone 2".to_string()),
            (
                "C:\\Users\\kim\\AppData\\Local".to_string(),
                "%LOCALAPPDATA%".to_string(),
            ),
            ("ab".to_string(), "x".to_string()),
            ("".to_string(), "y".to_string()),
        ];
        let text = "Start failed for R58M12345 and R58M. Data: C:\\Users\\kim\\AppData\\Local\\adb-mirror (tab)";
        assert_eq!(
            scrub(text, &reps),
            "Start failed for phone 2 and phone 1. Data: %LOCALAPPDATA%\\adb-mirror (tab)"
        );
    }
}

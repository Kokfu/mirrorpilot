//! The diagnostics report (Settings › Diagnostics › Copy report, `mirrorpilot doctor
//! --report`): versions, Windows version, data folder, doctor recommendations, how many
//! phones, and the last app-log lines. Meant to be pasted into a bug report, so it leaves
//! out anything private: no notes, PINs, settings contents or file paths with the user
//! name, and phone serials, names and addresses are replaced with "phone 1" ... and
//! "address 1" ... (see [`scrub`]).

use crate::applog;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// How many app-log lines the report ends with.
pub const REPORT_LOG_LINES: usize = 50;

/// The mDNS service names adb gives phones found over Wi-Fi
/// (`adb-<serial>-<id>._adb-tls-connect._tcp`).
const MDNS_SERVICES: [&str; 3] = [
    "._adb-tls-connect._tcp",
    "._adb-tls-pairing._tcp",
    "._adb._tcp",
];

/// Takes out what could identify the user. In this order: adb's mDNS names
/// (`adb-<serial>-<id>._adb-tls-connect._tcp`, `phone N`), each `(private, stand-in)`
/// pair (longest first, so a serial that contains another isn't half replaced; letter
/// case ignored; empty or very short values skipped), then every IPv6 and IPv4 address
/// left, with its port (`address N`). A value from `replacements` keeps its stand-in;
/// one found only by its shape gets the next free number, the same one each time it
/// comes up. Version numbers (`36.0.0`, `10.0.26100.2605`) aren't addresses and stay.
pub fn scrub(text: &str, replacements: &[(String, String)]) -> String {
    let mut known = Numbering::default();
    let mut pairs: Vec<(String, &str)> = Vec::new();
    for (from, to) in replacements {
        known.note_stand_in(to);
        let from = from.trim();
        if from.chars().count() < 3 {
            continue;
        }
        if let Some((ip, port)) = parse_address(from) {
            // Addresses go through the address pass, so the same phone's address with
            // another port (pairing, connect) gets the same stand-in.
            known
                .seen
                .entry(address_key(ip, port))
                .or_insert_with(|| to.clone());
        } else {
            pairs.push((from.to_ascii_lowercase(), to.as_str()));
        }
    }
    pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let out = scrub_mdns(text, &pairs, &mut known);
    let out = replace_known(&out, &pairs);
    scrub_addresses(&out, &mut known)
}

/// Stand-ins handed out so far: the highest `phone N` and `address N`, and what each
/// value found by its shape was replaced with.
#[derive(Default)]
struct Numbering {
    phones: usize,
    addresses: usize,
    seen: HashMap<String, String>,
}

impl Numbering {
    fn note_stand_in(&mut self, stand_in: &str) {
        if let Some(n) = stand_in.strip_prefix("phone ").and_then(|n| n.parse().ok()) {
            self.phones = self.phones.max(n);
        } else if let Some(n) = stand_in
            .strip_prefix("address ")
            .and_then(|n| n.parse().ok())
        {
            self.addresses = self.addresses.max(n);
        }
    }

    fn stand_in(&mut self, key: String, phone: bool) -> String {
        if let Some(s) = self.seen.get(&key) {
            return s.clone();
        }
        let s = if phone {
            self.phones += 1;
            format!("phone {}", self.phones)
        } else {
            self.addresses += 1;
            format!("address {}", self.addresses)
        };
        self.seen.insert(key, s.clone());
        s
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Replaces each known value in one pass (`pairs` holds lower-case values, longest
/// first), so a stand-in already put in isn't matched again.
fn replace_known(text: &str, pairs: &[(String, &str)]) -> String {
    if pairs.is_empty() {
        return text.to_string();
    }
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < lb.len() {
        if text.is_char_boundary(i) {
            if let Some((from, to)) = pairs
                .iter()
                .find(|(f, _)| lb[i..].starts_with(f.as_bytes()))
            {
                out.push_str(&text[last..i]);
                out.push_str(to);
                i += from.len();
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

/// Replaces adb's mDNS names (`adb-<serial>-<id>._adb-tls-connect._tcp[.local.]`). A
/// name whose serial is known gets that phone's stand-in.
fn scrub_mdns(text: &str, pairs: &[(String, &str)], numbers: &mut Numbering) -> String {
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let label_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < lb.len() {
        let Some(svc) = MDNS_SERVICES
            .iter()
            .find(|s| lb[i..].starts_with(s.as_bytes()))
        else {
            i += 1;
            continue;
        };
        let mut start = i;
        while start > last && label_byte(lb[start - 1]) {
            start -= 1;
        }
        let mut end = i + svc.len();
        if start == i || lb.get(end).is_some_and(|&b| label_byte(b)) {
            i = end;
            continue;
        }
        if lb[end..].starts_with(b".local") && lb.get(end + 6).is_none_or(|&b| !is_word(b)) {
            end += 6;
            if lb.get(end) == Some(&b'.') {
                end += 1;
            }
        }
        let name = &lower[start..i + svc.len()];
        let label = &lower[start..i];
        let serial = label
            .strip_prefix("adb-")
            .and_then(|s| s.rsplit_once('-'))
            .map(|(s, _)| s)
            .unwrap_or(label);
        let known = [name, label, serial].iter().find_map(|v| {
            pairs
                .iter()
                .find(|(f, _)| f.as_str() == *v)
                .map(|(_, to)| to.to_string())
        });
        let stand_in = known.unwrap_or_else(|| numbers.stand_in(format!("mdns {serial}"), true));
        out.push_str(&text[last..start]);
        out.push_str(&stand_in);
        last = end;
        i = end;
    }
    out.push_str(&text[last..]);
    out
}

/// `ip`, `ip:port`, `[ipv6]`, `[ipv6]:port` or `ipv6%zone` as written in a setting.
fn parse_address(s: &str) -> Option<(IpAddr, Option<u16>)> {
    if let Ok(sa) = s.parse::<SocketAddr>() {
        return Some((sa.ip(), Some(sa.port())));
    }
    let bare = s
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(s);
    let bare = bare.split_once('%').map_or(bare, |(a, _)| a);
    bare.parse::<IpAddr>().ok().map(|ip| (ip, None))
}

fn address_key(ip: IpAddr, port: Option<u16>) -> String {
    match port {
        Some(p) => SocketAddr::new(ip, p).to_string(),
        None => ip.to_string(),
    }
}

/// `:port` at `i` (1 to 5 digits, not followed by a letter, digit or another colon).
fn port_at(text: &str, i: usize) -> Option<(usize, u16)> {
    let b = text.as_bytes();
    if b.get(i) != Some(&b':') {
        return None;
    }
    let mut j = i + 1;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == i + 1 || j - i > 6 || b.get(j).is_some_and(|&c| is_word(c) || c == b':') {
        return None;
    }
    text[i + 1..j].parse().ok().map(|p| (j, p))
}

/// An IPv4 address starting at `i`: four dotted parts, each 0 to 255 (no leading zeros),
/// not part of a longer dotted number, with an optional port.
fn ipv4_at(text: &str, i: usize) -> Option<(usize, IpAddr, Option<u16>)> {
    let b = text.as_bytes();
    if !b[i].is_ascii_digit() || (i > 0 && (is_word(b[i - 1]) || b[i - 1] == b'.')) {
        return None;
    }
    let mut j = i;
    while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
        j += 1;
    }
    // A full stop after the address ends the sentence; any other dotted tail (a fifth
    // part) makes it a version number.
    while b[j - 1] == b'.' && b.get(j).is_none_or(|&c| !c.is_ascii_digit()) {
        j -= 1;
    }
    if b.get(j).is_some_and(|&c| is_word(c)) {
        return None;
    }
    let ip: Ipv4Addr = text[i..j].parse().ok()?;
    match port_at(text, j) {
        Some((end, port)) => Some((end, IpAddr::V4(ip), Some(port))),
        None => Some((j, IpAddr::V4(ip), None)),
    }
}

/// An IPv6 address starting at `i`: `[addr]` or `[addr%zone]` with an optional port, or
/// a bare `addr[%zone]`. A bare one needs a digit, so Rust paths (`adb::cafe`) stay.
fn ipv6_at(text: &str, i: usize) -> Option<(usize, IpAddr, Option<u16>)> {
    let b = text.as_bytes();
    if b[i] == b'[' {
        let close = (i + 1..b.len().min(i + 64)).find(|&k| b[k] == b']')?;
        let inner = &text[i + 1..close];
        let inner = inner.split_once('%').map_or(inner, |(a, _)| a);
        let ip: Ipv6Addr = inner.parse().ok()?;
        return match port_at(text, close + 1) {
            Some((end, port)) => Some((end, IpAddr::V6(ip), Some(port))),
            None => Some((close + 1, IpAddr::V6(ip), None)),
        };
    }
    let hexish = |c: u8| c.is_ascii_hexdigit() || c == b':' || c == b'.';
    if !(b[i].is_ascii_hexdigit() || b[i] == b':')
        || (i > 0 && (is_word(b[i - 1]) || b[i - 1] == b':' || b[i - 1] == b'.'))
    {
        return None;
    }
    let mut j = i;
    while j < b.len() && hexish(b[j]) {
        j += 1;
    }
    while j > i && b[j - 1] == b'.' {
        j -= 1;
    }
    let mut candidate = &text[i..j];
    let mut ip = candidate.parse::<Ipv6Addr>();
    if ip.is_err() && candidate.ends_with(':') && !candidate.ends_with("::") {
        // `fe80::1: no route` – the colon belongs to the sentence.
        j -= 1;
        candidate = &text[i..j];
        ip = candidate.parse::<Ipv6Addr>();
    }
    let ip = ip.ok()?;
    if !candidate.bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if b.get(j) == Some(&b'%') {
        let mut k = j + 1;
        while k < b.len() && (is_word(b[k]) || b[k] == b'-') {
            k += 1;
        }
        if k > j + 1 {
            j = k;
        }
    }
    if b.get(j).is_some_and(|&c| is_word(c)) {
        return None;
    }
    Some((j, IpAddr::V6(ip), None))
}

/// Replaces every IPv6 and IPv4 address (with its port) with `address N`; an address
/// from the settings keeps its own stand-in.
fn scrub_addresses(text: &str, numbers: &mut Numbering) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        let found = if b[i].is_ascii() {
            ipv6_at(text, i).or_else(|| ipv4_at(text, i))
        } else {
            None
        };
        let Some((end, ip, port)) = found else {
            i += 1;
            continue;
        };
        let full = address_key(ip, port);
        let stand_in = match numbers.seen.get(&full) {
            Some(s) => s.clone(),
            None => numbers.stand_in(ip.to_string(), false),
        };
        out.push_str(&text[last..i]);
        out.push_str(&stand_in);
        last = end;
        i = end;
    }
    out.push_str(&text[last..]);
    out
}

/// The profile folders (as `%LOCALAPPDATA%`, `%APPDATA%` and `%USERPROFILE%`) and the
/// Windows user name (`<user>`). Only reads environment variables, so the panic hook can
/// use it.
pub fn profile_replacements() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for var in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        if let Ok(v) = std::env::var(var) {
            out.push((v, format!("%{var}%")));
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        out.push((user, "<user>".to_string()));
    }
    out
}

/// Stand-ins for what could identify the user: [`profile_replacements`], phone serials
/// and names (`phone N`: listed, named, noted, mirroring, in the run history or on the
/// H.264 list) and saved Wi-Fi addresses (`address N`).
fn private_replacements() -> Vec<(String, String)> {
    let mut out = profile_replacements();
    let cfg = crate::load_config();
    let mut serials: Vec<String> = cfg.device_aliases.keys().cloned().collect();
    serials.extend(cfg.device_notes.keys().cloned());
    serials.extend(cfg.h264_phones.iter().cloned());
    serials.extend(cfg.plain_keyboard_phones.iter().cloned());
    serials.extend(crate::active_sessions().into_iter().map(|s| s.serial));
    if let Ok(devices) = crate::list_devices() {
        serials.extend(devices.into_iter().map(|d| d.serial));
    }
    let (runs, _) = crate::history::load();
    serials.extend(
        runs.into_iter()
            .flat_map(|r| r.phones.into_iter().map(|p| p.serial)),
    );
    serials.retain(|s| !s.trim().is_empty());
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

/// A crash report made safe to paste: [`scrub`] with everything the diagnostics report
/// replaces. Asks adb for the phone list, so call it off the UI thread.
pub fn scrub_private(text: &str) -> String {
    scrub(text, &private_replacements())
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

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn known_values_match_whatever_the_letter_case() {
        let reps = pairs(&[
            ("r58m12345", "phone 1"),
            ("C:\\Users\\Kim", "%USERPROFILE%"),
        ]);
        assert_eq!(
            scrub("R58M12345 at c:\\users\\kim\\x", &reps),
            "phone 1 at %USERPROFILE%\\x"
        );
    }

    #[test]
    fn a_stand_in_isnt_replaced_again() {
        // "one" (a phone's name) mustn't match inside the "phone 1" just put in.
        let reps = pairs(&[("R58M12345", "phone 1"), ("one", "phone 2")]);
        assert_eq!(scrub("R58M12345 and one", &reps), "phone 1 and phone 2");
    }

    #[test]
    fn ipv4_addresses_and_ports_are_replaced() {
        let text = "pair 192.168.1.23:41235, connect 192.168.1.23:5555, then 10.0.0.7. Done";
        assert_eq!(
            scrub(text, &[]),
            "pair address 1, connect address 1, then address 2. Done"
        );
    }

    #[test]
    fn known_addresses_keep_their_number_with_any_port() {
        let reps = pairs(&[
            ("192.168.0.50:5555", "address 1"),
            ("192.168.0.50", "address 1"),
            ("R58M12345", "phone 1"),
        ]);
        assert_eq!(
            scrub("192.168.0.50:37099 and 10.1.2.3 for R58M12345", &reps),
            "address 1 and address 2 for phone 1"
        );
    }

    #[test]
    fn version_numbers_stay() {
        let text = "adb: 36.0.0, scrcpy: 3.3.1, Windows: 10.0.26100.2605, MirrorPilot 0.8.0, \
                    v1.2.3.4, 1.2.3.4.5, 01.2.3.4, 256.1.1.1, at 2026-12-12T09:05:03Z \
                    src/lib.rs:665:5";
        assert_eq!(scrub(text, &[]), text);
    }

    #[test]
    fn ipv6_addresses_are_replaced_bracketed_or_not() {
        let text = "[fe80::1c2b:3cff:fe4d:5e6f%wlan0]:41235 and fe80::1c2b:3cff:fe4d:5e6f, \
                    [2001:db8::7]:5555, 2001:db8::7: no route, ::1 and ::ffff:192.168.0.9";
        assert_eq!(
            scrub(text, &[]),
            "address 1 and address 1, address 2, address 2: no route, address 3 and address 4"
        );
    }

    #[test]
    fn rust_paths_and_times_arent_ipv6() {
        let text = "at mirrorpilot::adb::cafe::run, <alloc::boxed::Box<F> as core::ops::FnOnce>, \
                    12: 0x7ff6a1b2c3d4 - main, 09:05:03, aa:bb:cc:dd:ee:ff";
        assert_eq!(scrub(text, &[]), text);
    }

    #[test]
    fn mdns_names_are_replaced() {
        let reps = pairs(&[("R58M12345", "phone 1")]);
        let text = "adb-R58M12345-AbCdEf._adb-tls-connect._tcp went away; \
                    adb-ZY22-q1w2e3._adb-tls-pairing._tcp.local. and adb-ZY22-q1w2e3._adb._tcp";
        assert_eq!(scrub(text, &reps), "phone 1 went away; phone 2 and phone 2");
    }

    #[test]
    fn a_full_mdns_serial_keeps_its_stand_in() {
        let reps = pairs(&[("adb-R58M12345-AbCdEf._adb-tls-connect._tcp", "phone 3")]);
        assert_eq!(
            scrub("lost adb-R58M12345-AbCdEf._adb-tls-connect._tcp", &reps),
            "lost phone 3"
        );
    }
}

//! Why a mirror didn't start or stopped: each start writes scrcpy's output to the phone's
//! log (the last two starts are kept), and `classify` reads it and names the reason in
//! plain words, with the fix the app can offer. Nothing here runs unless a mirror ends.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// First line MirrorPilot writes to each log, followed by the scrcpy options it used.
pub const LOG_HEADER: &str = "MirrorPilot started scrcpy with:";

/// A log bigger than this is cut to its last `PREV_KEEP_BYTES` when it becomes the previous one.
const PREV_MAX_BYTES: u64 = 256 * 1024;
const PREV_KEEP_BYTES: u64 = 64 * 1024;

/// Why a mirror failed, as a stable code for scripts and agents (`error_code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    /// The phone can't encode H.265 (or its H.265 encoder failed to start).
    H265Unsupported,
    /// No usable video encoder (a named encoder in Extra options is missing, or the
    /// default one failed).
    EncoderUnavailable,
    /// Camera view needs Android 12.
    CameraUnsupported,
    /// The camera is in use, turned off by policy or the privacy switch, or not found.
    CameraUnavailable,
    /// A second screen needs Android 10.
    NewDisplayUnsupported,
    /// The phone refused to make a second screen.
    NewDisplayRefused,
    /// The installed scrcpy is too old for an option.
    OptionUnsupported,
    /// scrcpy's own two parts are different versions.
    ScrcpyMismatch,
    /// USB debugging isn't allowed on the phone yet.
    Unauthorized,
    /// adb sees the phone but can't talk to it (offline).
    PhoneOffline,
    /// adb doesn't see the phone.
    PhoneNotFound,
    /// The PC port scrcpy wanted was taken.
    PortInUse,
    /// The phone blocks input from the PC (Xiaomi "USB debugging (Security settings)").
    InputBlocked,
    /// The device can't make scrcpy's virtual keyboard (`--keyboard=uhid`): `/dev/uhid` is
    /// missing or locked, as on redroid and some emulators.
    KeyboardUnsupported,
    /// The connection dropped (unplugged, Wi-Fi drop, HyperOS unlock reset).
    Disconnected,
    /// scrcpy stopped with an error this list doesn't know.
    ScrcpyError,
}

impl FailureCode {
    pub fn as_str(self) -> &'static str {
        match self {
            FailureCode::H265Unsupported => "h265_unsupported",
            FailureCode::EncoderUnavailable => "encoder_unavailable",
            FailureCode::CameraUnsupported => "camera_unsupported",
            FailureCode::CameraUnavailable => "camera_unavailable",
            FailureCode::NewDisplayUnsupported => "new_display_unsupported",
            FailureCode::NewDisplayRefused => "new_display_refused",
            FailureCode::OptionUnsupported => "option_unsupported",
            FailureCode::ScrcpyMismatch => "scrcpy_mismatch",
            FailureCode::Unauthorized => "unauthorized",
            FailureCode::PhoneOffline => "phone_offline",
            FailureCode::PhoneNotFound => "phone_not_found",
            FailureCode::PortInUse => "port_in_use",
            FailureCode::InputBlocked => "input_blocked",
            FailureCode::KeyboardUnsupported => "keyboard_unsupported",
            FailureCode::Disconnected => "disconnected",
            FailureCode::ScrcpyError => "scrcpy_error",
        }
    }
}

/// What the app can do about a failure (a button in the app).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureFix {
    /// Mirror this phone with H.264 instead of H.265 (remembered per phone).
    UseH264,
    /// Mirror the phone screen instead of the camera or a second screen.
    ShowScreen,
    /// Install a newer scrcpy.
    UpdateScrcpy,
    /// Mirror this device without the virtual keyboard (remembered per device).
    PlainKeyboard,
}

/// A failure read from a scrcpy log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorFailure {
    pub error_code: FailureCode,
    /// The reason in plain words, with what to do.
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<FailureFix>,
    /// The scrcpy line the reason was read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl MirrorFailure {
    fn new(code: FailureCode, message: impl Into<String>, detail: Option<&str>) -> Self {
        Self {
            error_code: code,
            message: message.into(),
            fix: None,
            detail: detail.map(|d| d.trim().to_string()),
        }
    }

    fn with_fix(mut self, fix: FailureFix) -> Self {
        self.fix = Some(fix);
        self
    }

    /// True when starting again may work (a real drop, a busy port); false when the same
    /// settings would fail the same way, so auto-reconnect should stop and say why.
    pub fn retry_helps(&self) -> bool {
        matches!(
            self.error_code,
            FailureCode::Disconnected
                | FailureCode::PhoneOffline
                | FailureCode::PhoneNotFound
                | FailureCode::PortInUse
        )
    }
}

/// The first line holding `needle`, trimmed, without scrcpy's `[server] ERROR: ` style prefix.
fn line_with<'a>(log: &'a str, needle: &str) -> Option<&'a str> {
    log.lines().find(|l| l.contains(needle)).map(|l| {
        let l = l.trim();
        let l = l.strip_prefix("[server] ").unwrap_or(l);
        ["ERROR: ", "WARN: ", "INFO: "]
            .iter()
            .find_map(|p| l.strip_prefix(p))
            .unwrap_or(l)
    })
}

fn first_line_with<'a>(log: &'a str, needles: &[&str]) -> Option<&'a str> {
    log.lines()
        .position(|l| needles.iter().any(|n| l.contains(n)))
        .and_then(|i| log.lines().nth(i))
        .and_then(|l| {
            needles
                .iter()
                .find(|n| l.contains(**n))
                .and_then(|n| line_with(l, n))
        })
}

/// Oldest scrcpy that knows `option` (without its `--` and value), for the message.
fn scrcpy_needed_for(option: &str) -> Option<&'static str> {
    Some(match option {
        "new-display"
        | "display-ime-policy"
        | "no-vd-destroy-content"
        | "capture-orientation"
        | "display-orientation"
        | "record-orientation"
        | "angle" => "3.0",
        "video-source" | "camera-id" | "camera-facing" | "camera-size" | "camera-ar"
        | "camera-fps" | "camera-high-speed" | "list-cameras" | "list-camera-sizes" => "2.2",
        "keyboard" | "mouse" | "gamepad" => "2.4",
        "video-codec" | "video-bit-rate" | "no-audio" | "audio-codec" | "audio-bit-rate"
        | "audio-source" | "video-encoder" | "audio-encoder" | "list-encoders" => "2.0",
        "power-off-on-close" => "1.21",
        "time-limit" | "no-window" => "2.6",
        _ => return None,
    })
}

/// The option name from getopt's "unknown option -- x" / "unrecognized option '--x=1'".
fn unknown_option_name(line: &str) -> Option<String> {
    let raw = if let Some((_, rest)) = line.split_once("unknown option -- ") {
        rest.split_whitespace().next()?
    } else {
        let (_, rest) = line.split_once("unrecognized option")?;
        rest.trim()
            .trim_matches(|c| c == '\'' || c == '`' || c == '"')
            .split(['\'', '"'])
            .next()?
    };
    let name = raw.trim_start_matches('-').split('=').next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Plain words for scrcpy's "Camera error: N" (Android `CameraDevice.StateCallback` codes).
fn camera_error_words(code: &str) -> &'static str {
    match code.trim() {
        "1" => "The camera is in use by another app. Close the camera app on the phone and try again.",
        "2" => "Too many cameras are open on the phone. Close the camera app and try again.",
        "3" => "The camera is turned off on the phone (by a policy or the camera privacy switch). Turn camera access on and try again.",
        "4" => "The phone's camera stopped with an error. Try again, or restart the phone.",
        "5" => "The phone's camera service stopped. Restart the phone and try again.",
        _ => "The phone wouldn't open the camera. Close any camera app and try again.",
    }
}

/// Reads one start's scrcpy log and names why the mirror failed or stopped. `None` when the
/// log shows no error (the user closed the window, or MirrorPilot stopped it).
pub fn classify(log: &str) -> Option<MirrorFailure> {
    use FailureCode::*;
    let header = log
        .lines()
        .find(|l| l.starts_with(LOG_HEADER))
        .unwrap_or("");
    let asked_h265 = header.contains("--video-codec=h265");
    // scrcpy logs the texture size once the first frame arrives: video was working.
    let video_started = log.contains("INFO: Texture:");

    // The installed scrcpy doesn't know an option (it stops before doing anything).
    if let Some(line) = first_line_with(log, &["unknown option -- ", "unrecognized option"]) {
        let option = unknown_option_name(line);
        let message = match option.as_deref() {
            Some(name) => match scrcpy_needed_for(name) {
                Some(version) => format!(
                    "Your scrcpy is too old for --{name} (it needs scrcpy {version} or newer). Update scrcpy, or turn that setting off."
                ),
                None => format!(
                    "Your scrcpy doesn't know the option --{name}. Update scrcpy, or remove it from Extra options."
                ),
            },
            None => "Your scrcpy doesn't know one of the options. Update scrcpy, or remove it from Extra options.".to_string(),
        };
        return Some(
            MirrorFailure::new(OptionUnsupported, message, Some(line))
                .with_fix(FailureFix::UpdateScrcpy),
        );
    }
    if let Some(line) = line_with(log, "does not match the client") {
        return Some(
            MirrorFailure::new(
                ScrcpyMismatch,
                "scrcpy's files don't match each other (scrcpy-server is a different version). Reinstall or update scrcpy.",
                Some(line),
            )
            .with_fix(FailureFix::UpdateScrcpy),
        );
    }
    if let Some(line) = line_with(log, "Device is unauthorized") {
        return Some(MirrorFailure::new(
            Unauthorized,
            "The phone hasn't allowed USB debugging from this PC. Unlock the phone and tap Allow on the popup.",
            Some(line),
        ));
    }
    if let Some(line) = line_with(log, "Device could not be connected (state=") {
        let state = line
            .split_once("(state=")
            .and_then(|(_, s)| s.split(')').next())
            .unwrap_or("unknown");
        return Some(MirrorFailure::new(
            PhoneOffline,
            format!("adb can't talk to the phone right now (it says \"{state}\"). Unlock it, or plug it in again."),
            Some(line),
        ));
    }
    if let Some(line) = first_line_with(
        log,
        &["Could not find ADB device", "Could not find any ADB device"],
    ) {
        return Some(MirrorFailure::new(
            PhoneNotFound,
            "adb can't see the phone. Plug it in again, or reconnect it over Wi-Fi.",
            Some(line),
        ));
    }
    if let Some(line) = first_line_with(
        log,
        &[
            "Could not forward port",
            "Could not forward any port",
            "Could not listen on",
            "cannot bind",
        ],
    ) {
        return Some(MirrorFailure::new(
            PortInUse,
            "The PC port scrcpy wanted was in use. Starting again picks another one.",
            Some(line),
        ));
    }

    // Camera view.
    if let Some(line) = line_with(log, "Camera mirroring is not supported") {
        return Some(
            MirrorFailure::new(
                CameraUnsupported,
                "This phone runs Android 11 or older; a camera view needs Android 12 or newer. Show the phone screen instead.",
                Some(line),
            )
            .with_fix(FailureFix::ShowScreen),
        );
    }
    if !video_started {
        if let Some(line) = line_with(log, "Camera error: ") {
            let code = line.rsplit("Camera error: ").next().unwrap_or("");
            let words = if line.contains("CAMERA_IN_USE") {
                camera_error_words("1")
            } else if line.contains("CAMERA_DISABLED") {
                camera_error_words("3")
            } else {
                camera_error_words(code)
            };
            return Some(
                MirrorFailure::new(CameraUnavailable, words, Some(line))
                    .with_fix(FailureFix::ShowScreen),
            );
        }
        if let Some(line) =
            first_line_with(log, &["No matching camera found", "Camera id not found"]).or_else(
                || {
                    log.lines()
                        .find(|l| l.contains("Camera with id") && l.contains("not found"))
                        .map(str::trim)
                },
            )
        {
            return Some(
                MirrorFailure::new(
                    CameraUnavailable,
                    "The phone has no camera that matches (front, back or the chosen id). Pick another camera, or show the phone screen instead.",
                    Some(line),
                )
                .with_fix(FailureFix::ShowScreen),
            );
        }
        if let Some(line) = first_line_with(
            log,
            &[
                "CAMERA_IN_USE",
                "CAMERA_DISABLED",
                "CameraAccessException",
                "Camera configuration error",
                "Camera disconnected",
            ],
        ) {
            let words = if line.contains("CAMERA_IN_USE") {
                camera_error_words("1")
            } else if line.contains("CAMERA_DISABLED") {
                camera_error_words("3")
            } else {
                camera_error_words("")
            };
            return Some(
                MirrorFailure::new(CameraUnavailable, words, Some(line))
                    .with_fix(FailureFix::ShowScreen),
            );
        }
    }

    // Second screen.
    if let Some(line) = line_with(log, "New virtual display is not supported") {
        return Some(
            MirrorFailure::new(
                NewDisplayUnsupported,
                "A second screen needs Android 10 or newer, and this phone is older. Show the phone screen instead.",
                Some(line),
            )
            .with_fix(FailureFix::ShowScreen),
        );
    }
    if let Some(line) = line_with(log, "Could not create display") {
        return Some(
            MirrorFailure::new(
                NewDisplayRefused,
                "The phone refused to make a second screen (some phones block it). Show the phone screen instead.",
                Some(line),
            )
            .with_fix(FailureFix::ShowScreen),
        );
    }

    // Video encoder.
    let encoder_line = first_line_with(
        log,
        &[
            "Could not create default video encoder for ",
            "Could not create video encoder '",
            "Video encoder '",
        ],
    )
    .filter(|l| {
        !l.starts_with("Video encoder '") || l.contains("not found") || l.contains("does not match")
    });
    if let Some(line) = encoder_line {
        if line.contains(" for h265") || line.contains("(video/hevc)") {
            return Some(
                MirrorFailure::new(
                    H265Unsupported,
                    "This phone can't encode H.265 video. Use H.264 for it (MirrorPilot remembers this per phone).",
                    Some(line),
                )
                .with_fix(FailureFix::UseH264),
            );
        }
        let message = if line.starts_with("Could not create default") {
            "The phone's video encoder wouldn't start. Restart the phone and try again."
        } else {
            "The video encoder named in Extra options isn't on this phone. Remove --video-encoder from Extra options (the log lists the ones it has)."
        };
        return Some(MirrorFailure::new(EncoderUnavailable, message, Some(line)));
    }
    if !video_started && asked_h265 {
        if let Some(line) = first_line_with(
            log,
            &[
                "video/hevc",
                "Capture/encoding error",
                "Video encoding error",
                "MediaCodec$CodecException",
            ],
        ) {
            return Some(
                MirrorFailure::new(
                    H265Unsupported,
                    "The phone's H.265 encoder failed to start. Use H.264 for it (MirrorPilot remembers this per phone).",
                    Some(line),
                )
                .with_fix(FailureFix::UseH264),
            );
        }
    }

    if let Some(line) = line_with(log, "INJECT_EVENTS") {
        return Some(MirrorFailure::new(
            InputBlocked,
            "The phone blocks taps and typing from the PC. On Xiaomi, Redmi and POCO phones turn on \"USB debugging (Security settings)\" in Developer options, then restart the phone.",
            Some(line),
        ));
    }

    // "Type with your PC keyboard": scrcpy's controller couldn't open /dev/uhid (redroid
    // and some emulators: EACCES when it is root-only, ENODEV without the host's uhid
    // module), which ends the whole mirror. Typing the normal way works there.
    if let Some(line) = log
        .lines()
        .position(|l| l.contains("UhidManager"))
        .and_then(|i| {
            // The exception line just above the stack frame, else the frame itself.
            log.lines()
                .take(i)
                .filter(|l| l.contains("Exception"))
                .last()
                .or_else(|| log.lines().nth(i))
        })
    {
        let failure = MirrorFailure::new(
            KeyboardUnsupported,
            "This device can't make the virtual keyboard that \"Type with your PC keyboard\" uses (common on emulators). Mirror it with normal typing instead (MirrorPilot remembers this per device).",
            Some(line),
        );
        return Some(if header.contains("--keyboard=uhid") {
            failure.with_fix(FailureFix::PlainKeyboard)
        } else {
            failure
        });
    }

    // A real drop: auto-reconnect handles these.
    if let Some(line) = first_line_with(
        log,
        &[
            "WARN: Device disconnected",
            "ERROR: Server connection failed",
            "ERROR: Capture/encoding error",
            "ERROR: Connection refused",
            "ERROR: Could not",
            "ERROR: Demuxer",
            "device offline",
        ],
    ) {
        return Some(MirrorFailure::new(
            Disconnected,
            "The connection to the phone dropped.",
            Some(line),
        ));
    }
    if let Some(line) = log.lines().find(|l| l.contains("ERROR: ")) {
        let line = line_with(line, "ERROR: ").unwrap_or(line);
        return Some(MirrorFailure::new(
            ScrcpyError,
            format!("scrcpy stopped with an error: {line}"),
            Some(line),
        ));
    }
    None
}

/// The previous start's log next to `log` (`phone.log` -> `phone.prev.log`).
pub fn previous_log_path(log: &Path) -> PathBuf {
    let stem = log.file_stem().and_then(|s| s.to_str()).unwrap_or("mirror");
    log.with_file_name(format!("{stem}.prev.log"))
}

/// Before a new start: the current log becomes the previous one (cut to its end if it grew
/// big), so the logs of the last two starts are kept and older ones are dropped.
pub fn rotate_log(log: &Path) {
    let Ok(meta) = fs::metadata(log) else {
        return;
    };
    let prev = previous_log_path(log);
    if meta.len() <= PREV_MAX_BYTES {
        let _ = fs::rename(log, &prev);
        return;
    }
    let mut tail = Vec::new();
    if let Ok(mut f) = fs::File::open(log) {
        if f.seek(SeekFrom::End(-(PREV_KEEP_BYTES as i64))).is_ok() {
            let _ = f.read_to_end(&mut tail);
        }
    }
    let mut out = b"(start of the log cut)\n".to_vec();
    out.extend_from_slice(&tail);
    let _ = fs::write(&prev, out);
    let _ = fs::remove_file(log);
}

/// Creates the log for a new start with MirrorPilot's first line (the scrcpy options used).
pub fn create_log(log: &Path, args: &[String]) -> std::io::Result<fs::File> {
    rotate_log(log);
    let mut file = fs::File::create(log)?;
    let shown: Vec<String> = args
        .iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        })
        .collect();
    writeln!(file, "{LOG_HEADER} {}", shown.join(" "))?;
    Ok(file)
}

/// The reason in a log file, if it shows one.
pub fn classify_file(log: &Path) -> Option<MirrorFailure> {
    let bytes = fs::read(log).ok()?;
    classify(&String::from_utf8_lossy(&bytes))
}

/// Waits briefly after a start until the mirror is clearly running or has stopped, so the
/// command line and agents get the reason instead of "started". A mirror counts as running
/// once its first video frame arrived (scrcpy logs the texture size), or after `limit`
/// (7 s more when an error is logged or the phone hasn't answered yet).
pub fn wait_for_start(pid: u32, log: &Path, limit: Duration) -> Result<(), Option<MirrorFailure>> {
    wait_for_starts(&[(pid, log.to_path_buf())], limit).remove(0)
}

/// Extra wait when the log shows an error but scrcpy hasn't stopped yet, or the phone
/// hasn't answered yet (a busy phone can take several seconds for either).
const EXTRA_WAIT: Duration = Duration::from_secs(7);

/// `wait_for_start` for several mirrors at once (one shared wait, not one per phone).
pub fn wait_for_starts(
    starts: &[(u32, PathBuf)],
    limit: Duration,
) -> Vec<Result<(), Option<MirrorFailure>>> {
    let begin = Instant::now();
    let mut done: Vec<Option<Result<(), Option<MirrorFailure>>>> = vec![None; starts.len()];
    loop {
        for (i, (pid, log)) in starts.iter().enumerate() {
            if done[i].is_some() {
                continue;
            }
            if !crate::is_scrcpy_pid_alive(*pid) {
                done[i] = Some(Err(classify_file(log)));
                continue;
            }
            let text = fs::read_to_string(log).unwrap_or_default();
            // An error is logged (scrcpy is about to stop) or the phone hasn't answered yet
            // (a busy phone): wait a little longer before calling it running.
            let unsure = text.contains("ERROR: ") || !text.contains("[server] INFO: Device:");
            let limit = if unsure { limit + EXTRA_WAIT } else { limit };
            if text.contains("INFO: Texture:") || begin.elapsed() >= limit {
                done[i] = Some(Ok(()));
            }
        }
        if done.iter().all(Option::is_some) {
            return done.into_iter().map(|d| d.unwrap_or(Ok(()))).collect();
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/scrcpy")
            .join(name);
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn code(name: &str) -> Option<FailureCode> {
        classify(&fixture(name)).map(|f| f.error_code)
    }

    #[test]
    fn h265_encoder_missing_offers_h264() {
        let f = classify(&fixture("h265_no_encoder.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::H265Unsupported);
        assert_eq!(f.fix, Some(FailureFix::UseH264));
        assert!(!f.retry_helps());
        assert_eq!(
            f.detail.as_deref(),
            Some("Could not create default video encoder for h265")
        );
    }

    #[test]
    fn h265_encoder_that_fails_at_start_offers_h264() {
        assert_eq!(
            code("h265_codec_exception.log"),
            Some(FailureCode::H265Unsupported)
        );
    }

    #[test]
    fn a_device_without_the_virtual_keyboard_offers_normal_typing() {
        for name in ["uhid_permission_denied.log", "uhid_no_device.log"] {
            let f = classify(&fixture(name)).unwrap();
            assert_eq!(f.error_code, FailureCode::KeyboardUnsupported, "{name}");
            assert_eq!(f.fix, Some(FailureFix::PlainKeyboard), "{name}");
            assert!(!f.retry_helps(), "{name}: the same settings fail the same way");
        }
        let f = classify(&fixture("uhid_permission_denied.log")).unwrap();
        assert_eq!(
            f.detail.as_deref(),
            Some("java.io.IOException: android.system.ErrnoException: open failed: EACCES (Permission denied)")
        );
        assert_eq!(f.error_code.as_str(), "keyboard_unsupported");
    }

    #[test]
    fn a_uhid_error_without_the_keyboard_option_has_no_typing_fix() {
        // e.g. --mouse=uhid from Extra options: dropping --keyboard=uhid wouldn't help.
        let log = fixture("uhid_no_device.log").replace(" --keyboard=uhid", " --mouse=uhid");
        let f = classify(&log).unwrap();
        assert_eq!(f.error_code, FailureCode::KeyboardUnsupported);
        assert_eq!(f.fix, None);
    }

    #[test]
    fn the_same_encoder_error_after_video_worked_is_a_drop() {
        // HyperOS after unlock: video ran, then the encoder stopped; reconnect should run.
        let f = classify(&fixture("hyperos_unlock_drop.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::Disconnected);
        assert!(f.retry_helps());
    }

    #[test]
    fn encoder_errors_without_h265_are_drops() {
        let log = "MirrorPilot started scrcpy with: -s x\n[server] ERROR: Capture/encoding error: java.lang.IllegalArgumentException: null\nWARN: Device disconnected\n";
        assert_eq!(classify(log).unwrap().error_code, FailureCode::Disconnected);
    }

    #[test]
    fn camera_before_android_12_offers_the_screen() {
        let f = classify(&fixture("camera_android11.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::CameraUnsupported);
        assert_eq!(f.fix, Some(FailureFix::ShowScreen));
    }

    #[test]
    fn camera_in_use_says_so() {
        let f = classify(&fixture("camera_in_use.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::CameraUnavailable);
        assert!(f.message.contains("in use"), "{}", f.message);
        assert_eq!(f.fix, Some(FailureFix::ShowScreen));
    }

    #[test]
    fn camera_turned_off_says_so() {
        let f = classify(&fixture("camera_disabled.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::CameraUnavailable);
        assert!(f.message.contains("turned off"), "{}", f.message);
    }

    #[test]
    fn missing_camera_says_so() {
        assert_eq!(
            code("camera_not_found.log"),
            Some(FailureCode::CameraUnavailable)
        );
    }

    #[test]
    fn second_screen_failures() {
        assert_eq!(
            code("new_display_android9.log"),
            Some(FailureCode::NewDisplayUnsupported)
        );
        let f = classify(&fixture("new_display_refused.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::NewDisplayRefused);
        assert_eq!(f.fix, Some(FailureFix::ShowScreen));
    }

    #[test]
    fn unknown_option_names_the_scrcpy_needed() {
        let f = classify(&fixture("unknown_option_windows.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::OptionUnsupported);
        assert!(
            f.message.contains("--new-display") && f.message.contains("3.0"),
            "{}",
            f.message
        );
        assert_eq!(f.fix, Some(FailureFix::UpdateScrcpy));
        let f = classify(&fixture("unrecognized_option.log")).unwrap();
        assert!(
            f.message.contains("--video-source") && f.message.contains("2.2"),
            "{}",
            f.message
        );
        let f = classify(&fixture("unknown_option_frobnicate.log")).unwrap();
        assert!(
            f.message.contains("--frobnicate") && f.message.contains("Extra options"),
            "{}",
            f.message
        );
    }

    #[test]
    fn scrcpy_version_mismatch() {
        assert_eq!(
            code("server_mismatch.log"),
            Some(FailureCode::ScrcpyMismatch)
        );
    }

    #[test]
    fn phone_state_failures() {
        let f = classify(&fixture("unauthorized.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::Unauthorized);
        assert!(!f.retry_helps());
        let f = classify(&fixture("offline.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::PhoneOffline);
        assert!(f.message.contains("\"offline\"") && f.retry_helps());
        assert_eq!(code("not_found.log"), Some(FailureCode::PhoneNotFound));
    }

    #[test]
    fn port_in_use_retries() {
        let f = classify(&fixture("port_in_use.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::PortInUse);
        assert!(f.retry_helps());
    }

    #[test]
    fn named_encoder_missing() {
        let f = classify(&fixture("encoder_not_found.log")).unwrap();
        assert_eq!(f.error_code, FailureCode::EncoderUnavailable);
        assert!(f.message.contains("Extra options"));
    }

    #[test]
    fn xiaomi_input_blocked() {
        assert_eq!(code("inject_events.log"), Some(FailureCode::InputBlocked));
    }

    #[test]
    fn plain_drop_and_clean_close() {
        assert_eq!(
            code("device_disconnected.log"),
            Some(FailureCode::Disconnected)
        );
        assert_eq!(code("closed_by_user.log"), None);
        assert_eq!(classify(""), None);
    }

    #[test]
    fn other_errors_are_named_and_not_retried() {
        let f = classify("ERROR: Something new went wrong\n").unwrap();
        assert_eq!(f.error_code, FailureCode::ScrcpyError);
        assert!(f.message.ends_with("Something new went wrong"));
        assert!(!f.retry_helps());
    }

    #[test]
    fn codes_serialise_as_their_names() {
        for code in [
            FailureCode::H265Unsupported,
            FailureCode::PortInUse,
            FailureCode::ScrcpyError,
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
        }
    }

    #[test]
    fn logs_of_the_last_two_starts_are_kept() {
        let dir = std::env::temp_dir().join(format!("mp-mirrorlog-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("phone.log");
        for n in 1..=3 {
            let mut f = create_log(&log, &[format!("--start={n}"), "a b".into()]).unwrap();
            writeln!(f, "run {n}").unwrap();
        }
        let now = fs::read_to_string(&log).unwrap();
        let prev = fs::read_to_string(previous_log_path(&log)).unwrap();
        assert!(
            now.starts_with(LOG_HEADER)
                && now.contains("--start=3 \"a b\"")
                && now.contains("run 3")
        );
        assert!(prev.contains("run 2") && !prev.contains("run 1"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);

        // A big log is cut to its end when it becomes the previous one.
        fs::write(&log, vec![b'x'; (PREV_MAX_BYTES + 10) as usize]).unwrap();
        rotate_log(&log);
        let cut = fs::metadata(previous_log_path(&log)).unwrap().len();
        assert!(cut <= PREV_KEEP_BYTES + 64, "{cut}");
        assert!(!log.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}

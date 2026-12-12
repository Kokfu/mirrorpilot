//! A stand-in for `scrcpy.exe` used for README screenshots and the CLI tests: answers
//! `--version`, otherwise prints what a working scrcpy prints and stays alive (so the app
//! shows the phone as "mirroring") until MirrorPilot stops it. Opens no window.
//! Build: `rustc -O fake_scrcpy.rs -o scrcpy.exe`.
//!
//! `MP_DEMO_SCRCPY_FAIL` makes starts fail the way real scrcpy does, with its real
//! messages, to try MirrorPilot's failure reasons. A comma list of `kind` (every phone) or
//! `serial=kind` (one phone). Kinds:
//!   h265          fails when asked for H.265 (`--video-codec=h265`)
//!   camera        a camera view fails (the phone runs Android 11)
//!   camera_busy   a camera view fails (the camera is in use)
//!   second_screen a second screen is refused
//!   old           this scrcpy doesn't know --new-display / --video-source (scrcpy 2.1)
//!   unauthorized  USB debugging isn't allowed yet
//!   port          the PC port is taken
//!   drop          runs for 3 seconds, then the phone disconnects
//! A failure comes after about 0.8 s, like a real one (scrcpy-server has to start first).

use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("scrcpy 3.3.1 (demo stand-in)");
        return;
    }
    let serial = args
        .iter()
        .position(|a| a == "-s")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_default();
    let has = |flag: &str| {
        args.iter()
            .any(|a| a == flag || a.starts_with(&format!("{flag}=")))
    };
    let kinds: Vec<String> = std::env::var("MP_DEMO_SCRCPY_FAIL")
        .unwrap_or_default()
        .split(',')
        .filter_map(|item| match item.trim().split_once('=') {
            Some((s, kind)) if s == serial => Some(kind.to_string()),
            Some(_) => None,
            None => Some(item.trim().to_string()),
        })
        .filter(|k| !k.is_empty())
        .collect();
    let wants = |kind: &str| kinds.iter().any(|k| k == kind);

    eprintln!("scrcpy 3.3.1 <https://github.com/Genymobile/scrcpy>");
    if wants("old") && (has("--new-display") || has("--video-source")) {
        let flag = if has("--new-display") {
            "new-display"
        } else {
            "video-source"
        };
        eprintln!("scrcpy.exe: unknown option -- {flag}");
        std::process::exit(1);
    }
    if wants("unauthorized") {
        eprintln!("ERROR: Device is unauthorized:");
        eprintln!("ERROR:     -->   (usb)  {serial:<30}  unauthorized");
        eprintln!("ERROR: A popup should open on the device to request authorization.");
        eprintln!(
            "ERROR: Check the FAQ: <https://github.com/Genymobile/scrcpy/blob/master/FAQ.md>"
        );
        eprintln!("ERROR: Server connection failed");
        std::process::exit(1);
    }
    eprintln!("INFO: ADB device found:");
    eprintln!("INFO:     --> (usb)  {serial:<30}  device  Demo_phone");
    eprintln!("scrcpy-server: 1 file pushed, 0 skipped. 30.2 MB/s (90980 bytes in 0.003s)");
    std::thread::sleep(Duration::from_millis(800));
    if wants("port") {
        eprintln!("adb.exe: error: cannot bind listener: cannot bind to 127.0.0.1:27183: Only one usage of each socket address (protocol/network address/port) is normally permitted. (10048)");
        eprintln!("ERROR: \"adb forward\" returned with value 1");
        eprintln!("ERROR: Could not forward port 27183");
        eprintln!("ERROR: Server connection failed");
        std::process::exit(1);
    }
    let android = if wants("camera") { 11 } else { 14 };
    eprintln!("[server] INFO: Device: [Demo] demo Demo_phone (Android {android})");
    let fail = |lines: &[&str]| -> ! {
        for line in lines {
            eprintln!("{line}");
        }
        eprintln!("INFO: Renderer: direct3d");
        eprintln!("ERROR: Demuxer 'video': stream disabled due to connection error");
        eprintln!("ERROR: Demuxer error");
        std::process::exit(1);
    };
    if has("--video-source") && wants("camera") {
        eprintln!("[server] ERROR: Camera mirroring is not supported before Android 12");
        eprintln!("ERROR: Server connection failed");
        std::process::exit(1);
    }
    if has("--video-source") && wants("camera_busy") {
        fail(&[
            "[server] INFO: Using camera '0'",
            "[server] ERROR: Camera error: 1",
        ]);
    }
    if has("--new-display") && wants("second_screen") {
        fail(&[
            "[server] ERROR: Could not create display",
            "java.lang.SecurityException: Requires CAPTURE_VIDEO_OUTPUT or CAPTURE_SECURE_VIDEO_OUTPUT permission to create a virtual display that is not owned by the caller",
        ]);
    }
    if args.iter().any(|a| a == "--video-codec=h265") && wants("h265") {
        fail(&[
            "[server] ERROR: Could not create default video encoder for h265",
            "List of video encoders:",
            "    --video-codec=h264 --video-encoder=OMX.google.h264.encoder        (hybrid)",
            "[server] ERROR: Exception on thread Thread[video,5,main]",
            "java.lang.IllegalArgumentException: Failed to initialize video/hevc, error 0xfffffffe",
        ]);
    }
    eprintln!("INFO: Renderer: direct3d");
    eprintln!("INFO: Texture: 1080x2400");
    if wants("drop") {
        std::thread::sleep(Duration::from_secs(3));
        eprintln!("WARN: Device disconnected");
        std::process::exit(0);
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

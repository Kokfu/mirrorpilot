//! A stand-in for `adb.exe` that reports made-up phones, used only to take
//! README screenshots without showing anyone's real serials, IPs or screens.
//! Build: `rustc -O fake_adb.rs -o adb.exe` (no dependencies).
//!
//! `MP_DEMO_PHONES` = how many phones to list (0–3, default 3).
//! `MP_DEMO_UNAUTHORIZED=1` lists the last phone as "unauthorized".
//! `uiautomator dump` answers with a small made-up screen ("Android", "Settings", "Search"),
//! and `exec-out screencap` (raw, or `-p` for PNG) with a made-up home screen picture.
//! `adb shell` with a pipe (Group Control's input) and `adb shell input …` write taps,
//! swipes and keys to a file per phone, which the demo phone windows (fake_scrcpy.rs) show.
//! `MP_ADB_LOG=<file>` appends one line per call, `<unix ms> <args>`, so the
//! benchmarks in `scripts/bench/` can count how many adb processes the app starts.

use std::env;
use std::io::Write;

struct Phone {
    serial: &'static str,
    tail: &'static str,
    android: &'static str,
    size: &'static str,
    battery: u8,
    charging: bool,
}

const PHONES: [Phone; 3] = [
    Phone {
        serial: "192.168.1.41:5555",
        tail: "product:shiba model:Pixel_8 device:shiba transport_id:1",
        android: "15",
        size: "1080x2400",
        battery: 82,
        charging: false,
    },
    Phone {
        serial: "192.168.1.42:5555",
        tail: "product:a54xnsxx model:SM_A546E device:a54x transport_id:2",
        android: "14",
        size: "1080x2340",
        battery: 64,
        charging: true,
    },
    Phone {
        serial: "DEMO7F3A21",
        tail: "usb:1-1 product:sapphire model:Redmi_Note_13 device:sapphire transport_id:3",
        android: "14",
        size: "1080x2400",
        battery: 47,
        charging: false,
    },
];

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if let Ok(log) = env::var("MP_ADB_LOG") {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        // One write per line: several copies of this program may log at the same time.
        let line = format!("{ms} {}\n", args.join(" "));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            let _ = f.write_all(line.as_bytes());
        }
    }
    let count = env::var("MP_DEMO_PHONES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(3)
        .min(PHONES.len());
    let unauthorized = env::var("MP_DEMO_UNAUTHORIZED").map(|v| v == "1").unwrap_or(false);

    // Strip a leading `-s <serial>`.
    let (serial, rest): (Option<&str>, &[String]) = if args.first().map(String::as_str) == Some("-s") && args.len() >= 2 {
        (Some(args[1].as_str()), &args[2..])
    } else {
        (None, &args[..])
    };
    let phone = serial.and_then(|s| PHONES.iter().find(|p| p.serial == s));
    let joined = rest.join(" ");

    match rest.first().map(String::as_str) {
        Some("version") => println!("Android Debug Bridge version 1.0.41\nVersion 36.0.0-demo"),
        Some("devices") => {
            println!("List of devices attached");
            for (i, p) in PHONES.iter().take(count).enumerate() {
                if unauthorized && i + 1 == count {
                    println!("{:<22} unauthorized {}", p.serial, "transport_id:9");
                } else {
                    println!("{:<22} device {}", p.serial, p.tail);
                }
            }
        }
        Some("connect") => println!("connected to {}", rest.get(1).map(String::as_str).unwrap_or("")),
        Some("disconnect") => println!("disconnected"),
        Some("get-state") => println!("device"),
        Some("shell") => {
            let p = match phone {
                Some(p) => p,
                None => return,
            };
            if rest.len() == 1 {
                // `adb shell` with commands on stdin: Group Control's input pipe.
                interactive_shell(p);
            } else if rest.get(1).map(String::as_str) == Some("input") {
                run_shell_line(p, &rest[1..].join(" "));
            } else if joined.contains("ro.build.version.release") {
                println!("{}", p.android);
            } else if joined.contains("wm size") {
                println!("Physical size: {}", p.size);
            } else if joined.contains("dumpsys battery") {
                println!("Current Battery Service state:\n  AC powered: {}\n  level: {}\n  scale: 100", p.charging, p.battery);
            } else if joined.contains("uiautomator dump") {
                // A made-up home screen, so text steps ("Wait for text", "Tap text") work.
                let (w, h) = p.size.split_once('x').unwrap_or(("1080", "2400"));
                println!(
                    "<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation=\"0\">\
<node index=\"0\" text=\"\" class=\"android.widget.FrameLayout\" package=\"com.example.launcher\" bounds=\"[0,0][{w},{h}]\">\
<node index=\"0\" text=\"Android\" class=\"android.widget.TextView\" package=\"com.example.launcher\" bounds=\"[80,300][1000,420]\" />\
<node index=\"1\" text=\"Settings\" class=\"android.widget.TextView\" package=\"com.example.launcher\" bounds=\"[80,600][400,700]\" />\
<node index=\"2\" text=\"Search\" class=\"android.widget.EditText\" package=\"com.example.launcher\" bounds=\"[80,1900][1000,2020]\" />\
</node></hierarchy>"
                );
            } else if joined.contains("ip route") {
                println!("192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.4x");
            }
        }
        Some("exec-out") if rest.get(1).map(String::as_str) == Some("screencap") => {
            let p = match phone {
                Some(p) => p,
                None => return,
            };
            let (w, h) = p.size.split_once('x').unwrap_or(("1080", "2400"));
            let (w, h) = (w.parse().unwrap_or(1080), h.parse().unwrap_or(2400));
            let seed = PHONES.iter().position(|q| q.serial == p.serial).unwrap_or(0) as u32;
            let rgba = home_screen(w, h, seed);
            let out = if rest.iter().any(|a| a == "-p") {
                png(w, h, &rgba)
            } else {
                let mut b = Vec::with_capacity(16 + rgba.len());
                for word in [w, h, 1, 0] {
                    b.extend_from_slice(&word.to_le_bytes()); // width, height, RGBA_8888, colour space
                }
                b.extend_from_slice(&rgba);
                b
            };
            let _ = std::io::stdout().write_all(&out);
        }
        // start-server, kill-server, forward, install, push, logcat, tcpip, … succeed quietly.
        _ => {}
    }
}

/// Where taps, swipes and keys sent to `serial` are written for its demo phone window
/// (fake_scrcpy.rs reads the same file): `MP_DEMO_INPUT_DIR`, or a folder in TEMP.
fn input_file(serial: &str) -> std::path::PathBuf {
    let dir = env::var_os("MP_DEMO_INPUT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| env::temp_dir().join("mirrorpilot-demo-input"));
    let _ = std::fs::create_dir_all(&dir);
    let name: String = serial.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    dir.join(format!("{name}.txt"))
}

/// Reads `cmd; echo SENTINEL` lines until `exit`, as a real `adb shell` with a pipe would.
fn interactive_shell(p: &Phone) {
    use std::io::BufRead;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        for cmd in line.split(';') {
            let cmd = cmd.trim();
            if cmd == "exit" {
                return;
            }
            if let Some(text) = cmd.strip_prefix("echo ") {
                let _ = writeln!(out, "{text}");
            } else {
                run_shell_line(p, cmd);
            }
        }
        let _ = out.flush();
    }
}

/// `input [-d N] tap|swipe|keyevent|motionevent …`: written to the phone's input file, as
/// fractions of its screen, so its demo window shows the touch. Anything else is ignored.
fn run_shell_line(p: &Phone, cmd: &str) {
    let mut words: Vec<&str> = cmd.split_whitespace().collect();
    if words.first() != Some(&"input") {
        return;
    }
    words.remove(0);
    if words.first() == Some(&"-d") && words.len() >= 2 {
        words.drain(..2);
    }
    let (w, h) = p.size.split_once('x').unwrap_or(("1080", "2400"));
    let (w, h): (f32, f32) = (w.parse().unwrap_or(1080.0), h.parse().unwrap_or(2400.0));
    let num = |i: usize| words.get(i).and_then(|v| v.parse::<f32>().ok());
    let line = match words.first().copied() {
        Some("tap") => match (num(1), num(2)) {
            (Some(x), Some(y)) => format!("tap {:.4} {:.4}", x / w, y / h),
            _ => return,
        },
        Some("swipe") => match (num(1), num(2), num(3), num(4)) {
            (Some(x1), Some(y1), Some(x2), Some(y2)) => {
                format!("swipe {:.4} {:.4} {:.4} {:.4}", x1 / w, y1 / h, x2 / w, y2 / h)
            }
            _ => return,
        },
        Some("keyevent") => format!("key {}", words.get(1).unwrap_or(&"")),
        _ => return,
    };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(input_file(p.serial)) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// A made-up home screen: a gradient wallpaper, a clock bar and a 4x4 grid of app squares.
fn home_screen(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let tops = [(40u32, 90u32, 170u32), (120, 60, 150), (20, 120, 110)];
    let bottoms = [(10u32, 20u32, 60u32), (40, 15, 60), (5, 40, 45)];
    let (t, b) = (tops[seed as usize % 3], bottoms[seed as usize % 3]);
    let apps = [
        (66u8, 133u8, 244u8), (52, 168, 83), (251, 188, 5), (234, 67, 53),
        (120, 120, 130), (171, 71, 188), (0, 172, 193), (255, 112, 67),
    ];
    let cell = w / 4;
    let icon = cell * 3 / 5;
    let grid_top = h * 3 / 10;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let mix = |a: u32, c: u32| ((a * (h - y) + c * y) / h) as u8;
        let bg = (mix(t.0, b.0), mix(t.1, b.1), mix(t.2, b.2));
        for x in 0..w {
            let mut c = bg;
            // The clock: a light bar near the top.
            if y > h / 10 && y < h / 10 + h / 25 && x > w / 4 && x < w * 3 / 4 {
                c = (235, 235, 245);
            }
            // App squares.
            if y >= grid_top {
                let (row, col) = ((y - grid_top) / cell, x / cell);
                let (ix, iy) = (x % cell, (y - grid_top) % cell);
                let off = (cell - icon) / 2;
                if row < 4 && ix >= off && ix < off + icon && iy >= off && iy < off + icon {
                    c = apps[((row * 4 + col) as usize) % apps.len()];
                }
            }
            // The search bar near the bottom.
            if y > h * 85 / 100 && y < h * 85 / 100 + h / 22 && x > w / 12 && x < w * 11 / 12 {
                c = (245, 245, 250);
            }
            px.extend_from_slice(&[c.0, c.1, c.2, 255]);
        }
    }
    px
}

/// An uncompressed (stored) PNG of `rgba`.
fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &byte in data {
            c ^= byte as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    // Rows of RGB, each with filter byte 0.
    let mut raw = Vec::with_capacity((h * (w * 3 + 1)) as usize);
    for row in rgba.chunks(w as usize * 4) {
        raw.push(0);
        for p in row.chunks(4) {
            raw.extend_from_slice(&p[..3]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(if i + 1 == blocks.len() { 1 } else { 0 });
        let n = block.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

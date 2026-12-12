//! A stand-in for `adb.exe` that reports made-up phones, used only to take
//! README screenshots without showing anyone's real serials, IPs or screens.
//! Build: `rustc -O fake_adb.rs -o adb.exe` (no dependencies).
//!
//! `MP_DEMO_PHONES` = how many phones to list (0–3, default 3).
//! `MP_DEMO_UNAUTHORIZED=1` lists the last phone as "unauthorized".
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
            if joined.contains("ro.build.version.release") {
                println!("{}", p.android);
            } else if joined.contains("wm size") {
                println!("Physical size: {}", p.size);
            } else if joined.contains("dumpsys battery") {
                println!("Current Battery Service state:\n  AC powered: {}\n  level: {}\n  scale: 100", p.charging, p.battery);
            } else if joined.contains("ip route") {
                println!("192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.4x");
            }
        }
        // start-server, kill-server, forward, install, push, logcat, tcpip, … succeed quietly.
        _ => {}
    }
}

//! Installing an update over a running MirrorPilot: a release zip is built from this
//! build's programs and `install.ps1`, installed into a throwaway folder, and then
//! installed again with [`install_from_zip`] while `mirrorpilot mcp` runs from that folder,
//! as an AI app keeps it running. Nothing outside `target/tmp` is touched: PATH, the
//! Settings > Apps entry, shortcuts and the old ADB Mirror folder all point into the test
//! folder or are switched off.
#![cfg(windows)]

use adb_mirror::updates::{
    install_from_zip, is_set_aside_file, remove_set_aside_files, sha256_hex,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROGRAMS: [(&str, &str); 4] = [
    ("mirrorpilot.exe", env!("CARGO_BIN_EXE_mirrorpilot")),
    ("mirrorpilot-gui.exe", env!("CARGO_BIN_EXE_mirrorpilot-gui")),
    ("adb-mirror.exe", env!("CARGO_BIN_EXE_adb-mirror")),
    ("adb-mirror-gui.exe", env!("CARGO_BIN_EXE_adb-mirror-gui")),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn system32(name: &str) -> PathBuf {
    let sys = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(sys).join("System32").join(name)
}

/// install.ps1's switches that keep it inside `base`.
fn sandbox_args(base: &Path) -> Vec<String> {
    let mut a = vec!["-NoPathUpdate".to_string(), "-NoUninstallEntry".to_string()];
    for (flag, dir) in [
        ("-DesktopDir", "desktop"),
        ("-StartMenuDir", "start"),
        ("-LegacyDir", "legacy"),
    ] {
        a.push(flag.to_string());
        a.push(base.join(dir).display().to_string());
    }
    a
}

#[test]
fn update_installs_over_a_running_copy() {
    let base = root()
        .join("target")
        .join("tmp")
        .join(format!("update-install-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let (release, install, staging) = (base.join("release"), base.join("inst"), base.join("staging"));
    for d in [&release, &staging, &base.join("desktop"), &base.join("start"), &base.join("legacy")] {
        fs::create_dir_all(d).unwrap();
    }

    // A release zip, as CI makes it.
    for (name, built) in PROGRAMS {
        fs::copy(built, release.join(name)).unwrap();
    }
    for f in ["install.ps1", "uninstall.ps1"] {
        fs::copy(root().join(f), release.join(f)).unwrap();
    }
    let zip = base.join("mirrorpilot-test-windows-x64.zip");
    let ok = Command::new(system32("tar.exe"))
        .arg("-a")
        .arg("-cf")
        .arg(&zip)
        .arg("-C")
        .arg(&release)
        .arg(".")
        .status()
        .unwrap()
        .success();
    assert!(ok, "tar.exe made the zip");
    let sha = sha256_hex(&fs::read(&zip).unwrap()).unwrap();

    // First install, the ordinary way.
    let ps = system32("WindowsPowerShell\\v1.0\\powershell.exe");
    let out = Command::new(&ps)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(release.join("install.ps1"))
        .arg("-InstallDir")
        .arg(&install)
        .args(sandbox_args(&base))
        .output()
        .unwrap();
    assert!(out.status.success(), "first install: {}", String::from_utf8_lossy(&out.stderr));
    assert!(install.join("uninstall.ps1").is_file());
    assert!(base.join("desktop").join("MirrorPilot.lnk").is_file());
    // The user removes the Desktop shortcut; an update must not bring it back.
    fs::remove_file(base.join("desktop").join("MirrorPilot.lnk")).unwrap();

    // An AI app's MCP connection, running from the install folder.
    let data = base.join("profile");
    fs::create_dir_all(&data).unwrap();
    let mut mcp = Command::new(install.join("mirrorpilot.exe"))
        .arg("mcp")
        .env("LOCALAPPDATA", &data)
        .env("APPDATA", &data)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(mcp.try_wait().unwrap().is_none(), "mcp keeps running");

    // A wrong checksum installs nothing.
    let bad = install_from_zip(&zip, &"0".repeat(64), None, &install, &staging, &[], &mut |_| {});
    assert!(bad.unwrap_err().contains("SHA-256"));

    // The update itself.
    let extra = sandbox_args(&base);
    let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
    let version = env!("CARGO_PKG_VERSION");
    let mut stages = Vec::new();
    let printed = install_from_zip(
        &zip,
        &sha,
        Some(version),
        &install,
        &staging,
        &extra,
        &mut |s| stages.push(s.to_string()),
    )
    .unwrap_or_else(|e| panic!("update failed: {e}"));
    assert!(printed.contains("Installed MirrorPilot to"), "{printed}");
    assert_eq!(stages, ["Checking the download…", "Installing…"]);

    // New programs in place; the running one set aside; the mcp connection still running.
    for (name, built) in PROGRAMS {
        assert_eq!(fs::read(install.join(name)).unwrap(), fs::read(built).unwrap(), "{name}");
    }
    let aside: Vec<String> = fs::read_dir(&install)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_set_aside_file(n))
        .collect();
    assert_eq!(aside.len(), 1, "only the running mirrorpilot.exe is set aside: {aside:?}");
    assert!(aside[0].starts_with("mirrorpilot.exe.old-"));
    assert!(mcp.try_wait().unwrap().is_none(), "mcp still running after the update");
    assert!(!base.join("desktop").join("MirrorPilot.lnk").exists(), "Desktop shortcut not added back");
    assert!(base.join("start").join("MirrorPilot.lnk").is_file());

    // Once the connection ends, the old file can go.
    drop(mcp.stdin.take());
    let _ = mcp.kill();
    let _ = mcp.wait();
    assert_eq!(remove_set_aside_files(&install), 1);

    // The version check refuses a zip of another version.
    let other = install_from_zip(&zip, &sha, Some("99.0.0"), &install, &staging, &extra, &mut |_| {});
    assert!(other.unwrap_err().contains("not 99.0.0"));

    let _ = fs::remove_dir_all(&base);
}

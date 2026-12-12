//! End-to-end tests of the `mirrorpilot` CLI against the demo stand-ins for adb and scrcpy
//! (`scripts/demo/fake_adb.rs`, `fake_scrcpy.rs`). Nothing here reaches a real phone:
//! `ADB_PATH` / `SCRCPY_PATH` point at the fakes, `PATH` is cut down to the system folder,
//! and every test gets its own throwaway profile (`LOCALAPPDATA`, `APPDATA`, `USERPROFILE`)
//! under `target/tmp`, removed when the test ends. Tests share no files or ports, so they
//! run in parallel.
//!
//! The fakes are compiled with `rustc` once per test run into `target/tmp/fake-tools`
//! (skipped when already newer than their source). Without `rustc` the tests print a note
//! and pass without checking anything.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const EXE: &str = std::env::consts::EXE_SUFFIX;
/// The phones fake adb lists (`MP_DEMO_PHONES=3`).
const DEMO_SERIALS: [&str; 3] = ["192.168.1.41:5555", "192.168.1.42:5555", "DEMO7F3A21"];

struct Fakes {
    adb: PathBuf,
    scrcpy: PathBuf,
}

/// The compiled fakes, or `None` (with a printed note) when `rustc` isn't available.
fn fakes() -> Option<&'static Fakes> {
    static FAKES: OnceLock<Option<Fakes>> = OnceLock::new();
    let found = FAKES.get_or_init(build_fakes).as_ref();
    if found.is_none() {
        eprintln!("note: rustc is not on PATH, so the CLI integration test is skipped");
    }
    found
}

fn build_fakes() -> Option<Fakes> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let works = Command::new(&rustc)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !works {
        return None;
    }
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts").join("demo");
    let out_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fake-tools");
    fs::create_dir_all(&out_dir).expect("create fake-tools folder");
    let build = |source: &str, name: &str| -> PathBuf {
        let src = src_dir.join(source);
        let out = out_dir.join(format!("{name}{EXE}"));
        let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        let up_to_date = matches!((modified(&src), modified(&out)), (Some(s), Some(o)) if o >= s);
        if !up_to_date {
            // Build in a private folder, then move the program into place, so a run that
            // races another one never sees a half-written file.
            let scratch = out_dir.join(format!("build-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&scratch);
            fs::create_dir_all(&scratch).expect("create build folder");
            let built = scratch.join(format!("{name}{EXE}"));
            let status = Command::new(&rustc)
                .arg("-O")
                .arg(&src)
                .arg("-o")
                .arg(&built)
                .status()
                .expect("run rustc");
            assert!(status.success(), "rustc failed for {}", src.display());
            if fs::rename(&built, &out).is_err() {
                assert!(out.is_file(), "could not put {} in place", out.display());
            }
            let _ = fs::remove_dir_all(&scratch);
        }
        out
    };
    Some(Fakes {
        adb: build("fake_adb.rs", "adb"),
        scrcpy: build("fake_scrcpy.rs", "scrcpy"),
    })
}

/// A throwaway user profile for one test, removed when dropped.
struct Profile {
    root: PathBuf,
    adb: PathBuf,
    scrcpy: PathBuf,
    path: String,
}

impl Profile {
    fn new(test: &str) -> Option<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let fakes = fakes()?;
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-profiles").join(format!(
            "{test}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        for dir in ["Local", "Roaming", "home"] {
            fs::create_dir_all(root.join(dir)).expect("create profile folder");
        }
        Some(Self {
            root,
            adb: fakes.adb.clone(),
            scrcpy: fakes.scrcpy.clone(),
            path: system_path(),
        })
    }

    /// The app's data folder inside this profile (created on demand).
    fn data_dir(&self) -> PathBuf {
        let dir = self.root.join("Local").join(adb_mirror::brand::DATA_DIR_NAME);
        fs::create_dir_all(&dir).expect("create data folder");
        dir
    }

    fn write_automations(&self, store: Value) {
        let text = serde_json::to_string_pretty(&store).unwrap();
        fs::write(self.data_dir().join("automations.json"), text).expect("write automations.json");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mirrorpilot"));
        cmd.args(args)
            .current_dir(&self.root)
            .env("LOCALAPPDATA", self.root.join("Local"))
            .env("APPDATA", self.root.join("Roaming"))
            .env("USERPROFILE", self.root.join("home"))
            .env("PATH", &self.path)
            .env("ADB_PATH", &self.adb)
            .env("SCRCPY_PATH", &self.scrcpy)
            .env("MP_DEMO_PHONES", "3")
            .env("MP_DEMO_UNAUTHORIZED", "0")
            .env_remove("MIRRORPILOT_INVOKED_AS")
            .stdin(Stdio::null());
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run mirrorpilot")
    }

    /// Runs with `--json` and returns the exit code and the parsed reply.
    fn run_json(&self, args: &[&str]) -> (i32, Value) {
        let mut all = args.to_vec();
        all.push("--json");
        let out = self.run(&all);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let reply = serde_json::from_str(&stdout).unwrap_or_else(|e| {
            panic!(
                "`{}` did not print JSON ({e}).\nstdout: {stdout}\nstderr: {}",
                all.join(" "),
                String::from_utf8_lossy(&out.stderr)
            )
        });
        (out.status.code().unwrap_or(-1), reply)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Only the operating system's own folder, so no real adb or scrcpy can be found.
fn system_path() -> String {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        format!(r"{root}\System32")
    } else {
        "/usr/bin:/bin".to_string()
    }
}

/// Kills the fake scrcpy processes a test started if they're still running when it ends,
/// so a failed assertion never leaves one behind.
struct KillOnDrop(Vec<u32>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        for &pid in &self.0 {
            if fake_scrcpy_running(pid) {
                let _ = if cfg!(windows) {
                    Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output()
                } else {
                    Command::new("kill").args(["-9", &pid.to_string()]).output()
                };
            }
        }
    }
}

fn fake_scrcpy_running(pid: u32) -> bool {
    if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        Command::new("tasklist")
            .args(["/FI", &filter, "/FI", "IMAGENAME eq scrcpy.exe", "/FO", "CSV", "/NH"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    } else {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

/// Two automations whose names both contain "steps": one the fake adb answers and one
/// with a "Tap text" step that fails (the fake has no screen contents to search).
fn sample_automations() -> Value {
    json!({ "automations": [
        {
            "id": "test-good",
            "name": "Good steps",
            "steps": [
                { "kind": "wait", "ms": 20 },
                { "kind": "press_key", "keycode": "HOME" },
                { "kind": "tap_pos", "nx": 0.5, "ny": 0.5 }
            ]
        },
        {
            "id": "test-bad",
            "name": "Bad steps",
            "steps": [
                { "kind": "wait", "ms": 20 },
                { "kind": "tap_text", "query": "Not on this screen", "exact": false },
                { "kind": "press_key", "keycode": "BACK" }
            ]
        }
    ] })
}

#[test]
fn doctor_finds_the_fake_tools() {
    let Some(p) = Profile::new("doctor-ok") else { return };
    let (code, reply) = p.run_json(&["doctor"]);
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], true, "{reply:#}");
    assert_eq!(reply["doctor"]["adb_found"], true);
    assert_eq!(reply["doctor"]["scrcpy_found"], true);
    assert_eq!(reply["doctor"]["online_devices"], 3);
}

#[test]
fn doctor_fails_when_tools_are_missing() {
    let Some(mut p) = Profile::new("doctor-missing") else { return };
    let empty = p.root.join("empty-path");
    fs::create_dir_all(&empty).unwrap();
    p.adb = p.root.join("no-such-adb.exe");
    p.scrcpy = p.root.join("no-such-scrcpy.exe");
    p.path = empty.display().to_string();
    let (code, reply) = p.run_json(&["doctor"]);
    assert_eq!(code, 1, "{reply:#}");
    assert_eq!(reply["ok"], false, "{reply:#}");
    assert_eq!(reply["doctor"]["adb_found"], false);
    assert_eq!(reply["doctor"]["scrcpy_found"], false);

    let out = p.run(&["doctor"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("MISSING"));
}

#[test]
fn list_shows_the_demo_phones() {
    let Some(p) = Profile::new("list") else { return };
    let (code, reply) = p.run_json(&["list"]);
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], true);
    let serials: Vec<&str> = reply["devices"]
        .as_array()
        .expect("devices array")
        .iter()
        .map(|d| d["serial"].as_str().unwrap())
        .collect();
    assert_eq!(serials, DEMO_SERIALS);
    assert!(reply["devices"].as_array().unwrap().iter().all(|d| d["online"] == true));
}

#[test]
fn broadcast_key_reaches_every_phone() {
    let Some(p) = Profile::new("broadcast") else { return };
    let (code, reply) = p.run_json(&["broadcast", "key", "HOME"]);
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["results"].as_array().unwrap().len(), DEMO_SERIALS.len());
}

#[test]
fn run_with_steps_that_work_is_ok() {
    let Some(p) = Profile::new("run-ok") else { return };
    p.write_automations(sample_automations());
    let (code, reply) = p.run_json(&["run", "Good steps"]);
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], true, "{reply:#}");
    assert_eq!(reply["failed_steps"], 0);
    assert_eq!(reply["report"]["steps_executed"], 3);

    let out = p.run(&["run", "test-good"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Finished 'Good steps' (3 steps executed)."), "{text}");
}

#[test]
fn run_with_a_failed_step_is_not_ok() {
    let Some(p) = Profile::new("run-failed") else { return };
    p.write_automations(sample_automations());
    let (code, reply) = p.run_json(&["run", "Bad steps"]);
    assert_eq!(code, 1, "{reply:#}");
    assert_eq!(reply["ok"], false, "{reply:#}");
    assert_eq!(reply["failed_steps"], 1);
    // The steps after the failed one still ran.
    assert_eq!(reply["report"]["steps_executed"], 3);
    assert_eq!(reply["report"]["completed"], true);

    let out = p.run(&["run", "Bad steps"]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Finished 'Bad steps' with 1 failed step(s)."), "{text}");
    assert!(text.contains("  - Tap 'Not on this screen': "), "{text}");
}

#[test]
fn run_refuses_an_ambiguous_name() {
    let Some(p) = Profile::new("run-ambiguous") else { return };
    p.write_automations(sample_automations());
    let (code, reply) = p.run_json(&["run", "steps"]);
    assert_eq!(code, 1, "{reply:#}");
    assert_eq!(reply["ok"], false);
    let error = reply["error"].as_str().unwrap();
    assert!(error.contains("fits 2 automations"), "{error}");
    assert!(reply.get("report").is_none(), "nothing should run: {reply:#}");
}

#[test]
fn mcp_run_automation_reports_failed_steps_as_an_error() {
    let Some(p) = Profile::new("mcp-run") else { return };
    p.write_automations(sample_automations());
    // A brand-new profile starts with agents paused; this one lets them act.
    fs::write(p.data_dir().join("agent_pause.json"), r#"{ "paused": false }"#).unwrap();

    let call = |id: u32, name: &str| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": "run_automation", "arguments": { "name": name } } })
    };
    let requests = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "clientInfo": { "name": "cli-integration-test" } } }),
        call(2, "Good steps"),
        call(3, "Bad steps"),
    ];
    let mut child = p.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in &requests {
            writeln!(stdin, "{r}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("JSON-RPC reply"))
        .collect();
    assert_eq!(replies.len(), 3, "{replies:#?}");

    let body = |reply: &Value| -> Value {
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let good = &replies[1]["result"];
    assert_eq!(good["isError"], false, "{good:#}");
    assert_eq!(body(&replies[1])["failed_steps"], 0);

    let bad = &replies[2]["result"];
    assert_eq!(bad["isError"], true, "{bad:#}");
    let report = body(&replies[2]);
    assert_eq!(report["failed_steps"], 1);
    assert_eq!(report["automation_name"], "Bad steps");
    assert_eq!(report["logs"].as_array().unwrap().len(), 3);
}

#[test]
fn start_and_stop_a_mirror_with_the_fake_scrcpy() {
    let Some(p) = Profile::new("start-stop") else { return };
    let serial = "DEMO7F3A21";
    let (code, reply) = p.run_json(&["start", serial]);
    let pids: Vec<u32> = reply["results"]
        .as_array()
        .map(|list| list.iter().filter_map(|r| r["pid"].as_u64()).map(|p| p as u32).collect())
        .unwrap_or_default();
    let _cleanup = KillOnDrop(pids.clone());
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], true, "{reply:#}");
    assert_eq!(reply["results"][0]["serial"], serial);
    assert_eq!(reply["results"][0]["started"], true);
    assert_eq!(pids.len(), 1, "{reply:#}");
    let pid = pids[0];
    assert!(fake_scrcpy_running(pid), "fake scrcpy {pid} should be running");

    let (code, status) = p.run_json(&["status"]);
    assert_eq!(code, 0, "{status:#}");
    assert_eq!(status["status"]["sessions"][0]["serial"], serial, "{status:#}");

    let (code, reply) = p.run_json(&["stop", "--all"]);
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["results"][0]["serial"], serial, "{reply:#}");
    assert_eq!(reply["results"][0]["stopped"], true, "{reply:#}");
    assert!(!fake_scrcpy_running(pid), "fake scrcpy {pid} is still running after stop");

    let (_, status) = p.run_json(&["status"]);
    assert_eq!(status["status"]["sessions"].as_array().map(Vec::len), Some(0), "{status:#}");
}

/// The pids of the mirrors a `start --json` reply says are running.
fn started_pids(reply: &Value) -> Vec<u32> {
    reply["results"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|r| r["pid"].as_u64())
                .map(|p| p as u32)
                .collect()
        })
        .unwrap_or_default()
}

/// Runs `mirrorpilot <args> --json` with the fake scrcpy told to fail (`MP_DEMO_SCRCPY_FAIL`).
fn run_failing(p: &Profile, fail: &str, args: &[&str]) -> (i32, Value) {
    let mut all = args.to_vec();
    all.push("--json");
    let out = p
        .command(&all)
        .env("MP_DEMO_SCRCPY_FAIL", fail)
        .output()
        .expect("run mirrorpilot");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let reply = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "no JSON ({e}): {stdout} {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.code().unwrap_or(-1), reply)
}

#[test]
fn a_failed_start_says_why_and_exits_non_zero() {
    let Some(p) = Profile::new("start-fails") else {
        return;
    };
    let serial = "DEMO7F3A21";
    // Off: the H.265 failure is only reported, with the fix to offer.
    fs::write(
        p.data_dir().join("config.json"),
        r#"{ "h265_fallback": false }"#,
    )
    .unwrap();
    let (code, reply) = run_failing(&p, "h265", &["start", serial, "--h265"]);
    let _cleanup = KillOnDrop(started_pids(&reply));
    assert_ne!(code, 0, "{reply:#}");
    assert_eq!(reply["ok"], false, "{reply:#}");
    assert_eq!(reply["error_code"], "h265_unsupported", "{reply:#}");
    let r = &reply["results"][0];
    assert_eq!(
        (r["started"].as_bool(), r["error_code"].as_str()),
        (Some(false), Some("h265_unsupported"))
    );
    assert_eq!(r["fix"], "use_h264");
    assert!(r["message"].as_str().unwrap().contains("H.264"), "{r:#}");
    // The log of that start is kept, with the options MirrorPilot used first.
    let log = fs::read_to_string(r["log_path"].as_str().unwrap()).unwrap();
    assert!(
        log.starts_with("MirrorPilot started scrcpy with:") && log.contains("--video-codec=h265"),
        "{log}"
    );

    let (code, reply) = run_failing(&p, "unauthorized", &["start", serial]);
    assert_ne!(code, 0, "{reply:#}");
    assert_eq!(
        reply["results"][0]["error_code"], "unauthorized",
        "{reply:#}"
    );
    // Two starts so far: both logs are kept.
    let logs = p.data_dir().join("logs");
    assert!(logs.join("DEMO7F3A21.log").is_file() && logs.join("DEMO7F3A21.prev.log").is_file());
}

#[test]
fn a_phone_without_h265_is_switched_to_h264_and_remembered() {
    let Some(p) = Profile::new("h264-fallback") else {
        return;
    };
    let serial = "DEMO7F3A21";
    let (code, reply) = run_failing(&p, &format!("{serial}=h265"), &["start", serial, "--h265"]);
    let mut pids = started_pids(&reply);
    let _cleanup = KillOnDrop(pids.clone());
    assert_eq!(code, 0, "{reply:#}");
    let r = &reply["results"][0];
    assert_eq!(r["started"], true, "{r:#}");
    assert!(
        r["message"].as_str().unwrap().contains("now uses H.264"),
        "{r:#}"
    );
    let cfg: Value =
        serde_json::from_str(&fs::read_to_string(p.data_dir().join("config.json")).unwrap())
            .unwrap();
    assert_eq!(cfg["h264_phones"], json!([serial]), "{cfg:#}");

    // The next start leaves H.265 out for that phone, so it starts at once.
    let (code, reply) = run_failing(
        &p,
        &format!("{serial}=h265"),
        &["start", serial, "--h265", "--force"],
    );
    pids.extend(started_pids(&reply));
    let _cleanup2 = KillOnDrop(pids);
    assert_eq!(code, 0, "{reply:#}");
    let log = fs::read_to_string(reply["results"][0]["log_path"].as_str().unwrap()).unwrap();
    assert!(!log.contains("--video-codec=h265"), "{log}");
    let _ = p.run_json(&["stop", "--all"]);
}

#[test]
fn a_camera_failure_offers_the_phone_screen() {
    let Some(p) = Profile::new("camera-fails") else {
        return;
    };
    let (code, reply) = run_failing(&p, "camera", &["start", "DEMO7F3A21", "--show", "camera"]);
    let _cleanup = KillOnDrop(started_pids(&reply));
    assert_ne!(code, 0, "{reply:#}");
    let r = &reply["results"][0];
    assert_eq!(
        (r["error_code"].as_str(), r["fix"].as_str()),
        (Some("camera_unsupported"), Some("show_screen")),
        "{r:#}"
    );
}

#[test]
fn mcp_start_mirror_failure_has_an_error_code() {
    let Some(p) = Profile::new("mcp-start-fails") else {
        return;
    };
    fs::write(
        p.data_dir().join("agent_pause.json"),
        r#"{ "paused": false }"#,
    )
    .unwrap();
    let requests = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "clientInfo": { "name": "cli-integration-test" } } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "start_mirror", "arguments": { "serial": "DEMO7F3A21", "show": "second_screen" } } }),
    ];
    let mut child = p
        .command(&["mcp"])
        .env("MP_DEMO_SCRCPY_FAIL", "second_screen")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in &requests {
            writeln!(stdin, "{r}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("JSON-RPC reply"))
        .collect();
    let result = &replies[1]["result"];
    assert_eq!(result["isError"], true, "{result:#}");
    let err: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(err["error_code"], "new_display_refused", "{err:#}");
    assert_eq!(err["fix"], "show_screen", "{err:#}");
    assert!(
        err["log_path"]
            .as_str()
            .is_some_and(|l| l.ends_with("DEMO7F3A21.log")),
        "{err:#}"
    );
}

#[test]
fn runs_from_the_cli_and_agents_land_in_the_history() {
    let Some(p) = Profile::new("history") else { return };
    p.write_automations(sample_automations());
    fs::write(p.data_dir().join("agent_pause.json"), r#"{ "paused": false }"#).unwrap();

    let (code, reply) = p.run_json(&["history"]);
    assert_eq!(code, 0, "{reply:#}");
    assert_eq!(reply["runs"].as_array().unwrap().len(), 0);

    assert_eq!(p.run(&["run", "Good steps"]).status.code(), Some(0));
    assert_eq!(p.run(&["run", "Bad steps"]).status.code(), Some(1));

    // An agent runs one and reads the history back.
    let requests = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "clientInfo": { "name": "cli-integration-test" } } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "run_automation", "arguments": { "name": "Good steps" } } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": { "name": "list_runs", "arguments": { "limit": 2 } } }),
    ];
    let mut child = p.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in &requests {
            writeln!(stdin, "{r}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("JSON-RPC reply"))
        .collect();
    let listed: Value =
        serde_json::from_str(replies[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let agent_runs = listed["runs"].as_array().unwrap();
    assert_eq!(agent_runs.len(), 2, "{listed:#}");
    assert_eq!(agent_runs[0]["started_by"], "agent");
    assert_eq!(agent_runs[0]["agent"], "cli-integration-test");
    assert_eq!(agent_runs[1]["started_by"], "cli");

    // A damaged line is skipped, not fatal.
    fs::OpenOptions::new()
        .append(true)
        .open(p.data_dir().join("run-history.jsonl"))
        .unwrap()
        .write_all(b"{\"not finished\n")
        .unwrap();

    let (code, reply) = p.run_json(&["history"]);
    assert_eq!(code, 0, "{reply:#}");
    let runs = reply["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 3, "{reply:#}");
    assert_eq!(reply["damaged_lines_skipped"], 1);
    let bad = &runs[1];
    assert_eq!(bad["automation_name"], "Bad steps");
    assert_eq!(bad["outcome"], "failed");
    assert_eq!(bad["failed_count"], 1);
    let phones = bad["phones"].as_array().unwrap();
    assert_eq!(phones.len(), DEMO_SERIALS.len());
    assert!(phones.iter().all(|ph| ph["outcome"] == "failed" && ph["failed"]["step"] == 2), "{bad:#}");
    assert!(bad["ended_ms"].as_u64().unwrap() >= bad["started_ms"].as_u64().unwrap());

    let (_, failed) = p.run_json(&["history", "--failed"]);
    assert_eq!(failed["runs"].as_array().unwrap().len(), 1);
    let (_, good) = p.run_json(&["history", "--automation", "test-good", "--limit", "1"]);
    assert_eq!(good["runs"].as_array().unwrap().len(), 1);
    assert_eq!(good["runs"][0]["outcome"], "passed");

    let out = p.run(&["history", "--report", bad["id"].as_str().unwrap()]);
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(md.starts_with("# Bad steps — Failed"), "{md}");

    let text = String::from_utf8_lossy(&p.run(&["history"]).stdout).to_string();
    assert!(text.contains("Failed   Bad steps"), "{text}");

    assert_eq!(p.run(&["history", "--clear"]).status.code(), Some(0));
    let (_, empty) = p.run_json(&["history"]);
    assert_eq!(empty["runs"].as_array().unwrap().len(), 0);
}

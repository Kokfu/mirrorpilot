# Performance: measurements, findings and changes

Branch `claude/maturity-performance-1488f7`, base `b0272f5` (v0.8.0 plus the fast "Watch picture" step).
Every number below was measured on this PC (Windows 11 Pro 10.0.26300 x64, about 150% display
scaling) with the commands shown. Where a number is an estimate from reading code, it says so.
The PC was not idle: other sessions were building and running an emulator at the same time, so
CPU numbers vary by about ±1 point between runs. Compare before and after columns measured the same
way, not absolute values.

## How it was measured

| What | Tool | Conditions |
| :--- | :--- | :--- |
| Idle CPU, memory, threads, adb processes per second | `scripts/bench/Measure-Idle.ps1` | GUI with 0, 1 or 3 made-up phones (fake `adb.exe`/`scrcpy.exe` from `scripts/demo`, which log every call through `MP_ADB_LOG`), throwaway profile, 5 s warm-up, 30 s window, visible and minimized, 2 runs each |
| CLI and MCP latency and adb processes per command | `scripts/bench/Measure-Cli.ps1` | 3 made-up phones, throwaway profile, median of 5 after 1 warm-up; the MCP server is one process taking calls one after another |
| GUI start to responsive window, CLI `--version` | `scripts/Measure-Desktop.ps1` | as for the README's Performance section |
| Group Control socket round trip | a small timing program (not in the repo) | emulator `emulator-5554` only, `monkey --port` on a separate phone port, 200 `getvar build.model` round trips per variant (no taps) |
| Program sizes | `cargo build --release`, file sizes in bytes | |

A fake adb answers in microseconds, so its timings show the PC side only: how many processes
MirrorPilot starts and what it does around them. On a real phone each `adb shell` call adds about
30–300 ms (USB vs Wi-Fi), so the process counts matter more than the milliseconds.

## Baseline (before any change)

### Desktop app at idle (`Measure-Idle.ps1`, 2 runs each)

| Phones | Window | CPU (% of one core) | Private memory | adb processes per second |
| :-: | :-: | :-: | :-: | :-: |
| 0 | visible | 8.8 / 9.9 | 46.7 MiB | 0.50 (`adb devices -l` every 2 s) |
| 0 | minimized | 6.5 / 9.0 | 53.2–54.0 MiB | 0.50 |
| 1 | visible | 1.0 / 1.2 | 45.7–46.1 MiB | 0.47–0.50 (+ `dumpsys battery` every ~16 s) |
| 1 | minimized | 0.8 / 1.8 | 52.6–54.6 MiB | 0.47 |
| 3 | visible | 1.4 / 1.5 | 46.7–47.8 MiB | 0.57–0.63 |
| 3 | minimized | 0.9 / 1.3 | 53.7–56.9 MiB | 0.50–0.57 |

### CLI and MCP (`Measure-Cli.ps1`, 3 fake phones)

| Command | Median | adb processes |
| :--- | :-: | :-: |
| `mirrorpilot --version` | 34 ms | 0 |
| `mirrorpilot list --json` | 197 ms | 10 (1 `devices` + 3 per phone: `getprop`, `wm size`, `dumpsys battery`) |
| `mirrorpilot status --json` | 207 ms | 10 |
| `mirrorpilot broadcast tap 0.5 0.5` | 275 ms | 13 (the 3 taps need only 3 `wm size` + 3 `input`) |
| `mirrorpilot current-app` | 302 ms | 13 |
| MCP `list_devices`, first call / later calls | 166 ms / 33 ms | 10 / 1 |
| MCP `tap_position`, all phones | 79 ms | 4, then 3 more every 15 s (battery cache expires) |
| MCP `tap_position`, one serial | 32 ms | 1 |

### Program sizes (`cargo build --release`, opt-level "s", thin LTO, stripped)

| Program | Bytes |
| :--- | --: |
| `mirrorpilot-gui.exe` | 4,006,912 |
| `mirrorpilot.exe` | 1,817,600 |
| `adb-mirror.exe` (launcher) | 403,968 |
| `adb-mirror-gui.exe` (launcher) | 391,680 |
| Total | 6,620,160 (6.31 MiB) |

### Group Control socket round trip (emulator, 2 rounds of 200 each)

| Write | Nagle on | `set_nodelay(true)` |
| :--- | :-: | :-: |
| `writeln!(stream, "{cmd}")` (current code) | median 0.92 / 0.68 ms, mean 1.65 / 0.81 ms | 0.78 / 0.52 ms |
| one `write_all("cmd\n")` | median 0.53 / 0.52 ms, mean 0.67 / 0.63 ms | 0.62 / 0.50 ms |

The scan suspected a 40–200 ms Nagle stall per command; measured on Windows loopback it is only
0.2–0.4 ms. A swipe sends 7–15 commands, so the gain is a few milliseconds per swipe.

## Findings

Status: **done (X)** (made by build agent X or the lead, reviewed, merged into this branch and re-measured),
**proposed** (not done; reason given), **rejected** (measured or reasoned not worth it).

| # | Area | Cost and where it comes from | Change | Expected gain | Status |
| :-: | :--- | :--- | :--- | :--- | :--- |
| P1 | GUI idle, no phone | 20 fps redraw forever while no phone is connected, even minimized: the "Looking for phones…" ring `src/bin/mirrorpilot-gui/devices.rs:395` and the first-run "Waiting for your phone…" ring `onboarding.rs:447` call `request_repaint_after(50 ms)` every frame | Animate only while the window is focused and not minimized; otherwise fall back to the normal heartbeat | 0-phone idle CPU 7–10% → about 1% when the window is in the background or minimized | done (A) |
| P2 | GUI idle | Repaint after every worker message (`main.rs:624`), including each 2 s refresh, even when nothing changed | Repaint only when the device list or another shown value changed | small (≈0.1–0.3 points of CPU with phones) | done (A) |
| P3 | GUI responsiveness | `WorkerCmd::Refresh` is sent every 2 s (`main.rs:1098-1102`) whether or not the last one finished; the single worker thread queues them without limit, and Start/Stop/unlock commands wait behind them (a hung Wi-Fi phone makes the queue grow) | Keep at most one refresh queued (a shared "refresh pending" flag) | no idle change; button commands no longer wait behind a backlog | done (A) |
| P4 | GUI UI thread | Every 2 s the UI thread reads the agent pause file, the permissions file, the clients folder and up to 64 KB of activity JSONL (`main.rs:1100-1101`, `agents_page.rs:66-72`, `agents.rs:183`) | Skip re-reading files whose size and modified time did not change | fewer file reads per 2 s; small CPU gain | partly done (A): only the activity log is skipped when unchanged; the pause and permissions files are a few dozen bytes, so checking them costs as much as reading them |
| P5 | Automation editor | Every keystroke in a text field and every frame of a number drag saves all automations: serialise, read and parse the current file, up to 3 atomic writes (`automations.rs:731` → `automation.rs:383-410`) | Save when the edit ends (focus lost, drag stopped) or shortly after the last change, and on exit | from 3 file writes per keystroke to 3 per finished edit | done (A) |
| P6 | Agents page | `cli_path()` + `exists()` every frame (`agents_page.rs:364, 428`) | Work them out on refresh | negligible CPU; fewer file system calls | done (A) |
| P7 | adb path lookup | `find_adb()` (`src/lib.rs:1041`) and `find_scrcpy()` scan `PATH` and the WinGet folder on every call: twice per GUI refresh, once per broadcast, per screen-size lookup, per monkey connect | Remember the found path and re-check it with `is_file()`; search again only when it is gone | fewer file system calls per refresh and per command | done (B) |
| P8 | App data folder | `app_data_dir()` (`lib.rs:311`) runs `create_dir_all` on every call, several times per MCP call and per refresh | Create once per process | small | done (B) |
| P9 | Broadcast taps and swipes (CLI, MCP, automations) | `query_screen_size` (`lib.rs:1346`) goes through `query_device_props`, which also runs `getprop` and `dumpsys battery`; it is called one phone at a time before every broadcast tap/swipe (`lib.rs:2154, 2174`) and unlock (`lib.rs:2590`) | Use the cached size; when missing, run only `wm size`; look up phones in parallel | CLI `broadcast tap`, 3 phones: 13 → 7 adb processes; on real phones about 3 serial `adb shell` calls (≈0.1–1 s) less per command | done (B) |
| P10 | GUI refresh | `list_devices` starts a thread per online phone every 2 s even when its cached values are fresh (`lib.rs:1457`) | Only start threads for phones that need a query | 0.5 thread starts per second per phone | done (B) |
| P11 | Screen size never cached | `parse_wm_size` (`lib.rs:1249-1252`) returns `None` at the first line without an `x` (the `?` inside the loop), so on such output `wm size` is re-run every 2 s and Group Control falls back to 1080×2340 | `continue` to the next line instead | correct size; one `wm size` per phone instead of one every 2 s on affected phones | done (B) |
| P12 | MCP tools without a serial | `online_in_scope` (`mcp.rs:48`) runs the full `list_devices()` (sessions file, config with DPAPI, per-phone props, battery every 15 s) just to pick serials | A light helper that only parses `adb devices` | MCP `tap_position` (all phones): 4 adb processes per call, no extra battery bursts | done (B); the CLI's `resolve_target_serials` uses the same helper |
| P13 | Picture matching | `imagematch::find` rebuilds the integral image of the work-size screen for each of the 5 candidates (`imagematch.rs:303`), about 15 MB of zeroed memory per call; the cross term is summed in `i64` per pixel (`:209-218`); `resize` reads every pixel through a bounds-checked `at()` and recomputes x spans per pixel (`:75-79`) | Build the integral once; sum rows in `u32`; precompute spans and read row slices. All bit-identical (exact integer maths) | estimated 2–5× faster `find` (10–20 ms → a few ms per look on a 1080×2400 screen) | done (D) |
| P14 | Fast "Watch picture" | The template is shrunk again and its stats recomputed on every look (`fastwatch.rs:96`); a new gray buffer and crop buffer per look (`:185, :420`) | Cache the shrunk template per screen size; reuse buffers | less CPU per look; more looks per second | done (D) |
| P15 | Group Control socket | `writeln!` on the raw `TcpStream` sends a command and its newline as separate writes (`sync.rs:968`); same on the `adb shell` pipe (`sync.rs:832`) | One `write_all` per command | 0.2–0.4 ms per command (measured above) | done |
| P16 | Program size | thin LTO | `lto = "fat"` | measured on the base code: 6,620,160 → 6,042,624 bytes (−8.7%); GUI −11% | done |
| P17 | Group Control, first event | The first tap to each follower waits for `monkey --port` to start (`sync.rs:886-927`, about 0.5–2.5 s) | Start the follower connections when Group Control is turned on | first tap ~1–2 s sooner | proposed: changes when monkey starts on phones, and the main checkout's uncommitted hijack-detection work rewrites `try_connect`; better done after that lands |
| P18 | Tap picture screenshots | `screencap -p` (PNG made on the phone, 0.5–1 s, then decoded on the PC) for every try (`lib.rs:2014`, `automation.rs:561`) | Raw `screencap` over USB (same pixels, no PNG) | measured 2026-12-12 (median of 6, screenshots only): Oppo A76 on USB, 720×1612: PNG 0.89 s, raw 0.62 s; Xiaomi 11T on Wi-Fi, 1080×2400: PNG 1.42 s, raw 6.4 s (up to 18 s); emulator about even | done on `claude/maturity-integration`: raw over USB, PNG over Wi-Fi and on the emulator (`ShotFormat`), PNG from then on for a phone whose raw screenshot can't be read. Also fixes Watch picture's adb fallback, which used raw on every connection |
| P19 | `start_all` | 180 ms check per phone, one after another, plus 1.2 s (`lib.rs:1718, 1777`) | One shared wait | 20 phones: 4–6 s → about 1.5 s | proposed: `start_mirror` is rewritten by the main checkout's uncommitted work |
| P20 | MCP screenshot | `capture_screenshot` writes the PNG, then the MCP tool reads the file back to base64 it (`mcp.rs:429`) | Use the bytes already in memory | one file read per screenshot | proposed: the main checkout's uncommitted screenshot-path-limit work changes this code |
| P21 | Release profile | `panic = "abort"` would shrink the programs | none | — | rejected: a panic in a worker thread would then close the whole app instead of that thread |

## Changes on this branch

| Commit(s) | Items | Made by | Reviewed for |
| :--- | :--- | :--- | :--- |
| `4bce57d` | `scripts/bench/Measure-Idle.ps1`, `Measure-Cli.ps1`; `MP_ADB_LOG` in `scripts/demo/fake_adb.rs` | lead | — |
| `12b713c` | P15 one write per monkey/shell command (`src/sync.rs`) | lead | outside the main checkout's uncommitted `try_connect` hunks |
| `50baff6`…`2604d41` (7) | P7–P12 (`src/lib.rs`, `src/mcp.rs`, one function in `src/bin/mirrorpilot.rs`) | build agent B | online-phone rule identical to `list_devices` (state `device`, same skipped lines); cached paths re-checked with `is_file()`, `ADB_PATH`/`SCRCPY_PATH` still read every call; result order unchanged; same stdout as before for `list`, `status`, `broadcast` tap/swipe/key/unlock, `current-app` with 0, 3 and 4 phones |
| `dce42a2`…`b81c56b` (4) | P13–P14 (`src/imagematch.rs`, `src/fastwatch.rs`) | build agent D | a test pins position and score bits of 24 cases recorded from the original code; the SSE2 cross term's bounds asserts and 32-bit lane bound checked by hand; integer integral images give the same f64 values as before; window-copy path run on the emulator's mirror window (30/30 looks from the window, same spot found) |
| `8aa2f00`…`2c72eb8` (4) | P1–P6 (`src/bin/mirrorpilot-gui/`) | build agent A | heartbeat kept, so the 2 s poll still runs; every save path clears the "unsaved" mark; edits flushed before runs, on switching automation, in `save()` and `on_exit()` |
| `6990615` | review fixes: the refresh comparison keeps a hash, not a text copy that included the decrypted device notes; activity file path comes from `agents::activity_file()` instead of a copied file name | lead | — |
| `848bec8` | P16 `lto = "fat"` in `Cargo.toml` | lead | no CI override of the profile; start-up and idle memory measured equal or better |

`cargo build --release`, `cargo test` (60 + 4 tests, 6 ignored phone/benchmark tests) and
`cargo clippy --all-targets` pass with no warnings on the final branch.

### Behavior differences (all small, all deliberate)

- While the window is unfocused or minimized, the "waiting for a phone" rings update about every
  0.6 s instead of smoothly. With 0 phones in that state the device poll runs about every 2.4 s
  instead of 2.0 s (it rides on the 600 ms heartbeat), so a newly plugged phone can appear about
  0.4 s later.
- A refresh that reports nothing new is handled on the next frame (at most 0.6 s later) instead of
  waking the window at once.
- The automation editor saves when a field loses focus or 0.5 s after the last change, not on every
  keystroke. If the process is killed (not closed) within that 0.5 s, the last edit is lost.
  `automations.backup.json` now holds the version from before the edit.
- A found adb/scrcpy is kept while that file still exists. If `PATH` changes while the app runs to
  put a different adb first, the old one stays in use until it disappears (`ADB_PATH` and
  `SCRCPY_PATH` are still honoured on every call).
- If the data folder is deleted while the app runs, `app_data_dir()` no longer recreates it (files
  are still written, because `atomic_write` creates the parent folder).
- Broadcast taps, swipes and unlock no longer refresh the battery and Android-version cache as a side
  effect; the GUI's 2 s refresh still does.
- When no serial is given, the CLI and MCP pick phones from `adb devices` alone. That path no longer
  reads the config and sessions files, so it no longer reports an unreadable config file in its own
  reply (the next command that loads the config still does) and no longer prunes dead mirror
  sessions.

## Final before/after

Base `b0272f5` (thin LTO) against this branch (fat LTO), alternated in every comparison on the same
PC. Raw numbers: [`docs/benchmarks/2026-12-12-performance-branch.json`](../benchmarks/2026-12-12-performance-branch.json).

| Metric | Before | After | Change |
| :--- | :-: | :-: | :-: |
| GUI idle CPU, 0 phones, minimized (2 runs) | 4.8 / 4.4% of one core | 0.47 / 0.52% | about −89% |
| GUI idle CPU, 0 phones, window focused | 8.0 / 6.2% | 8.7 / 8.4% | unchanged: the ring animates by design |
| GUI idle CPU, 1 phone / 3 phones, focused | 0.9–0.94% / 0.94–1.04% | 0.83–0.99% / 0.78% | within noise / slightly lower |
| GUI idle private memory, 3 phones | 45.7–46.4 MiB | 45.3–45.6 MiB | −0.6 MiB |
| GUI adb processes per second, 0 / 3 phones | 0.50 / 0.60 | 0.50 (0.40 minimized) / 0.60–0.63 | unchanged |
| GUI start to responsive window (3 rounds) | 264 / 279 / 281 ms | 275 / 285 / 250 ms | within noise |
| GUI idle private memory after start | 42.2–42.6 MiB | 41.7–41.9 MiB | −0.6 MiB |
| CLI `--version` | 29.2 / 28.7 / 29.5 ms | 27.5 / 28.6 / 27.1 ms | about −5% |
| CLI `broadcast tap`, 3 fake phones | 273 / 235 ms, 13 adb processes | 198 / 151 ms, 7 adb processes | −30–35%, −6 processes |
| CLI `current-app`, 3 fake phones | 329 / 242 ms, 13 adb processes | 161 / 129 ms, 4 adb processes | about −50%, −9 processes |
| CLI `list` / `status`, 3 fake phones | 10 adb processes | 10 adb processes | unchanged (they need every property) |
| MCP `tap_position`, all phones, after the 15 s battery cache expires | 7 adb processes | 4 adb processes | −3 serial `dumpsys battery` calls |
| Picture match `find`, 1080×2400 screen, 100×100 picture | 12.8–13.2 ms | 3.0–3.6 ms | about 4× faster |
| Picture match `find`, 720×1600, 80×80 | 12.8–13.8 ms | 2.6–2.9 ms | about 4.7× faster |
| Picture match `find`, 1080×2400, 30×20 picture | 49–51 ms | 9.2–10.3 ms | about 5× faster |
| Watch picture (fast) on the emulator's mirror window: match per look | 15 ms | 3–6 ms | window copy unchanged at 16 ms |
| Automation editor, typing a 10-letter name | 10 saves (20 file writes, 10 reads) | 1 save (2 writes) | −90% (worked out from the code) |
| Group Control socket round trip (emulator) | median 0.92 / 0.68 ms | 0.53 / 0.52 ms | −0.2 to −0.4 ms per command |
| Programs on disk (4 files) | 6,620,160 bytes (6.31 MiB) | 6,091,264 bytes (5.81 MiB) | −8.0% |

With fake phones, a CLI command's time is mostly MirrorPilot's own work and process start-up. On real
phones, each adb process saved is one `adb shell` round trip of about 30–300 ms, and the screen-size
lookups that remain now run in parallel instead of one phone after another.

## Left for later, and why

- **P17** (start Group Control connections early), **P19** (`start_all` waits), **P20** (MCP
  screenshot re-read): the code they change is rewritten by the main checkout's uncommitted work
  (monkey hijack detection, `start_mirror`, screenshot path limits). They are best done after that
  work is committed.
- **P18** (raw screenshots for Tap picture): the right choice depends on USB or Wi-Fi and needs
  real-phone checks, which this work must not do.
- **Picture matching:** shrinking the screen (about 1 ms of the 3 ms left) is still plain scalar code.
- **GUI heartbeat:** the 600 ms heartbeat still wakes the window when nothing changes (about 0.8% of
  one core with phones). Removing it means moving the 2 s device poll out of `update()`, a larger
  change than this round allowed.
- **Release zip size and CI-built program sizes** were not re-measured: the README's figures describe
  the published v0.8.0 release and stay true for it. Measure again from the next CI build.
- **CHANGELOG:** not edited, because the main checkout has uncommitted edits in the same Unreleased
  section. Add one line when merging: "Faster picture matching (about 4×), less CPU while waiting for
  a phone, fewer adb calls per broadcast, 8% smaller programs."

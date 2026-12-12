# Features maturity backlog

Owner: the Features lead session (branch `claude/maturity-features-d3ab17`, base `b0272f5`).
Scanned 2026-12-12. Security and Performance have their own backlogs on their own branches.

**Value**: H = users hit it often or it breaks trust, M = noticeable, L = nice to have.
**Size**: S = under a day, M = one to three days, L = more.
**Status**: `todo`, `building` (a build session has it), `done` (merged into this branch and checked), `ask` (waits for the user's pick: large, new UI area, new dependency or data format change), `handed over` (belongs to another lead), `won't` (with the reason).

Things that are already in the main checkout's uncommitted work (monkey hijack detection, screenshot path limits, encrypted Unlock PINs, leaving out camera / second screen / audio on old Android) are **not** in this list and nobody here touches those hunks.

## Go-ahead items (step-4 leftovers and small, clear gaps)

Grouped into four builds that touch different code.

### Build A: scrcpy versions and `doctor`

| # | Item | Value | Size | Files | Status |
|---|---|---|---|---|---|
| A1 | Camera needs scrcpy **2.2**, not 2.0 (`SCRCPY_FOR_CAMERA`); on 2.0/2.1 the flag is passed and scrcpy fails. Docs say "2.0+" in README and GUIDE. | H | S | `src/lib.rs`, `README.md`, `GUIDE.md` | done |
| A2 | Version-gate the flags that are always passed: `--no-audio` and `--video-bit-rate` (2.0), `--keyboard=uhid` (2.4). Today scrcpy 1.x fails on every Wi-Fi mirror. | H | S | `src/lib.rs` (`start_mirror` flag block) | done |
| A3 | WinGet search picks the first scrcpy folder it finds, not the newest version. | M | S | `src/lib.rs` (WinGet lookup) | done |
| A4 | `doctor`: warn when scrcpy is older than the oldest version that mirrors cleanly; report the adb server/client mismatch and multiple adb copies when cheap to detect; report set-aside (`.unreadable-*`) files; say whether the data folder is writable. | M | S–M | `src/lib.rs` (`run_doctor`, `DoctorReport`, new fields only) | done |
| A5 | `mirrorpilot doctor` exits 1 when adb or scrcpy is missing (the JSON already says `"ok": false`). | M | S | `src/bin/mirrorpilot.rs` (Doctor arm) | done |
| A6 | Settings shows the adb and scrcpy **versions**, not just Found/Missing, and the version each switch needs next to too-old ones. | M | S | `src/bin/mirrorpilot-gui/pages.rs` | done |
| A7 | Old name: "Restart ADB Mirror" in the install command, "ADB Mirror" in the MCP `get_status` description and the screenshots-folder text. | L | S | `src/lib.rs`, `src/mcp.rs` (description string only), `pages.rs`, GUI `automations.rs` | done |

### Build B: camera / second screen / H.265 from the CLI and MCP

| # | Item | Value | Size | Files | Status |
|---|---|---|---|---|---|
| B1 | `mirrorpilot start` gets `--show screen\|second-screen\|camera`, `--h265`/`--no-h265`, `--lock-on-close`. Today only the GUI sets them, and CLI starts silently use whatever the GUI saved. | H | S | `src/bin/mirrorpilot.rs` (Start args/arm) | done |
| B2 | MCP `start_mirror` gets optional `show` (`screen`, `second_screen`, `camera`) and `h265`. **`show` defaults to the phone screen**, so an agent never gets a camera or second-screen window it didn't ask for (today it inherits the GUI's choice); H.265 and lock-on-close still follow Settings unless given. | H | S | `src/mcp.rs` (start_mirror schema + arm) | done |
| B3 | Camera facing (`--camera-facing=front\|back`) and second-screen size (`--new-display=WxH`) as options on the CLI and MCP and in Settings. | M | S–M | `src/lib.rs` (`MirrorOptions`, `optional_feature_args`), CLI, MCP, `pages.rs` | done |

### Build C: automations polish

| # | Item | Value | Size | Files | Status |
|---|---|---|---|---|---|
| C1 | GUI run toast says "Finished with N failed steps" (and shows as an error) when steps failed; today it is always a green "Completed". | H | S | GUI `main.rs` (AutomationFinished arm) | done |
| C2 | `run <name>` and MCP `run_automation`: exact id, then exact name (case-insensitive), then a **unique** partial match; refuse with the candidates when several match. Today the first partial match runs. | H | S | `src/automation.rs` (new `find_automation`), `src/bin/mirrorpilot.rs` (Run arm), `src/mcp.rs` (run_automation lookup) | done |
| C3 | Tap picture honours **Stop** (it can block up to 120 s today). | M | S | `src/automation.rs` (TapImage arm only) | done |
| C4 | "Skip if not seen" tooltip claims the run stops otherwise; it doesn't. Fix the text. | M | S | GUI `automations.rs` | done |
| C5 | Cut out: warn before saving over an existing picture name (other steps may use it). | M | S | GUI `pictures.rs`, `src/imagematch.rs` (exists helper) | done |
| C6 | Editor validation: a Tap/Watch picture step with no picture, empty text queries, empty automation name get an inline warning; Run is refused with a clear message. | M | S | GUI `automations.rs` | done |
| C7 | Confirm before deleting an automation; **Duplicate step** button; edit the (already stored) description. | M | S | GUI `automations.rs` | done |
| C8 | Import from a `.json` file (file picker) as well as the paste box. | L | S | GUI `automations.rs` | done |
| C9 | Document **Watch picture (fast)** in README step list and GUIDE (only Tap picture is documented). | M | S | `README.md`, `GUIDE.md` | done |

### Build D: game keys, previews and silent failures

| # | Item | Value | Size | Files | Status |
|---|---|---|---|---|---|
| D1 | Game keys and Group Control map clicks over the whole window, ignoring black bars, so taps land off-target when the window shape differs from the phone. Use the content rectangle (as Watch picture does). | H | S | `src/sync.rs` (`client_norm_coords` only), maybe `src/fastwatch.rs` (share `content_rect`) | done |
| D2 | Clicking a phone-card preview opens (or brings forward) that phone's mirror. | M | S | GUI `devices.rs` | done |
| D3 | Preview: no play icon drawn over the picture; a black preview (locked or protected screen) says so. | L | S | GUI `devices.rs` | done |
| D4 | GUI settings save failures show an error toast instead of being dropped (`let _ = save_config`). | H | S | GUI `main.rs` (`persist_options`) | done |
| D5 | APK install / file push toasts say why a phone failed (map common `INSTALL_FAILED_*` to plain words). | M | S–M | GUI `main.rs` (install/push events), `src/lib.rs` (install message helper) | done |

## Ask first (large, new UI area, new dependency or data format change)

Ordered by value for the launch.

| # | Item | Value | Size | Files | Status |
|---|---|---|---|---|---|
| X1 | **Run exit code and `ok` when steps fail**: `mirrorpilot run` exits 0 and says `"ok": true` when steps failed (`completed` only means "not cancelled"). Fix: add `failed_steps`, set `ok` false and exit 1. Changes behaviour scripts may rely on. | H | S | `src/bin/mirrorpilot.rs`, `src/automation.rs` (`RunReport`), MCP reply | done |
| X2 | **Crash reports and an app log**: panic hook writing `logs\crash-<time>.txt`, a notice on next start; a small rotating `logs\app.log` for GUI errors; Settings › **Diagnostics** with *Copy report* and *Open logs*. Today a worker-thread panic makes every button silently do nothing. | H | M | GUI `main.rs`, `pages.rs`, `src/lib.rs` | done |
| X3 | **Game keys, more kinds**: swipe/drag keys, a WASD direction pad, turbo (repeat while held). Closes the "Games" row in COMPARISON. Adds fields to `keymaps.json`. Multi-touch (move + fire together) needs scrcpy's own input or a different injector: L on its own. | H (games) | L | `src/keymap.rs`, `src/sync.rs`, `pages.rs` | done |
| X4 | **Game keys editor on a screenshot**: place and drag points on a real phone screenshot instead of a blank outline. | M | M | `pages.rs`, new GUI file | done |
| X5 | **Conditions in automations**: "If picture shown → run these steps", "Wait until picture is gone". Changes `automations.json` (0.7/0.8 can't read it). Closes part of the "Automation editors" row. | H | L | `src/automation.rs`, GUI `automations.rs` | done |
| X6 | **Pictures manager**: preview, rename, delete, "used by" list; CLI/MCP `pictures` listing; automation export includes its pictures. | M | M | GUI new file, `src/imagematch.rs`, CLI, MCP | done (`docs/maturity/pictures-manager.md`) |
| X7 | **Backup and restore everything**: one file with settings, automations, pictures, key sets and agent permissions (PINs stay bound to this Windows account; restore warns). Needs a zip dependency or a folder format. | M | M | `src/lib.rs`, `src/brand.rs`, `pages.rs`, CLI | done |
| X8 | **Update check**: "a newer MirrorPilot / scrcpy is available". Needs a network call (GitHub API or `winget upgrade`); conflicts with "no telemetry" unless opt-in. | M | M | new module, `pages.rs` | done |
| X9 | **Second screen for the rest of the app**: screenshots, Tap picture, previews, Group Control and Launch app act on the main display only (`input`/`screencap` without a display id). GUIDE promises "Launch apps on it". Until then, change the GUIDE text. | M | L | `src/lib.rs`, `src/sync.rs`, `src/automation.rs` | done on `claude/feature-second-screen-0fb262` (see [second-screen.md](second-screen.md)) |
| X10 | **Automation editor, bigger**: undo/redo, turn a step off without deleting it (new `enabled` field), run one step / run from here, drag to reorder. | M | M | GUI `automations.rs`, `src/automation.rs` | done (see `editor.md`) |
| X11 | **Parity**: Wi-Fi connect/pair and stop-app/clear-app for MCP (security-sensitive), recording switch in the GUI, picture capture from the CLI. | M | M | `src/mcp.rs`, GUI, CLI | not picked: after launch |
| X12 | **Clear mirror failures**: when H.265 or the camera can't start, say why (read the scrcpy log) and offer H.264 instead of reconnecting three times. Keep scrcpy logs from the last two starts. | M | M | `src/lib.rs` (`start_mirror` error path), GUI `main.rs` | done ([mirror-failures.md](mirror-failures.md)) |
| X13 | **Picture matching, more robust**: per-step match strictness (new field), a few scales, optional colour check, search region. | M | M | `src/imagematch.rs`, `src/automation.rs`, GUI | done |
| X14 | **Integration tests with the fake adb/scrcpy** for the CLI (`start`, `run`, `broadcast`, exit codes). | M | M | `tests/`, `Cargo.toml` (test-only), `scripts/demo/fake_adb.rs` | done |
| X15 | **All phones in one window**: dock every mirror into one MirrorPilot window (Win32 `SetParent`, scrcpy's own video and input), pop out / put back. | H | L | `src/gridview.rs`, GUI | done ([grid-view.md](grid-view.md)) |
| X16 | **Automation run history**: every run recorded (app, schedule, CLI, agents), History view, `mirrorpilot history`, MCP `list_runs`. | M | M | `src/history.rs`, GUI `history.rs` | done ([run-history.md](run-history.md)) |
| X17 | **Ask me first for AI agents**: gated MCP actions wait for Allow / Deny / Allow for 5 minutes in the app; `DENIED_BY_HUMAN`, `APPROVAL_TIMEOUT`, `APPROVAL_UNAVAILABLE`. | H | M | `src/agents.rs`, `src/mcp.rs`, GUI `agents_page.rs` | done ([agent-approvals.md](agent-approvals.md)) |

## Handed to the other leads

| Item | Lead | Why |
|---|---|---|
| MCP pause/permission/scope gates have no tests (`call_tool`, `extract_serials`, `resolve_single_serial`); `broadcast_open_url` shell quoting has no test; monkey `type_text` newline handling. | Security | Trust boundary |
| Live previews take a full-resolution PNG screenshot for an 80×144 thumbnail; mirrored phones could reuse the window grab. Watch picture's adb fallback loops with no pause (≈10 MB per raw frame over Wi-Fi). | Performance | Cost, not features |
| MCP `run_automation` blocks the stdio loop and can't be cancelled. | Security / Performance | Agent control |

## Won't do now

| Item | Why |
|---|---|
| Mac / Linux | Whole-product port. |
| Phones inside one window (Escrcpy style) | Replaces scrcpy's windows; a different product. |
| Every scrcpy option | `--extra` covers it; the common ones get switches. |
| Version cache refresh while running (scrcpy upgraded mid-session) | Rare; a restart fixes it. |

## Where it stands (2026-12-12)

All go-ahead items (A1–D5) and every item picked for the launch (X1, X2, X3, X4, X5, X7, X8, X13, X14) are merged into `claude/maturity-features-d3ab17`. `cargo build`, `cargo test` (136 library tests, 9 CLI integration tests on the demo fakes) and `cargo clippy --all-targets` pass. Emulator-only tests for conditions (X5) and game-key touches (X3) passed on `emulator-5554`.

**Not yet checked in the running app** (needs the user's OK for desktop control, or a look by the user): Settings (tool versions, Camera / Second screen size, Backup, Updates, Diagnostics), the crash notice, Automations (If/Else indentation, Match menu, Duplicate, delete confirm, import from file, red notes), Cut out (replace question, colour picture + cut spot), Group Control key editor on a screenshot, phone-card preview click.

**Merging with the main checkout's uncommitted work**: it applies cleanly to `CHANGELOG.md`, `src/mcp.rs`, `src/sync.rs`, the CLI and GUI `automations.rs`; it conflicts (neighbouring lines) in `src/automation.rs` (new step arms after `Screenshot`, `readable_by_07`), `src/lib.rs` (new `MirrorOptions` fields and the block after `optional_feature_args`) and GUI `main.rs` (`MirrorApp::new`: key sets now load right after automations).

## Seven new features merged (2026-12-12)

X6, X9, X10, X12 and X15–X17 were built in parallel sessions, one branch each, and merged into `claude/features-merge` (cut from `claude/maturity-integration` at `c521ac4`). After the merge: `cargo clippy --all-targets` is clean and `cargo test` passes (242 library tests, CLI integration tests on the demo fakes). Checked together on `emulator-5554` through the CLI and MCP, on an adb server port that saw only the emulator: the H.265 → H.264 fallback (which needed a pause before the second try, now added), a second screen (an app opened there, its UI tree and screenshot), a turned-off step being skipped, run history from the CLI and an agent, `list_pictures`, 22 MCP tools, and `APPROVAL_UNAVAILABLE` from Ask me first with the app closed. Release programs: 6,996,480 → 7,618,560 bytes (+8.9 %). The GUI parts were checked by each feature's own session, not again after the merge.

## Refresh before launch

- **Screenshots**: Settings (tool versions, Camera / Second screen size, Backup, Updates, Diagnostics), Automations (an If / Else block, the Match menu, red notes), Group Control (key editor on a screenshot with a pad and a swipe), Devices (preview). Use `scripts/demo/Start-DemoGui.ps1` + `Save-WindowShot.ps1`.
- **Demo**: the fake `scrcpy --version` reports 3.3.1; fine for every gate. The demo could seed one automation with an If block and a key set with a pad so the screenshots show them.
- **README feature rows**: already updated by the builds (Watch picture, conditions, game key kinds, backup, update check, CLI `start --show`, MCP `start_mirror` arguments, `run` / `doctor` exit codes). Re-read once as a whole before launch.
- **COMPARISON.md / README comparison**: "Games" now says tap, hold, swipe, pad, turbo with one finger; "Automation editors" mentions If / Else per phone. The "Camera / virtual display" row can add "also from the CLI and MCP". Recheck competitor facts and star counts on launch day.
- **CHANGELOG**: the Unreleased section is long; consider grouping it under a few headline features for the release notes.

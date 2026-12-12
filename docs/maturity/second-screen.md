# Second screen for the rest of the app (X9)

Branch `claude/feature-second-screen-0fb262`, cut from `claude/maturity-integration`.

With **Show: Second screen** (scrcpy 3.0+, `--new-display`) a phone's mirror window shows a
new virtual display. Before this change every MirrorPilot action still went to the phone's
own screen (display 0), because `input`, `screencap`, `uiautomator dump`, `am start` and
`monkey` were run without a display. Now they go to the screen the mirror shows.

## Design

All of it goes through `src/display.rs`; the other files call a few helpers.

- **Learning the display number.** scrcpy's server logs
  `[server] INFO: New display: 720x1280/256 (id=3)` about a second after it starts. The
  mirror's log file already exists (`logs\<serial>.log`), so `start_mirror` only records
  `second_screen: true` in `sessions.json` when it passed `--new-display` (also through
  **Extra scrcpy options**). The log is read the first time something needs the number,
  then kept per (serial, scrcpy PID). An action right after a start waits up to 5 s for the
  line. Nothing polls: a plain mirror never opens its log, and `list_devices` reads it once
  per new second-screen mirror. `DeviceInfo` gains `second_screen: {id, width, height}`.
- **Where an action goes.** `display::target(serial)` gives a `Target`: the second screen, or
  the phone's own screen, and whether a second screen is open. When one is open and the
  action is for the phone's own screen, display 0 is named (`input -d 0`), because key
  presses and text otherwise follow Android's focus, which may be on the second screen.
  Without a second screen open the commands are exactly the old ones (no `-d`), so older
  phones and MCP clients see no change.
- **Commands.** `input -d <id> tap|swipe|keyevent|text|motionevent`, `am start --display <id>`
  for Open URL, and for Launch app `am start --display <id> -a MAIN -c LAUNCHER -p <pkg>`
  (`monkey` can't pick a display; `monkey` is still used when no second screen is open).
- **Screenshots** of a second screen are copied from its mirror window with the same
  DPI-aware `PrintWindow` grabber Watch picture (fast) uses, cropped to the picture (black
  bars removed) and scaled to the screen's own pixels, so spots in it are spots on the
  screen. Without a usable window it tries `screencap -d <id>` and refuses a blank result
  with a plain message. Every screenshot user (`screenshot_png`: CLI, MCP, Tap picture, Cut
  out, game keys editor, live previews) gets this automatically; If picture / Wait until
  picture gone had their own `screencap` and now call it too.
- **Text (uiautomator).** `uiautomator dump` reads the display that has Android's focus
  (checked on Android 11: after `input -d 1 tap`, the dump was display 1's app). Before a
  dump MirrorPilot sends `input -d <id> keyevent 0` (KEYCODE_UNKNOWN, which apps ignore);
  that moves the focus to that display. The same shell call prints
  `dumpsys input | grep -m1 FocusedDisplayId`, and the dump is refused with a plain message
  if the focus didn't move (an empty second screen can't take it). This also fixes the old
  case where text steps read the wrong screen while a second screen had the focus. Tap
  text taps with `input -d`. Automations' text steps now use the shared dump command (a
  unique file per dump, as `lib.rs` already did) instead of a fixed file name.
- **Watch picture (fast)** reads the second screen's mirror window (the "does the window
  show the phone screen" check is skipped for it) and taps through the input worker for
  that display. With **Phone's own screen** chosen while the mirror shows a second screen,
  it doesn't use the window (it shows the wrong screen) and reads adb screenshots.
- **Group Control and game keys.** Input workers are keyed by (serial, display).
  `SyncTarget` gains `display` and the second screen's size (so taps map to the right
  pixels, and a sideways second screen is mapped sideways). `monkey --port` can't pick a
  display, so a second screen's worker uses the persistent `adb shell` with `input -d <id>`.
  The phone's own screen keeps monkey, so Group Control speed there is unchanged.
- **Unlock** always names display 0 when a second screen is open (the lock screen is there).
- **Explicit choice.** `DisplayTarget { Auto, Main, Second }`. `display::choose(serials, t)`
  returns a guard; while it lives, actions on those phones (or all phones) use `t`, from
  any thread (automations run each phone on its own thread). Used by:
  - automations: new `display` field (`#[serde(default)]`, written only when not auto);
    `run_automation` holds the choice while it runs. GUI: a **Screen** combo in the
    **Run on** row, shown only when a phone has a second screen open or the automation
    already has a choice.
  - CLI: global `--display auto|main|second`; for `run` it wins over the automation's own.
  - MCP: optional `display` (`auto`/`main`/`second`) added to `get_ui_tree`,
    `capture_screenshot`, `tap_text`, `tap_position`, `scroll`, `type_text`, `press_key`,
    `open_url`, `launch_app`, `run_automation`. Omitted = auto, so clients that don't know
    it work as before. A bad value is an error.
  `Second` with no second screen open is an error naming the phone and how to open one.

No new crates. Data files: `sessions.json` gets `second_screen` (only when true) and
`automations.json` gets `display` (only when set); older versions ignore both. 0.8 drops
`display` if it re-saves the automations (noted in the CHANGELOG).

## Verified, and how

Android 11 emulator (AVD `MirrorPilotTest`, `emulator-5554`, API 30), scrcpy 4.1, CLI and MCP
from the debug build with `LOCALAPPDATA` pointed at a scratch folder. No real phone was
started, tapped or typed on.

| Check | Result |
| :-- | :-- |
| scrcpy `--new-display=720x1280` on Android 11 | works; log line `New display: 720x1280/256 (id=N)` (ids 1, 3, 4 on successive starts) |
| `mirrorpilot start --show second-screen`, then `list --json` | `second_screen: {id: 3, width: 720, height: 1280}` once scrcpy logged it |
| `broadcast launch com.android.settings` | `am start --display 4 …`; `dumpsys activity` shows Settings resumed on display 4, the launcher still on display 0 |
| `screenshot` | 720×1280 PNG of the second screen (Settings), copied from the window |
| `--display main screenshot` | the launcher on display 0 |
| `ui-tree` / `--display main ui-tree` | Settings' 32 elements / the launcher's 9 elements |
| `broadcast click-text Battery --exact` | dump of display 4, tap `input -d 4 tap 158 719`; Battery page opened on display 4 |
| `broadcast key BACK`, `tap 0.5 0.05`, `text wifi` | all `input -d 4 …`; the search box on display 4 shows "wifi" |
| Automation (auto): Tap picture, Back, Watch picture (fast), Back, Wait for text, Screenshot | 9/9 steps OK; Watch picture looked through the mirror window (~183 ms per look, debug build, loaded PC) |
| Automation with `display: main` (If picture: the launcher's Chrome icon / the second screen's Battery row) | shown / not shown: it looked at the phone's own screen |
| Same automation with `--display second` | not shown / shown: the CLI choice won |
| MCP `list_devices`, `capture_screenshot` (auto and `display: "main"`), `press_key` with `display: "second"`, `display: "sideways"` | second_screen listed; the right screens; `input -d 4 keyevent KEYCODE_BACK`; a clear error |
| Group Control / game keys worker (`input_on_a_second_screen`, emulator only, `#[ignore]`) | a worker for display 4 is the `input` shell, not monkey; its tap moves Android's focus to display 4 (~780 ms per tap on the busy emulator) |
| `input -d <id> keyevent 0` moves the focus | display 0 → 1 → 0 → 1, each time; then `uiautomator dump` dumps that display |
| `screencap -d <id>` of a virtual display on Android 11 | blank (all white) picture of the right size: why screenshots come from the window |
| Minimised mirror window | message "its mirror window is closed or minimised …" (another session minimised mine during a run) |
| Empty second screen (no app on it) | the focus can't move; text steps say so |
| Desktop app (release build, scratch profile, emulator mirror on display 5): device card | the thumbnail's tooltip says "Its mirror shows a second screen (720×1280): screenshots, taps, picture and text steps go there" |
| Desktop app: Automations page | **Screen** appears in the **Run on** row with What the mirror shows / Phone's own screen / Second screen |

Unit tests: log parsing, choices, commands with and without a second screen, focus check
of UI dumps, choice guards (`src/display.rs`); MCP schema and `display` argument
(`src/mcp.rs`); colour resize (`src/fastwatch.rs`). `cargo test`: all pass.
`cargo clippy --all-targets`: clean. The base branch isn't `cargo fmt`-clean, so only the new
`src/display.rs` was formatted; the edited files keep their formatting so the parallel
branches merge cleanly.

### By Android version

| Android | Second screen (scrcpy) | Taps, keys, text, apps, URLs | Screenshots | Text steps |
| :-- | :-- | :-- | :-- | :-- |
| 9 and older | no (`--new-display` needs 10; MirrorPilot shows the phone screen instead, as before) | — | — | — |
| 10 | should work (not checked) | `input -d` and `am start --display` exist since 10 | from the window | focus move should work (per-display focus is new in 10; not checked) |
| 11 | **checked** | **checked** | **from the window** (`screencap -d` is blank) | **checked** |
| 12–15 | should work (not checked) | should work | from the window; `screencap -d` may also work (not checked) | should work |

## Performance

Measured on this PC (busy: other sessions were building and using the emulator, so CPU
numbers are noisy).

**Release size** (`cargo build --release`, before = this branch's base):

| Program | Before | After | Change |
| :-- | --: | --: | --: |
| `mirrorpilot.exe` | 2,129,408 | 2,207,744 | +78,336 |
| `mirrorpilot-gui.exe` | 4,103,168 | 4,128,256 | +25,088 |
| `adb-mirror.exe`, `adb-mirror-gui.exe` | 760,320 | 760,320 | 0 |
| **All four** | **6,992,896** (6.67 MiB) | **7,096,320** (6.77 MiB) | **+103,424 (+1.5 %)** |

The CLI grows most because it now links the window-copy code (already in the GUI) for
second-screen screenshots.

**Idle desktop app** (`scripts\bench\Measure-Idle.ps1 -Phones 3 -Seconds 20`, fake phones,
old and new run in turn):

| | CPU (one core) | Private memory | Working set | Threads | adb calls/s |
| :-- | --: | --: | --: | --: | --: |
| Before | 0.86 %, 0.78 % | 46.3, 45.8 MiB | 103.5, 100.8 MiB | 12, 13 | 0.55 |
| After | 0.39 %, 0.78 % | 45.4, 46.0 MiB | 100.5, 101.0 MiB | 12 | 0.55 |

Same within noise. (The README's ~42 MiB was measured on a quieter PC.)

**CLI and MCP** (`scripts\bench\Measure-Cli.ps1 -Samples 15`, fake phones, medians, two
rounds in turn; the PC was at 70–99 % load from other builds, so single runs vary 2×):

| Command | Before (round 1 / 2) | After (round 1 / 2) | adb calls |
| :-- | --: | --: | --: |
| `--version` | 307.6 / 51.1 ms | 63.8 / 42.5 ms | 0 |
| `list --json` | 1433.3 / 364.5 ms | 283.9 / 296.8 ms | 10 / 10 |
| `broadcast --json tap 0.5 0.5` | 423.9 / 234.4 ms | 206.6 / 249.6 ms | 7 / 7 |
| `current-app --json` | 343.2 / 200.3 ms | 253.6 / 262.9 ms | 4 / 4 |
| MCP `list_devices` | 69.7 / 33.7 ms | 42.1 / 38.0 ms | 1 / 1 |
| MCP `tap_position` (one phone) | 84.7 / 43.7 ms | 51.5 / 42.7 ms | 1 / 1 |
| MCP `tap_position` (all) | 137.4 / 105.9 ms | 113.5 / 99.1 ms | 4 / 4 |
| MCP `current_app` | 62.1 / 36.5 ms | 45.0 / 40.0 ms | 1 / 1 |

No change beyond noise, and the same adb calls. Group Control's main-screen path is the
same monkey code, so its 26–39 ms per tap is unchanged (not re-measured on a real phone).

What runs only with a second screen open: one log read per new mirror (a few KB), `input`
instead of monkey for Group Control and game keys on that phone, and for text steps one
extra `input` plus `dumpsys input` before each dump (on the emulator under load about the
cost of one more `adb shell`). Without a second screen open: one extra read of
`sessions.json` (≈1 KB) per broadcast action or screenshot, and no new threads, timers or
adb calls. Group Control on the phone's own screen is unchanged (same monkey path).

## Left over

- **Not checked on real phones or other Android versions** (only the Android 11 emulator).
  Android 12+ may take `screencap -d` of a virtual display; if so the window isn't needed
  there, but MirrorPilot still tries the window first.
- **Group Control / game keys on a second screen are slow** (`input` starts a small Java
  program per command: 0.2–0.8 s per tap). A fast path would need scrcpy's own control
  socket (owned by the scrcpy client) or a helper on the phone.
- **Not checked in the running GUI by clicking**: Group Control taps, game keys and live
  card previews on a second-screen mirror. The input worker is tested on the emulator and
  previews use the same screenshot code as the CLI, but nobody has clicked through them.
- **Current app** (`current-app`, MCP `current_app`, If app open) still reads
  `dumpsys window`'s first focused window, which may be either screen.
- `--display-id` in **Extra scrcpy options** (mirroring an existing display) isn't tracked.
- If two choices for one phone overlap (an automation set to the phone's own screen and an
  MCP call asking for the second screen at the same moment), the newer one wins for both.

# All phones in one window

Branch `claude/feature-grid-view-bdffe5`, cut from `claude/maturity-integration` (`9459517`).
Closes the README gap "One window. Escrcpy shows phones inside its own window".

## What it does

**One window** on the Devices page (or **Settings › Appearance › All phones in one window**, off
by default) shows every mirrored phone, live, in one MirrorPilot window:

- a bar above each phone: name, battery (⚡ while charging), **Group** when it follows Group
  Control, and **Pop out**; the bar of the phone that gets typed keys is blue;
- the phones fill the window and rearrange when it's resized; a phone turned sideways gets a
  wider place;
- clicking a phone controls it exactly as its own window does, because it *is* its own window;
- **Pop out** (or double-click the name) gives a phone its own window back, where it was;
  **Put back** at the top brings it in again;
- **Separate windows**, closing the window, or quitting MirrorPilot gives every phone its own
  window again. Mirrors keep running.

## Design

### Options looked at

| | (a) Move the scrcpy windows inside ours (`SetParent`) | (b) Copy the scrcpy windows' pictures and draw them in egui |
| :-- | :-- | :-- |
| Video | scrcpy's own, full frame rate, GPU | a copy per frame (`PrintWindow`/BitBlt, as `fastwatch.rs` does): CPU and memory per phone, lower frame rate |
| Input | scrcpy's own: taps, swipes, keys, right/middle click, scrcpy shortcuts, clipboard | everything forwarded by hand through adb (`sync.rs`), losing scrcpy shortcuts, clipboard and its low-latency control channel |
| Cost while unused | nothing | nothing |
| Cost while open | a window and a thread with no timers | a capture loop per phone |
| Risks | focus and DPI rules for cross-process child windows | lag, CPU, keyboard mapping gaps |

**Picked (a).** A 30-minute spike on the emulator answered the open questions:

- **DPI.** scrcpy 4.1 (SDL 3) windows are per-monitor DPI aware (v2), like MirrorPilot, so
  `SetParent` works and everything stays in real pixels at 150% scaling. The host thread takes
  the DPI mode of the first phone window it finds and allows mixed hosting
  (`SetThreadDpiHostingBehavior`), so an older scrcpy still docks.
- **Mouse.** Clicks and drags reach a docked scrcpy window without help.
- **Keyboard.** Keys go to the focused window, and a docked window doesn't take focus by itself,
  so MirrorPilot gives it focus. **Not while a button is down**: SDL drops a press that arrives
  together with the focus (it takes it for a "click to focus"), which lost the first test swipe.
  Focus moves when the click ends instead (`EVENT_SYSTEM_CAPTUREEND`; SDL captures the mouse on
  every press), and when the window is activated with no button down.

### How it works (`src/gridview.rs`)

- `open()` starts one thread that creates the host window (class `MirrorPilotAllPhones`) and runs
  its message loop. It exists only while the window is open. No timers.
- Docking a phone: strip the window's frame styles, add `WS_CHILD`, `SetParent` to the host,
  remember the old styles and place. Giving it back reverses that, at the old place, turned the
  way the phone is now.
- Everything after that is driven by events:
  - the app's list of phones (`update()`, called each GUI frame while the window is open; it
    compares and posts only when something changed);
  - WinEvent hooks limited to each phone's scrcpy process (`SetWinEventHook` with that process
    id, out of context): the window appearing (a mirror just started: it docks at once),
    closing (mirror ended), resizing itself (scrcpy resizes its window when the phone turns:
    the new shape is taken and the layout redone), and mouse capture ending (focus);
  - window messages: resize, DPI change, clicks on the bars.
- Moves of scrcpy windows use `SWP_ASYNCWINDOWPOS`, so a stuck mirror can't freeze the host.
- Layout (`layout()`, pure, unit-tested): rows in order, all pictures the same height, every way
  of breaking the list into rows tried (up to 12 phones; past that, equal rows) and the biggest
  pictures win.
- The host window is not owned by the app's main window and runs on its own thread, so the
  input queues that Windows joins between a parent and its cross-process children never include
  the app's main window: a stuck scrcpy can't freeze the Devices page.

### Changes outside the new module (kept small for merging)

| File | Change |
| :-- | :-- |
| `src/sync.rs` | `key_window()`: typed keys and game keys look at the focused window inside the foreground window (`GetGUIThreadInfo`), so a docked phone counts as itself. For an ordinary scrcpy window it returns the same window as before. Mouse handling needed no change (it already finds the phone from the window under the pointer). |
| `src/lib.rs` | `pub mod gridview`; `MirrorOptions::one_window` (`#[serde(default)]`); `focus_mirror_window` brings the all-phones window forward for a docked phone; `terminate_scrcpy_pid` also sends `WM_CLOSE` to a docked window, so `mirrorpilot stop` (another process) still closes scrcpy cleanly. |
| `src/fastwatch.rs` | Watch picture (fast) also finds a docked mirror window. |
| GUI `main.rs` | phones list for the window, auto-open when a phone starts mirroring and the setting is on, `gridview::close()` before exit. |
| GUI `devices.rs`, `pages.rs` | **One window** / **Separate windows** button; the Settings switch. |
| `Cargo.toml` | two more `windows-sys` features (`Win32_UI_Accessibility` for `SetWinEventHook`, `Win32_System_LibraryLoader` for the window class). No new crate. |

## What was verified, and how

No real phone was tapped. All input tests ran on the local emulator (AVD `MirrorPilotTest`,
`emulator-5554`, Android 11, scrcpy 4.1, display at 150%), with a throwaway test program that
starts scrcpy windows and opens the real all-phones window, with the Group Control recorder or
game keys on, and with input sent by `SendInput`-style mouse and key events.

| Check | Result |
| :-- | :-- |
| Docking 2 phones, labels (name, battery, charging, Group), live video | works |
| A mirror whose window appears after the window opened | shows "Waiting for the mirror window…", docks when it appears |
| Tap (opens Clock), swipe (opens the app drawer), scroll, typing into a search box | works |
| Right-click = Back, middle-click = Home | works |
| Group Control recorder sees taps, swipes, scroll, Back, Home **and typing** on a docked phone, at the right spots (`TapPos 0.681, 0.179` on the Clock icon) | works (typing needed `key_window()`) |
| Phone turned sideways (Settings app, rotation set by adb) and back | the cell turns wide, then narrow again |
| Window resize to tall/narrow and wide | re-lays out |
| Pop out, Put back | works; the popped-out window is controllable and recorded too |
| Closing the window | both mirrors still running, in their own windows |
| Killing the host process | scrcpy keeps running but its window is gone (see Left over) |
| Layout, 1–16 phones, mixed shapes, odd sizes | 9 unit tests (`gridview::tests`) |
| In the app (release build, scratch profile, emulator started with `mirrorpilot start emulator-5554`): **One window** docks the phone with its bar; the first swipe after opening goes through | works |
| In the app: scrcpy shortcut `Alt`+`H` on a docked phone, also right after another window took the foreground | works (Home) |
| In the app: `Alt`+`F` (fullscreen) on a docked phone | nothing happens; the phone stays in place |
| In the app: **Pop out**, then **Put back** from the bar at the top (shown with "Every phone is in its own window") | works |
| In the app: **Separate windows** | window closes, the mirror is back in its own window, still running |
| In the app: Settings switch on while mirroring | window opens; `one_window: true` saved in `config.json` |
| In the app: `mirrorpilot stop emulator-5554` (another process) while docked | scrcpy closed cleanly in 0.66 s; window shows "No phone is mirroring yet" |
| In the app: setting on, window closed, `mirrorpilot start emulator-5554` | window opens by itself and the phone docks |

## Performance

Local release builds, base `9459517` vs this branch, same PC (busy: other sessions were building
and running the emulator).

| | Before | After |
| :-- | :-: | :-: |
| `mirrorpilot-gui.exe` | 4,103,168 bytes | 4,160,512 bytes (+56 KiB) |
| `mirrorpilot.exe` | 2,129,408 bytes | 2,130,432 bytes (+1 KiB) |
| All 4 programs | 6,992,896 bytes (6.67 MiB) | 7,051,264 bytes (6.72 MiB, +0.8%) |
| GUI idle, 3 made-up phones, window not opened (`scripts/bench/Measure-Idle.ps1 -Phones 3 -Seconds 20`, base 5 runs, branch 6 runs, interleaved; median, range) | CPU 1.17% of one core (0.62–1.56), private memory 45.3 MiB (45.1–45.7), 12–13 threads, 0.55 adb calls/s | CPU 1.09% of one core (0.70–1.17), private memory 45.5 MiB (45.0–45.5, one run 52.6), 12–13 threads, 0.55 adb calls/s |
| GUI with one emulator mirror, all-phones window open vs closed (same GUI, 20 s each) | closed: private 49.7 MiB, CPU 0.09% of the whole PC | open: private 49.8 MiB, CPU 0.08% of the whole PC |
| `mirrorpilot stop` of a docked phone | — | 0.66 s |

The idle runs overlap completely: the difference is noise from the busy PC. Opening the window
costs one thread and about 0.1 MiB; with it open and nothing happening, it uses no CPU.

Unused, it adds no thread, timer or polling: the GUI only checks an atomic flag each frame.
Mirroring speed and Group Control input are untouched: video and input stay scrcpy's own, and
the Group Control hooks do the same work as before (one extra `GetGUIThreadInfo` call per key
press, only while Group Control or game keys are on).

## Left over

- **If MirrorPilot crashes** with phones in the window, Windows destroys the docked windows with
  it: the scrcpy processes keep running without a window. **Stop** and **Mirror** fix it. A normal
  exit gives the windows back first.
- **Several monitors with different scaling**: `WM_DPICHANGED` is handled, but moving the window
  between monitors with different scaling was not tested.
- **Focus from a phone card** ("show window" for a docked phone brings the all-phones window
  forward) is wired in `focus_mirror_window` but was not clicked in the app.
- **scrcpy's own resize shortcuts** (`Alt`+`w`, `Alt`+`g`) are undone by the layout while docked.
- **Older scrcpy (SDL 2) windows** were not tried; docking is allowed across DPI modes, but the
  picture may be scaled by Windows.
- Phone order follows the Devices page; no drag to reorder.

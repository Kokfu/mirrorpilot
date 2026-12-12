# Changelog

All notable changes to **MirrorPilot** (formerly **ADB Mirror**) are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **Watch picture (fast)** automation step, for things that are on screen only briefly (a reward to catch, a button that flashes). It looks for a saved picture many times a second and taps it at once. With the phone's mirror open it reads the mirror window and taps through Group Control's fast input: on an Android 11 emulator it looked every 40–60 ms and caught a screen shown for only 0.4 s in 5 of 5 tries, where a "Tap picture" screenshot from a phone over Wi-Fi takes 1.2–4 s. Works with any display scaling. Without a mirror it uses uncompressed adb screenshots, which skip the phone's PNG step (quicker over USB and on emulators, about the same over Wi-Fi), so open the mirror for anything quick. **Keep tapping** taps every time the picture shows (falling or moving things) until it's been gone for 3 seconds. Steps can watch for up to an hour, and **Stop** ends them at once. The run log says how often each phone was looked at.

### Security
- **Group Control's fast input can't be taken over by another app on the phone.** `monkey --port` listens on the phone's 127.0.0.1 without a password and serves whichever client connects first. MirrorPilot now notices when another client got there first, ends that session, switches the phone to the slower `adb shell input` until the next restart, and shows a warning.
- **AI agents can save screenshots only inside the screenshots folder.** `capture_screenshot`'s `out_path` used to accept any path, even while agents were paused, so an agent could overwrite any of your files with an image. Other paths now get `OUT_PATH_NOT_ALLOWED`.
- **Custom PINs in an automation's Unlock step are encrypted** with Windows DPAPI, like phone PINs. Files from older versions are encrypted when the app opens, and so is `automations.backup.json`. Agents (`list_automations`), `mirrorpilot automations` and **Export** show `(hidden)` instead of the PIN. ADB Mirror 0.7 can't read the encrypted PIN; type it again there if you go back.
- **Pausing AI agents now stops an automation they already started.** Before, an agent's automation kept tapping and typing after you clicked **Take over** until it finished, and an agent could ask for billions of repeats. Now it stops within a moment when you pause agents, turn off "Control phones" or "Install apps & run automations", or untick one of its phones, and Recent activity says why. Agents can repeat an automation at most 100 times, and a **Wait** step stops at once when a run is stopped.
- **AI agents can install apps only from your own drives.** `install_apk` takes only a full path to an `.apk` file on a local drive (like `C:\Users\you\Downloads\app.apk`). Network shares and other paths get `APK_PATH_NOT_ALLOWED`, so an agent can no longer make Windows sign in to another computer and hand over your password hash.
- **Running automations also needs "Control phones".** Automations unlock, tap and type, so with "Control phones" off agents can't run them either. Agents must give an automation's exact name or ID: a blank or partial name used to run the first match, and now gets a list of close names instead.
- **Every AI action shows in Recent activity.** An AI app could hide its actions by calling itself MirrorPilot's connection test. Very long app and tool names are now shortened in the log.
- **"Only these phones" can't be emptied by accident.** No phones ticked means all phones, so the last ticked phone now stays ticked, with a hint to use **Pause** or turn off "Control phones" to block every phone.
- **PINs are never saved unencrypted.** If Windows can't encrypt a phone's PIN or note, MirrorPilot now says so and doesn't save it, instead of writing it in plain text. A note that happens to start with `dpapi:` is now encrypted and reads back correctly.
- **Screen text no longer stays on the phone.** Reading the screen for **Tap text**, **Wait for text** or an agent's UI tree used one fixed file on the phone that was never deleted. Each read now uses its own file and deletes it straight away, and runs at the same time no longer read each other's screens.
- **adb is never run from the current folder.** Empty or relative entries in `PATH` (and in `LOCALAPPDATA`) are skipped when looking for adb and scrcpy, so an `adb.exe` planted in a folder an AI app was started in can't be picked up. The data folder ignores an empty or relative `LOCALAPPDATA` too, and on Linux and macOS it's now `~/.local/share/adb-mirror` instead of the shared temp folder.
- **Stopping a mirror can't close the wrong program.** If Windows can't say which program now has a mirror's old process ID, MirrorPilot leaves it alone.
- **Shared pictures can't exhaust memory.** A picture from someone else's automation could claim a tiny screen size and make **Tap picture** build a picture gigabytes large. The recorded size is now kept in a sensible range, and a picture bigger than the screen is skipped before any work is done.
- **Wi-Fi setup checks the phone's address.** **Switch to Wi-Fi** only accepts a real IPv4 address from the phone.
- **Tighter input checks.** App names can't start with `-`, typed text turns tabs into spaces and drops other control characters, and positions from unusual screen layouts can't overflow.
- **Group Control's fast input closes when MirrorPilot closes.** Its adb connection, local port and the input service on the phone used to stay open after you quit, and any app on the phone or program on the PC could then tap and type on it without a password. Closing the app now ends all three, and anything a crash left behind is cleaned up the next time Group Control starts.
- **Fast input uses an unpredictable port and never takes over a busy one.** If no port is free, that phone uses the slower input instead of borrowing another phone's connection.
- **Copied PINs stay on this PC.** **Copy PIN / note** keeps the PIN out of Windows clipboard history (Win+V) and cloud clipboard sync, and clears it after 30 seconds if you haven't copied anything else.
- **Keep PINs out of your shell history.** `mirrorpilot broadcast unlock --pin-stdin` and `mirrorpilot note <serial> --stdin` read the PIN or note from the keyboard or a pipe. The old forms still work, but `--help` warns that PowerShell saves them in its history file.
- **The uninstaller only deletes MirrorPilot's own data.** `uninstall.ps1 -RemoveData` refuses a `-DataDir` or `-WindowStateDir` that isn't a MirrorPilot data folder inside `%LOCALAPPDATA%` or `%APPDATA%`, before changing anything.

### Fixed
- **Phones too old for a mirror setting still open.** Camera (Android 12+), Second screen (Android 10+) and phone sound on the PC (Android 11+) are left out on older phones, with a note, instead of the mirror failing. For example, with Camera on, an Android 10 phone shows its screen.
- Stopping a leftover fast-input listener on the phone didn't work: the process is named `com.android.commands.monkey`, which `pkill -f 'monkey --port 1080'` never matched.

## [0.8.0] - 2026-12-11

**ADB Mirror is now MirrorPilot.** Same data folder, same phones, and the `adb-mirror` commands keep working.

### Before you update
- **Going back to 0.7 later?** ADB Mirror 0.7 can't read an automation that contains a new **Tap picture** step: it would replace your whole `automations.json` with its starter set. Before you run 0.7 again, **Export** your automations, or copy `automations.for-0.7.json` (written by 0.8 whenever you use Tap picture; it has those steps left out) over `automations.json`. 0.8 itself never replaces a file it can't read (see *Fixed*).

### Changed
- **ADB Mirror is now MirrorPilot.** The programs are `mirrorpilot.exe` and `mirrorpilot-gui.exe`. `adb-mirror` and `adb-mirror-gui` stay as small launchers with identical arguments, output, `--json` keys, exit codes and MCP tool names, so scripts, shortcuts and AI app configs keep working.
- **New look**: a left rail with Devices, Group Control, Automations, AI Agents and Settings; Light, Dark and Match Windows themes (the title bar follows); Windows system fonts; the MirrorPilot icon in Explorer, the taskbar and shortcuts.
- **Install location**: `install.ps1` installs to `%LOCALAPPDATA%\Programs\MirrorPilot` and adds a Settings › Apps entry. Your data stays in `%LOCALAPPDATA%\adb-mirror` (not moved or copied). Upgrading removes only ADB Mirror 0.7's program files, shortcuts and PATH entry.
- Automations use plainer step names ("Tap if shown", "Wait for text", "Run on 3 phones"); behaviour is unchanged.

### Added
- **Tap picture** automation step: cut a button out of a phone screenshot (**Cut out…**), and the step waits up to N seconds for it to show, then taps its centre. Works on any screen size; **Skip if not seen** carries on instead of stopping. Pictures are saved in the data folder's `pictures` folder.
- **Game keys** (Group Control page): press a PC key to tap, or hold, a spot on the phone while its mirror window is in front. Named key sets are saved in `keymaps.json`; the switch starts off each time the app opens. With Group Control on, every phone in the group follows.
- **Settings › Mirroring**: **Show** the phone screen, a **second screen** (a virtual display, scrcpy 3.0+) or a **camera** (scrcpy 2.0+, Android 12+); **Sharper video (H.265)**; **Lock the phone when its window closes**. All off by default, and skipped (with a note in Settings) when the installed scrcpy is too old.
- **Live previews on phone cards** (Settings › Appearance), off by default: one phone at a time, each at most every 10 s, only while Devices is open.
- **First-run guide** on a new install: phone tools, USB debugging (tips per brand), connect, first mirror. Reopen it from Settings.
- **AI Agents page**: ready configs for Claude Desktop, Claude Code, Cursor, Codex and Antigravity, a **Test connection** button, the connected app and its last action, and **Recent activity**.
- **Agent permissions**: switches for *Control phones* and *Install apps & run automations*, and an optional list of allowed phones. New MCP refusals `NOT_PERMITTED` and `PHONE_NOT_ALLOWED`; existing tools and replies are unchanged.
- **`uninstall.ps1`**: removes programs, shortcuts, PATH and Apps entries; deletes your data only if you type `YES` or pass `-RemoveData`.
- WinGet manifests for `Kokfu.MirrorPilot` (the `Kokfu.ADBMirror` manifest is kept and marked deprecated).

### Security
- **Agents start paused on a new install**, and an unreadable or malformed pause setting counts as paused. Existing installs keep their current setting.
- A malformed `agent_permissions.json` falls back to read-only.
- The agent activity log never stores typed text, only its length.

### Fixed
- **Settings and automations are never overwritten when they can't be read.** Before, a damaged `config.json` fell back to defaults and was overwritten on the next save (losing phone names, notes and saved PINs), and a damaged `automations.json` was silently replaced by the starters. Now the file is renamed to `<name>.unreadable-<UTC time>` in the data folder, the app carries on with defaults, and it says so: a banner on **Devices** (with **Open folder**), a `"warnings"` list in CLI `--json` replies (and a line on stderr), and in the MCP `list_automations` reply.
- Each automations save first copies the previous version to `automations.backup.json`.
- A settings file that lacks some fields (hand-edited, or from an older version) now loads, with defaults for the missing ones, instead of being reset.
- A saved note or PIN that can't be decrypted on this Windows account (for example after copying the data folder to another PC) is kept as stored instead of being dropped on the next save.
- MCP: a UTF-8 byte-order mark at the start of a request line no longer breaks the handshake.

## [0.7.0] - 2026-12-10

### Added
- **Multi-device MP4/MKV screen recording (`adb-mirror start --record <path>`)** — forwards native zero-overhead hardware recording to `scrcpy`, automatically suffixing `<stem>_<serial>.<ext>` when recording multiple devices concurrently.
- **Native MCP Vision support (`inline_image: true` on `capture_screenshot`)** — optionally returns a base64 `image/png` MCP content block alongside the saved PNG path so vision-capable AI clients (Claude Desktop, Cursor, Antigravity, Codex) can inspect phone screens directly.
- **Landscape scroll option in MCP `scroll` tool** (`landscape: true`).
- **Multi-row work-area-aware window tiling** (`adb-mirror tile`) — queries Windows `SPI_GETWORKAREA` and wraps mirrored windows cleanly across rows instead of running off-screen with 4–10+ devices.
- **Open-source community files** — added `CHANGELOG.md`, `CONTRIBUTING.md`, and GitHub Issue templates (`.github/ISSUE_TEMPLATE/`).

### Fixed
- **Fixed piped CLI / AI-agent stdout hangs on Windows** — added a Win32 `NoInheritStdHandlesGuard` + `CREATE_NEW_PROCESS_GROUP` around detached `scrcpy` and `adb-mirror-gui` spawns so commands like `adb-mirror start --all --json | ConvertFrom-Json`, Python `subprocess`, and MCP stdio return immediately instead of waiting for detached mirror windows to close.
- **Fixed `scrcpy` graceful shutdown (`WM_CLOSE` before `TerminateProcess`)** — stopping mirrors via GUI or `adb-mirror stop` now cleanly finalizes `--record` MP4/MKV trailers, disconnects `scrcpy-server`, and restores Android stay-awake state.
- **Fixed `monkey --port` Sync Control fast-path boot timeout & port hygiene** — extended boot handshake from 720 ms to 2.4 s (unlocking 3.4×–35× lower input latency on OPPO ColorOS, Huawei EMUI, and Xiaomi HyperOS over Wi-Fi), added free-port verification, cleaned up `adb forward --remove` on failure, and switched swipe pacing to deadline-based timing.
- **Fixed Interval Scheduler on GUI restart** — seeded `schedule_last_run` on startup and JSON import so saved `Every: 5m/15m/30m/60m` automations fire reliably across restarts.
- **Fixed MCP `run_automation` device filtering** — now honors each routine's saved `Run On:` (`excluded_serials`) selection when explicit `serials` are omitted.
- **Hardened shell/protocol inputs & concurrency** — validated Android package names and keycodes, stripped `\r`/`\n` in `escape_adb_input_text` and `MonkeyConn::type_text`, verified PNG magic bytes in `capture_screenshot`, made `atomic_write` thread-safe across concurrent writes, parallelized `AutomationStep::Screenshot`, and added strict `on`/`off` validation to `adb-mirror agent-pause`.
- **GUI live sync** — refreshed `adb`/`scrcpy` readiness and CLI-updated aliases/notes automatically on background device polls, and updated CI release packaging to include `examples/`.

## [0.6.0] - 2026-04-12

### Added
- **Built-in pure-Rust MCP stdio server (`adb-mirror mcp`)** exposing 20 typed tools + **Human Takeover** (`Pause Agents` / `PAUSED_BY_HUMAN` guard for mutating tools).
- **Ultra-fast `monkey --port` TCP Sync Control fast-path** with automatic fallback to serial `adb shell` pipes.
- **Live Battery % & charging badges** on device cards, **drag-and-drop batch APK install & file push**, **Windows DPAPI encryption** (`CryptProtectData`) for saved Notes/PINs, **single-instance GUI focus lock**, **1-click WinGet setup**, and **WinGet manifest** (`winget/Kokfu.ADBMirror.yaml`).
- **Conditional (`If Text -> Tap`), scheduled (`Every: 5m–60m`), and Export/Import JSON automations**.
- **Diagnostics & developer CLI commands**: `doctor`, `ui-tree`, `install-apk`, `stop-app`, `clear-app`, `push-file`, `logcat`, `agent-pause`.

## [0.5.0] - 2026-04-11

### Added
- Per-automation **`Run On:` device selector** (saved per routine and respected by CLI).
- Smart **`Wake & Unlock`** automation step & broadcast command (`adb-mirror broadcast unlock`) using each phone's saved local Note/PIN.

## [0.4.1] - 2026-04-11

### Added
- 1-click **`Use Open App`** foreground app auto-detector (`adb-mirror current-app`).
- Multi-device RAM scaling guide (1 to 30 devices).

## [0.4.0] - 2026-04-10

### Added
- **No-Code Visual `Automations` tab** with starter templates, live **Macro Recorder**, phone package picker, repeat loops, and `adb-mirror automations` / `adb-mirror run` CLI.
- Edge-clamped Sync Control swipes, per-device serial `adb shell` pipes, mouse-wheel coalescing, Chrome Dual-Apps `--user 0` `open-url`, size-independent `click-text` / `wait-text`, and `examples/demo_browser_flow.ps1`.

## [0.3.0] - 2026-04-09

### Added
- Per-device masked Notes/PINs, side-by-side **`Tile`** windows, inline `scrcpy` shortcuts cheatsheet, **Auto-Reconnect** on Xiaomi HyperOS lockscreen unlock drops, unit tests, MIT license, and GitHub Actions CI/CD.

## [0.2.0] - 2026-04-08

### Added
- Custom device nicknames (`Rename`), real-time multi-device **Sync Control**, **Wi-Fi Auto-Optimize**, Android 11+ **Wireless Pairing**, **Saved Wi-Fi** quick-reconnect pills, **HID keyboard (`--keyboard=uhid`)**, non-overlapping `--port` allocation, and **`Shots`** folder shortcut.

## [0.1.0] - 2026-04-07

### Added
- Initial native Rust Windows GUI (`adb-mirror-gui.exe`) and structured JSON CLI (`adb-mirror.exe`) for concurrent multi-device `scrcpy` mirroring.

[Unreleased]: https://github.com/Kokfu/mirrorpilot/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/Kokfu/mirrorpilot/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Kokfu/mirrorpilot/releases/tag/v0.3.0

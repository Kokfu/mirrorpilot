# MirrorPilot compared with scrcpy, QtScrcpy and Escrcpy

Checked on **2026-12-11**. Every row comes from a measurement described below or from the other project's own README at that date. If something is missing from a README, the table says **not listed** rather than guessing. Corrections are welcome: open an issue with a link.

All four tools use [scrcpy](https://github.com/Genymobile/scrcpy) to show and control the phone. MirrorPilot runs scrcpy for you and adds a device manager, group control, automations and an AI-agent connection around it.

## Download size (per GitHub Releases API, 2026-12-11)

The size of the official Windows x64 download in each project's latest GitHub release, as reported by the GitHub Releases API (`size` of the release asset) on 2026-12-11. We didn't download or run these files, so these are the publishers' listed sizes, not our measurements.

| Tool (version) | Windows x64 file | Download size per GitHub Releases API | Includes adb + scrcpy? |
| :-- | :-- | --: | :-: |
| **MirrorPilot** v0.9.0 | `mirrorpilot-v0.9.0-windows-x64.zip` | **3.6 MiB** | No: install with `winget install Genymobile.scrcpy Google.PlatformTools` (the app offers a button) |
| scrcpy v5.0.1 | `scrcpy-win64-v5.0.1.zip` | 10.7 MiB | Yes |
| QtScrcpy v4.2.1 | `QtScrcpy-win-x64-v4.2.1.zip` | 30.9 MiB | Yes |
| Escrcpy v3.3.1 | `Escrcpy-3.3.1-win-x64.zip` | 162.2 MiB | Yes |
| Escrcpy v3.3.1 | `Escrcpy-3.3.1-win-setup-x64.exe` | 116.4 MiB | Yes |

To compare like with like: **MirrorPilot + the scrcpy download ≈ 14.3 MiB**.

## MirrorPilot itself (measured)

Measured on 2026-12-11 on Windows 11 Pro (10.0.26300, x64) with `scripts/Measure-Desktop.ps1 -Samples 9` on release builds: 6 runs alternating v0.8.0 (commit `3a03024`) and ADB Mirror v0.7.0, medians of all 54 samples per build. Simulated: empty profile, no phones. The PC was not idle (16–63% CPU from other apps), so the times are for comparing the two builds, not absolute. Raw numbers: [`benchmarks/2026-12-11-v0.8.0-desktop.json`](benchmarks/2026-12-11-v0.8.0-desktop.json). An earlier, smaller run of the redesign is in [`benchmarks/2026-12-11-desktop.json`](benchmarks/2026-12-11-desktop.json).

| What | Result | How |
| :--- | :--- | :--- |
| Programs on disk | **6.6 MiB**: GUI 4.2 MiB + CLI 1.9 MiB + 0.5 MiB for the two `adb-mirror` launchers | file sizes of the `.exe` files in the published v0.8.0 zip (the local build used for the timings was 6.2 MiB) |
| Release zip | 2.8 MiB | size of the published v0.8.0 release asset |
| Memory while idle | **42 MiB** private (v0.7.0: 44 MiB) | first-run screen, no phones, 2.5 s after start |
| Time until the window responds | **285 ms** median (v0.7.0: 302 ms) | process start → `WaitForInputIdle` |
| Each mirrored phone | ≈ 62 MiB extra | separate `scrcpy` process; v0.7.0 measurement with 3 Wi-Fi phones and scrcpy 4.1 (257 MiB total for GUI + 3 phones + adb); scrcpy 5.0.1 uses 25–35% more, see the README |
| Group control delay | 26–39 ms average per tap | v0.7.0 measurement over Wi-Fi on 3 phones (Xiaomi 11T, OPPO A76, Huawei nova 2i), `monkey --port` fast path vs 120–1,229 ms with `adb shell input` |

**v0.9.0** (2026-12-13, release build packaged like the published zip): programs 7.35 MiB (GUI 4.3 MiB + CLI 2.3 MiB + 0.7 MiB launchers), zip 3.6 MiB. Run in turn with v0.8.0 on the same idle PC (3 rounds × 7 samples), the window was ready in 284–367 ms (v0.8.0: 344–515 ms) and idle private memory was 42–47 MiB for both, so the new features cost no start-up time or idle memory. Raw numbers: [`benchmarks/2026-12-13-v0.9.0-desktop.json`](benchmarks/2026-12-13-v0.9.0-desktop.json).

**Not measured:** memory and unpacked size of the other tools. That needs their releases downloaded and run on the same PC; until then, any number for them is an estimate and we don't print one.

## Features (from each project's README)

| | **MirrorPilot** | scrcpy | QtScrcpy | Escrcpy |
| :-- | :-: | :-: | :-: | :-: |
| Runs on | Windows x64 | Windows, macOS, Linux | Windows, macOS, Linux | Windows, macOS, Linux |
| Built with | Rust (native) | C | C++ / Qt | Electron / Vue |
| License | MIT | Apache-2.0 | Apache-2.0 | Apache-2.0 ¹ |
| List of all your phones | Yes | No (one window per phone) | Yes | Yes |
| One input to many phones (group control) | Yes | No | Yes | Yes |
| All phones shown inside one app window | Yes (**One window** on the Devices page, or a window per phone) | — | No | Yes ("Inset Mirror") |
| Wi-Fi connection | Yes (connect + pairing code) | Yes | Yes | Yes, plus LAN auto-discovery |
| Sound from the phone | Yes (via scrcpy, Android 11+) | Yes (Android 11+) | Yes (Android 10+, via sndcpy) | Not listed |
| Screen recording | Yes (CLI `--record`) | Yes | Yes | Not listed |
| Game key mapping (keyboard → touch) | Yes: tap, hold, swipe, WASD/arrow direction pad and turbo keys, placed on a phone screenshot; named key sets; one finger at a time | No (HID keyboard/mouse/gamepad) | Yes (key-map scripts) | Yes |
| No-code automations | Yes (step builder + recorder, If / Else conditions, run history) | No | No | Yes (visual workflow) |
| Find-and-tap by **image** | Yes ("Tap picture" and fast "Watch picture" steps; by text too) | No | No | Yes |
| Run automations on a schedule | Yes | No | No | Not listed |
| AI agents can use the phones | Yes: built-in MCP server, 22 tools, for Claude, Cursor, Codex, … | No | No | Yes: in-app "Copilot" built on MCP |
| Human take-over / agent permissions | Yes (pause button, **Ask me first** approvals, per-action switches, phone limit, activity log) | — | — | Not listed |
| Command line with JSON output | Yes (`--json` on every command) | Command-line flags, no JSON | No | No |
| Camera / virtual display | Yes (Settings › Show; needs scrcpy 2.2+ / 3.0+) | Yes | Not listed | Not listed |
| Project age / popularity (GitHub stars) | New (0) | 157k | 33.2k | 12.6k |

¹ Escrcpy's README: "some advanced features come from the private extension repository EscrcpyX and are offered on a paid basis."

Sources: [scrcpy README](https://github.com/Genymobile/scrcpy/blob/master/README.md) · [QtScrcpy README](https://github.com/barry-ran/QtScrcpy/blob/dev/README.md) · [Escrcpy README](https://github.com/viarotel-org/escrcpy/blob/main/README.md). Stars and release files from the GitHub API, 2026-12-11.

## Where the others are better

- **Mac and Linux.** MirrorPilot is Windows-only. scrcpy, QtScrcpy and Escrcpy run on all three.
- **Games.** MirrorPilot's game keys tap, hold, swipe, steer a direction pad or turbo-tap, but with one finger at a time: moving and shooting at the very same moment needs several fingers. QtScrcpy's key-map scripts and Escrcpy's key mapping offer that and more (see their READMEs), and QtScrcpy has years of game use behind it.
- **Automation editors.** Escrcpy has a visual workflow editor and an in-app AI copilot. MirrorPilot's automations are a step list (with a recorder, text and picture steps, If / Else conditions per phone, and a scheduler) plus outside AI apps over MCP.
- **Maturity.** scrcpy has years of releases and a very large community. MirrorPilot is new.
- **Every scrcpy option.** MirrorPilot has switches for the common ones (camera, second screen, H.265, lock on close, keyboard mode, size, frame rate, recording). Anything else can be passed with `--extra`, but plain scrcpy is the place for full control.

## Where MirrorPilot is different

- **Small and native.** About 7.3 MiB of programs (local release builds, see the README's Performance section; v0.8.0 was 6.6 MiB, measured above); no browser engine inside.
- **AI agents with a human in charge.** Any MCP app (Claude Desktop, Claude Code, Cursor, Codex, Antigravity) can see and control your phones. New installs start with agents paused, and **Ask me first** can make every action wait for your **Allow**. One click takes over. Switches limit what agents may do and on which phones, and every action is logged.
- **Automations without code**, with a recorder, If / Else conditions, a scheduler and a run history, and the same automations available from the command line and to agents.
- **Scriptable.** Every CLI command can print JSON for PowerShell or other tools.
- **Free, MIT licence, no paid tier.**

<div align="center">

<img src="assets/brand/mirrorpilot-mark.svg" width="88" alt="">

# MirrorPilot

**See, control and automate all your Android phones from one small Windows app, and let AI agents help while you stay in charge.**

[![CI & Release](https://github.com/Kokfu/mirrorpilot/actions/workflows/ci.yml/badge.svg)](https://github.com/Kokfu/mirrorpilot/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/Kokfu/mirrorpilot?label=release)](https://github.com/Kokfu/mirrorpilot/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Kokfu/mirrorpilot/total?label=downloads)](https://github.com/Kokfu/mirrorpilot/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](./LICENSE)
[![Windows 10/11 x64](https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0078D6.svg)](#install)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)](https://www.rust-lang.org/)
[![MCP server: 22 tools](https://img.shields.io/badge/MCP%20server-22%20tools-7C3AED.svg)](#ai-agents-mcp)

[**⬇ Download for Windows**](https://github.com/Kokfu/mirrorpilot/releases/latest) · [Website](https://kokfu.github.io/mirrorpilot/) · [Guide](GUIDE.md) · [Changelog](CHANGELOG.md)

<img src="docs/assets/mirrorpilot-demo.gif" width="880" alt="MirrorPilot demo: mirror three phones, run an automation with an If block, allow an AI agent's request with Ask me first, then see the run in History.">

<sub>The real app with three made-up demo phones, so no personal data shows. <a href="docs/assets/mirrorpilot-demo.mp4">MP4 version</a></sub>

</div>

> **Formerly ADB Mirror.** The repository moved from `Kokfu/adb-mirror` (old links redirect here). Your settings, phone names, saved PINs and automations carry over, and the `adb-mirror` command keeps working. See [Upgrading from ADB Mirror](#upgrading-from-adb-mirror).

MirrorPilot is a small native Windows app (Rust, no Electron or browser engine) for one Android phone or a whole bench of them. It mirrors many phones at once through [scrcpy](https://github.com/Genymobile/scrcpy), repeats one tap on all of them (**Group Control**), runs **no-code automations** on a schedule, maps **game keys**, and gives AI apps such as Claude, Cursor and Codex a **built-in MCP server** that starts paused and that you can limit, watch and take over at any moment.

## Highlights

| | |
| :-- | :-- |
| 📱 **Many phones, one window** | USB and Wi-Fi, mixed brands and screen sizes. Battery, nickname, encrypted PIN and one-click mirror for each. Show every mirror live in one window, or each in its own. |
| 👆 **Group Control** | Tap, swipe, scroll and type in one mirror window; every selected phone does the same, scaled to its screen. |
| 🧩 **No-code automations** | Steps like *Unlock*, *App or game*, *Tap text*, *Tap picture*, *Watch picture*, *If picture shown … Else … End if*, *Wait for text*, *Type*, or press **Record**. Repeat or run every 5–60 min. |
| 🎮 **Game keys** | A PC key taps, holds, swipes or turbo-taps a spot on the phone; WASD or the arrow keys steer a direction pad. Place keys on a phone screenshot. Named key sets; the whole group follows. |
| 📷 **Camera and second screen** | Show a phone camera or a new virtual display instead of the screen; H.265; lock the phone when its window closes. |
| 🤖 **AI agents, supervised** | 22 MCP tools for Claude Desktop, Claude Code, Cursor, Codex and Antigravity. Paused by default, permission switches, phone allow-list, **Ask me first** approvals, activity log, **Take over**. |
| ⌨️ **Scriptable** | Every CLI command answers in JSON (`--json`) and returns cleanly when piped. |
| 🔒 **Private and small** | No account, no telemetry. PINs encrypted with Windows DPAPI. About 7.3 MiB of programs and 42–47 MiB idle memory ([measured](#performance)). MIT, no paid tier. |

## Contents

- [Install](#install) · [First run](#first-run-walkthrough) · [Using the app](#using-the-app) · [Command line](#command-line-and-powershell) · [AI agents (MCP)](#ai-agents-mcp)
- [Configuration and data](#configuration-and-data) · [Upgrading from ADB Mirror](#upgrading-from-adb-mirror) · [Uninstall](#uninstall) · [Troubleshooting and FAQ](#troubleshooting-and-faq)
- [How it compares](#how-it-compares) · [Performance](#performance) · [Architecture](#architecture) · [Contributing](#contributing) · [Security](#security) · [License](#license)

---

## Install

**You need** Windows 10 or 11 (64-bit), and an Android 5+ phone with **USB debugging** on (the app shows you how) and a USB cable or Wi-Fi. Nothing is installed on the phone and no root is needed.

### 1. Phone tools (once)

MirrorPilot drives the free `scrcpy` and `adb` tools. The app's setup guide installs them with one click, or run:

```powershell
winget install Genymobile.scrcpy Google.PlatformTools
```

scrcpy 2.0 or newer is recommended; camera needs 2.2+, the second screen 3.0+. Already have them elsewhere? Set `SCRCPY_PATH` and `ADB_PATH` to the `.exe` files.

### 2. MirrorPilot

**Option A: installer script (recommended).** Download `mirrorpilot-vX.Y.Z-windows-x64.zip` and its `.sha256` from the [latest release](https://github.com/Kokfu/mirrorpilot/releases/latest), check the download and extract it:

```powershell
$zip = ".\mirrorpilot-v0.10.1-windows-x64.zip"
(Get-FileHash $zip -Algorithm SHA256).Hash -eq (Get-Content "$zip.sha256").Trim()   # must print True
Expand-Archive $zip -DestinationPath .\mirrorpilot
powershell -ExecutionPolicy Bypass -File .\mirrorpilot\install.ps1
```

`install.ps1` (or right-click → **Run with PowerShell**) copies the programs to `%LOCALAPPDATA%\Programs\MirrorPilot`, adds Start menu and Desktop shortcuts, puts `mirrorpilot` on your user `PATH` and adds an entry under **Settings › Apps**. No admin rights.

**Updating.** Click **Update now** in **Settings › Updates** (or run `mirrorpilot update`): MirrorPilot downloads the new release from GitHub, checks it against its published SHA-256 and installs it over itself. It can stay open while it does, mirrors and AI-app connections included; restart it to use the new version. On 0.9.0 or older, which don't have the button yet, paste this into PowerShell once instead (it also installs MirrorPilot if you don't have it):

```powershell
irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex
```

Your phones, names, PINs and automations are kept either way. Running the new `install.ps1` by hand still works too.

**Option B: portable.** Extract the zip anywhere and double-click `mirrorpilot-gui.exe`. Nothing is installed; your data still goes to `%LOCALAPPDATA%\adb-mirror`.

**Option C: WinGet** *(coming soon)*. A `Kokfu.MirrorPilot` package is prepared in [`winget/`](winget/) and will be submitted to the WinGet repository after this release.

<details>
<summary><strong>Build from source</strong></summary>

Needs the stable [Rust toolchain](https://rustup.rs/) (MSVC).

```powershell
git clone https://github.com/Kokfu/mirrorpilot.git
cd mirrorpilot
cargo build --release
powershell -ExecutionPolicy Bypass -File .\install.ps1   # or run target\release\mirrorpilot-gui.exe
```
</details>

## First run walkthrough

1. **Open MirrorPilot** from the Start menu. A four-step setup guide appears on a new install.
2. **Phone tools.** If `adb` or `scrcpy` is missing, click **Install it for me** (runs the WinGet command above).
3. **USB debugging.** Follow the steps for your brand (Xiaomi/Redmi/POCO, Samsung, OPPO/OnePlus/realme, Huawei/Honor, Pixel and others). Plug the phone in and tap **Allow** on the *Allow USB debugging?* prompt. The guide explains "unauthorized" if it shows.
4. **See your screen.** The phone appears on **Devices**; click **Mirror**. Done: the guide moves on by itself once the phone shows up.

Next: click the phone's name to give it a nickname, save its PIN under **Note / PIN** (encrypted) so **Unlock** works, and use **⋯ › Switch to Wi-Fi** to unplug it. You can reopen the guide from **Settings**.

<table>
<tr>
<td width="50%"><img src="docs/assets/screens/first-run-dark.png" alt="Setup guide with per-brand USB debugging steps"><br><sub><b>Setup guide</b>: per-brand steps, no ADB knowledge needed</sub></td>
<td width="50%"><img src="docs/assets/screens/devices-dark.png" alt="Devices page with three phones"><br><sub><b>Devices</b>: USB and Wi-Fi phones, battery, one-click mirror</sub></td>
</tr>
</table>

---

## Using the app

The left rail has five pages: **Devices**, **Group Control**, **Automations**, **AI Agents** and **Settings**. The full manual, including lock-screen and HyperOS tips, Wi-Fi tuning and scrcpy shortcuts, is in **[GUIDE.md](GUIDE.md)**.

### Mirror one phone or many

- **USB:** plug in, then **Mirror** on the phone's card. **Mirror all** opens every ready phone.
- **Wi-Fi:** on a USB phone choose **⋯ › Switch to Wi-Fi**, wait for the confirmation, unplug. Or **Add device** › type `192.168.1.50:5555`, or **Pair with code** on Android 11+ (Developer options › Wireless debugging › Pair device with pairing code).
- **One window** at the top of the Devices page shows every mirrored phone together in one window, each with its name, battery and Group Control label. Click a phone to control it there; **Pop out** gives it its own window again. To make it the usual way, turn on **Settings › Appearance › All phones in one window**.
- **Tile windows** in the selection bar arranges all mirror windows on screen. Drop an `.apk` on MirrorPilot to install it on the selected phones, or any other file to copy it to `/sdcard/Download/`.
- Inside a mirror window: right-click = Back, middle-click = Home, `Ctrl+C`/`Ctrl+V` share the clipboard.

<table>
<tr>
<td width="50%"><img src="docs/assets/screens/all-phones-dark.png" alt="All phones in one window: three demo phones side by side, each with its name, battery and a Pop out button"><br><sub><b>All phones in one window</b>, with <b>Pop out</b> on each phone</sub></td>
<td width="50%"><img src="docs/assets/screens/devices-light.png" alt="Devices page in the light theme with three phones mirroring and the One window button at the top"><br><sub><b>Devices</b>, light theme: three phones mirroring</sub></td>
</tr>
</table>

### Control many phones at once (Group Control)

1. Mirror two or more phones and open **Group Control**.
2. Tick the phones under **Phones in the group**, then **Start controlling together**.
3. Use any of their windows: taps, long presses, swipes, scrolls, Back, Home and typing are repeated on every phone in the group, scaled to each screen and orientation.
4. **Quick keys** (Unlock, Wake, Home, Back, Recent apps), **Tap a button by its text** and **Scroll and turn pages** work on every included phone, mirrored or not.

The input goes through a fast `monkey --port` path (26–39 ms per tap over Wi-Fi in [our tests](#performance)), with `adb shell input` as the fallback.

### Game keys

1. On **Group Control › Game keys**, click **Take screenshot**, pick a kind (**Tap**, **Hold**, **Swipe**, **Direction pad**, **Turbo**), click on the screenshot where it should touch (a swipe: start, then end), then press the key (`Esc` cancels). Drag keys to move them; click one to change it. Or click **Add key**, click a spot in a phone's mirror window and press the key.
2. Turn on **Use game keys**. The switch starts off every time the app opens, so typing is never taken over by surprise.

A direction pad works like a joystick: WASD (or the arrow keys) push a finger from its centre, diagonals too. Game keys use one finger: pressing another game key while a hold key or the pad is down lifts that finger first. Keys you haven't set, and `Ctrl`/`Alt` shortcuts, work as usual. Keep several layouts as **Key sets**. With **controlling together** on, the whole group follows. See the [guide](GUIDE.md#game-keys-keyboard--touch) for details.

<table>
<tr>
<td width="50%"><img src="docs/assets/screens/group-control-dark.png" alt="Group Control page with game keys"><br><sub><b>Group Control</b> and <b>Game keys</b></sub></td>
<td width="50%"><img src="docs/assets/screens/automations-dark.png" alt="Automations page with an If picture shown block, an Else branch and the Picture menu of Add a step open"><br><sub><b>Automations</b> with an <b>If picture shown</b> block and the <b>Picture</b> menu</sub></td>
</tr>
</table>

### Automations without code

1. Open **Automations** and pick a starter, or **New automation**.
2. Tick the phones under **Run on** (saved per automation).
3. Add steps, or click **Record** and use a mirror window; steps appear as you tap, swipe and type.

| Step | What it does |
| :-- | :-- |
| **Unlock** | Wakes the phone, swipes up and enters its saved PIN (skipped when already unlocked). |
| **Website** / **App or game** | Opens a link in Chrome, or an app by package name (**Use app open on phone** fills it in from the phone). |
| **Tap text** / **Tap if shown** / **Wait for text** | Finds a button by its visible label, on any screen size. *Tap if shown* skips quietly when it isn't there (pop-ups). In games and Flutter or Canvas apps, **screenshot: Auto** reads the label from a screenshot with Windows' offline text recognition. |
| **Tap picture** | For buttons without text (icons, game buttons). **Cut out…** takes a screenshot of the first phone and you drag a box around the button. The step waits up to N seconds for it, then taps its centre, also on phones with other screen sizes, and tries a few other sizes when it isn't found at the usual one. **Skip if not seen** makes it optional. **Match** sets how strict it is (Loose, Normal, Strict), **Check colour** (a red button isn't taken for a green one) and **Look in** (whole screen, a half, or around where the picture was cut out). |
| **Watch picture** | For things on screen only briefly (a reward to catch, a button that flashes). Looks for a saved picture many times a second and taps it at once; fastest with the phone's mirror open. **Keep tapping** taps every time it shows until it's been gone for 3 s. Watches for up to an hour; **Stop** ends it at once. Same **Match** menu as Tap picture. |
| **If picture shown** / **If text shown**, **Else**, **End if** | Runs the steps between **If** and **End if** only on the phones where the picture or text shows (it looks for up to 3 s by default); the steps after **Else** run on the other phones. Adding an **If** adds its **End if**; steps inside are indented. Blocks can sit inside each other. A step no phone reaches is skipped, not failed. |
| **Wait until picture gone** | Waits until a picture is no longer on screen (a loading circle, a pop-up that closes by itself). |
| **Tap screen** / **Swipe screen** | At a screen position in % (what **Record** produces). |
| **Scroll**, **Type**, **Key**, **Wait**, **Screenshot** | Page or scroll, type text, press Home/Back/Enter/…, pause, save a PNG per phone. |

Drag a step by its handle to move it (into or out of an If too), untick it to turn it off without deleting it (runs skip it and say so), or use **▶** to **Run this step** or **Run from here** while you build. **Undo** / **Redo** (Ctrl+Z, Ctrl+Y) take back any change.

Set **Repeat** (1–20×) and **Run every** (5–60 min) and click **Run on N phones**. A step that isn't set up yet (no picture, no text) says so in red, and the message at the end says how many steps failed. **Export** and **Import** (paste, or **From file…**) share automations as JSON, with the pictures their steps use inside (Import asks before replacing a picture with the same name). **Pictures** shows every saved picture with a small preview, its size and which automations use it; unused ones are marked, and you can rename one (its steps follow) or delete it (to the Recycle Bin). The same automations run from the command line (`mirrorpilot run`) and for AI agents (`run_automation`).

**History** (top right of the Automations page) keeps every run: from the app, its schedule, the command line or an AI agent. Each run shows who started it, when, how long it took, and for each phone whether it passed, the first step that failed and why, and the screenshots it saved (small pictures; click one to open it). Filter by automation, by phone, or only runs that failed. **Run again** runs it on the same phones, **Open folder** shows its screenshots, and **Copy report** copies a short Markdown report. **Clear history** forgets the runs; the screenshots stay. The history keeps the newest runs up to 1 MB (roughly 800 to 1,500 runs, fewer when runs use many phones).

<table>
<tr>
<td width="50%"><img src="docs/assets/screens/history-dark.png" alt="Automation History: three runs listed, one selected with each phone marked Passed and the screenshot it saved"><br><sub><b>History</b>: every run, each phone's result and screenshots</sub></td>
<td width="50%"><img src="docs/assets/screens/pictures-dark.png" alt="Pictures window: four saved pictures with previews, sizes, which automation uses each, and one marked Not used"><br><sub><b>Pictures</b>: what each saved picture is used by</sub></td>
</tr>
</table>

<details>
<summary><strong>Example: an automation as JSON</strong> (what <b>Export</b> gives you)</summary>

```json
{
  "id": "morning-check",
  "name": "Morning app check",
  "description": "Unlock every phone, open the app, close the promo pop-up if it shows, tap Start and save a screenshot.",
  "repeat": 1,
  "schedule_mins": 60,
  "excluded_serials": [],
  "steps": [
    { "kind": "unlock", "pin": "" },
    { "kind": "launch_app", "package": "com.example.shop" },
    { "kind": "if_text_tap", "query": "Not now", "exact": false },
    { "kind": "tap_image", "image": "start-button", "timeout_secs": 10, "optional": false },
    { "kind": "wait_text", "query": "Welcome", "timeout_secs": 12 },
    { "kind": "screenshot" }
  ]
}
```

Step kinds: `unlock`, `open_url`, `launch_app`, `tap_text`, `if_text_tap`, `wait_text` (these three and `if_text` take `ocr`: `auto`, `always` or `never`, left out = `never`, for also reading the text from a screenshot), `tap_image`, `watch_image` (`timeout_secs`, `optional`, `keep_tapping`; both picture steps also take `min_score` 0.3–0.99 (default 0.80), `check_colour` and `region` `[left, top, right, bottom]` as 0–1 of the screen, each left out when not set), `scroll` (`up`/`down`/`left`/`right`), `tap_pos`, `swipe_pos` (0.0–1.0 of the screen), `type_text`, `press_key` (`HOME`, `BACK`, `ENTER`, …), `wait` (`ms`), `screenshot`, `if_image` (`image`, `wait_secs`, default 3), `if_text` (`query`, `exact`, `wait_secs`), `else`, `end_if`, `wait_image_gone` (`image`, `timeout_secs`, `optional`). An automation's optional `display` (`main` or `second`; left out = whatever the mirror shows) picks the screen its steps act on. Every `if_image` / `if_text` needs its `end_if`, with at most one `else` between them. `tap_image`, `watch_image`, `if_image` and `wait_image_gone` name a picture in the data folder's `pictures` folder, without `.png`. An empty `pin` uses each phone's saved PIN.
</details>

### Camera, second screen and other mirror options

In **Settings › Mirroring**:

| Setting | Effect | Needs |
| :-- | :-- | :-- |
| **Show: Phone screen / Second screen / Camera** | Mirror the screen, open a new virtual display to run apps on without touching the phone's own screen, or show a phone camera. On a second screen, opening apps, screenshots, taps, picture and text steps, Group Control and game keys act on that screen ([details](GUIDE.md#the-second-screen-and-the-rest-of-mirrorpilot)). | scrcpy 3.0+ and Android 10+ (second screen), 2.2+ and Android 12+ (camera) |
| **Second screen size** / **Camera** | Shown under the matching **Show** choice: the second screen's size (same as the phone, 720p, 1080p, 1440p), or the front or back camera. | scrcpy 3.0+ / 2.2+ |
| **Sharper video (H.265)** | Better picture at the same bit rate (not every phone can encode it). | scrcpy 2.0+ |
| **Lock the phone when its window closes** | Turns the phone screen off when you close its mirror. | scrcpy 1.21+ |
| **Type with your PC keyboard** | Real keyboard mode (`--keyboard=uhid`), also for PIN screens. | |
| **Smoother over Wi-Fi** *(on)* | Caps Wi-Fi mirrors at 1024 px and 4 Mbps without audio. | |
| **Reconnect automatically** *(on)* | Reopens a mirror that dropped (for example HyperOS after unlocking). A failure that would only happen again (no H.265, camera busy) isn't retried: the card says why. | |
| **If a phone can't do H.265, use H.264** *(on)* | Switches just that phone to H.264 and remembers it. **Use H.265 again** clears the list. | |
| **Live previews on phone cards** *(Appearance)* | Small, slowly refreshed screen pictures on Devices. Off by default. | |

A switch your scrcpy is too old for is left out (the mirror still opens), and Settings tells you which version you need. The CLI and MCP can pick these for one start without changing Settings (see below).

<table>
<tr>
<td width="50%"><img src="docs/assets/screens/settings-light.png" alt="Settings page in the light theme: theme, live previews, all phones in one window, and mirroring options"><br><sub><b>Settings</b>, light theme</sub></td>
<td width="50%"><img src="docs/assets/screens/ai-agents-dark.png" alt="AI Agents page with an Ask me first request from Claude Desktop to run an automation, with Allow, Allow for 5 minutes and Deny"><br><sub><b>AI Agents</b>: an <b>Ask me first</b> request, permissions</sub></td>
</tr>
</table>

---

## Command line and PowerShell

`mirrorpilot.exe` shares phones, sessions and settings with the app. Every command takes `--json`, prints one JSON object, sets the exit code (0 = ok) and never blocks a pipe, even when it opens mirror windows. Run `mirrorpilot --help` or `mirrorpilot <command> --help` for all options.

| Task | Command |
| :-- | :-- |
| Check the setup (exits 1 if adb or scrcpy is missing) | `mirrorpilot doctor --json` |
| Report for a bug report / newer version out? / install it | `mirrorpilot doctor --report`, `mirrorpilot update-check --json`, `mirrorpilot update` |
| List phones / full status | `mirrorpilot list --json`, `mirrorpilot status --json` |
| Mirror all phones, record each to MP4 | `mirrorpilot start --all --record session.mp4 --json` |
| Camera, second screen, H.265 for this start only | `mirrorpilot start <serial> --show screen\|second-screen\|camera`, `--camera-facing front\|back`, `--display-size 1920x1080`, `--h265`/`--no-h265`, `--lock-on-close`/`--no-lock-on-close` |
| Act on the phone's own screen or its second screen | `--display main\|second` on any command (default: whatever the mirror shows) |
| Arrange and close windows | `mirrorpilot tile --json`, `mirrorpilot stop --all --json` |
| Nickname and encrypted PIN | `mirrorpilot rename <serial> "Desk phone" --json`, `mirrorpilot note <serial> "1234" --json` |
| Wi-Fi | `mirrorpilot wireless <serial> --json`, `mirrorpilot pair 192.168.1.50:37123 123456`, `mirrorpilot connect 192.168.1.50:5555` |
| Same input on every phone | `mirrorpilot broadcast unlock\|tap\|swipe\|key\|text\|click-text\|scroll\|open-url\|launch\|wait-text …` |
| Screenshots, screen contents, logs | `mirrorpilot screenshot <serial> --out s.png`, `mirrorpilot ui-tree <serial>`, `mirrorpilot logcat <serial> -n 80` |
| Apps and files on every phone | `mirrorpilot install-apk app.apk`, `push-file`, `stop-app`, `clear-app` |
| Automations | `mirrorpilot automations --json`, `mirrorpilot run "Morning app check" --json` |
| Saved pictures, and which automations use them | `mirrorpilot pictures --json`, `mirrorpilot pictures rename "Old" "New"`, `mirrorpilot pictures delete "Old" [--force]` |
| Past runs (newest first) and a report of one | `mirrorpilot history [--automation X] [--serial S] [--failed] [--limit N] --json`, `mirrorpilot history --report latest` |
| AI agent pause (Take over) | `mirrorpilot agent-pause on\|off --json` |
| Back up settings, automations, pictures, game keys and agent permissions | `mirrorpilot backup [MirrorPilot.mpbackup] --json` |
| Restore a backup (agent permissions only with `--only …,agents`) | `mirrorpilot restore backup.mpbackup [--only settings,automations,pictures,keys,agents] [--add] --json` |

Add `--serial <serial>` (repeatable) to target specific phones; without it, commands use every online phone.

`mirrorpilot run` is ok (exit code 0) only when every step worked. A failed step doesn't stop the run, but the reply then has `"ok": false` and `failed_steps` (how many failed), and the exit code is 1; without `--json` it prints "Finished 'X' with N failed step(s)." and each failed step with the reason. The agents' `run_automation` tool answers with an error result in that case, with the same report in it.

**Example output** (real output, run against the made-up demo phones in [`scripts/demo/`](scripts/demo/)):

`broadcast` sends one action to every phone and scales positions to each screen (note 1170 on the 1080×2340 phone):

```console
> mirrorpilot broadcast tap 0.5 0.5 --json
{
  "ok": true,
  "results": [
    { "message": "Sent 'input tap 540 1200' to 192.168.1.41:5555", "ok": true, "serial": "192.168.1.41:5555" },
    { "message": "Sent 'input tap 540 1170' to 192.168.1.42:5555", "ok": true, "serial": "192.168.1.42:5555" },
    { "message": "Sent 'input tap 540 1200' to DEMO7F3A21", "ok": true, "serial": "DEMO7F3A21" }
  ]
}
```

<details>
<summary><code>list</code>, <code>doctor</code>, <code>run</code> and a warning</summary>

```console
> mirrorpilot list --json          # one of three phones shown
{
  "devices": [
    {
      "alias": "Bench phone",
      "android_version": "14",
      "battery_charging": false,
      "battery_level": 47,
      "device_name": "sapphire",
      "has_note": false,
      "mirror_pid": null,
      "mirroring": false,
      "model": "Redmi Note 13",
      "online": true,
      "product": "sapphire",
      "screen_size": [1080, 2400],
      "serial": "DEMO7F3A21",
      "state": "device",
      "transport": "usb",
      "transport_id": "3"
    }
  ],
  "ok": true
}

> mirrorpilot doctor --json        # paths shortened
{
  "doctor": {
    "active_mirrors": 0,
    "adb_found": true,
    "adb_path": "...\\platform-tools\\adb.exe",
    "adb_version": "Android Debug Bridge version 1.0.41",
    "agent_paused": true,
    "data_folder": "...\\adb-mirror",
    "data_folder_writable": true,
    "online_devices": 3,
    "recommendations": [],
    "scrcpy_found": true,
    "scrcpy_outdated": false,
    "scrcpy_path": "...\\scrcpy.exe",
    "scrcpy_version": "scrcpy 3.3.1 (demo stand-in)",
    "set_aside_files": [],
    "unauthorized_devices": 0,
    "version": "0.10.1"
  },
  "ok": true
}

> mirrorpilot run "Clean Return Home" --serial DEMO7F3A21 --json      # first 2 of 6 steps shown
{
  "failed_steps": 0,
  "ok": true,
  "report": {
    "automation_name": "Clean Return Home",
    "cancelled": false,
    "completed": true,
    "logs": [
      { "detail": "OK on 1/1 device(s)", "loop_index": 1, "ok": true, "step_index": 0,
        "step_summary": "Unlock (using each phone's saved Note/PIN)" },
      { "detail": "OK on 1/1 device(s)", "loop_index": 1, "ok": true, "step_index": 1,
        "step_summary": "Press HOME" }
    ],
    "steps_executed": 6
  }
}

> mirrorpilot rename FAKE1 "Desk" --json     # with a damaged config.json in the data folder
{"alias":"Desk","ok":true,"serial":"FAKE1","warnings":["Settings file config.json couldn't be read (EOF while parsing an object at line 1 column 34). It was kept as config.json.unreadable-20261211-013147 in the data folder, and default settings are in use."]}
```

Replies without a problem have no `"warnings"` key, so they are identical to ADB Mirror 0.7's.
</details>

<details>
<summary><strong>PowerShell recipes</strong></summary>

```powershell
# Fail fast in CI if no phone is ready
$doc = mirrorpilot doctor --json | ConvertFrom-Json
if (-not $doc.ok) { throw "Phone tools missing: adb=$($doc.doctor.adb_found) scrcpy=$($doc.doctor.scrcpy_found)" }

# Battery report for every phone
(mirrorpilot list --json | ConvertFrom-Json).devices |
    Select-Object serial, alias, model, battery_level, transport | Format-Table

# Install a build on all phones, open it, and screenshot each one
mirrorpilot install-apk .\app-release.apk --json | Out-Null
mirrorpilot broadcast launch com.example.app --json | Out-Null
mirrorpilot broadcast wait-text "Welcome" --timeout 20 --json | Out-Null
foreach ($d in (mirrorpilot list --json | ConvertFrom-Json).devices | Where-Object online) {
    mirrorpilot screenshot $d.serial --out ".\shots\$($d.serial -replace '[:.]','_').png" --json | Out-Null
}

# Run a saved automation and stop on failure
$r = mirrorpilot run "Morning app check" --json | ConvertFrom-Json
if (-not $r.ok) { $r.report.logs | Where-Object { -not $_.ok } | Format-List; exit 1 }
```

[`examples/demo_browser_flow.ps1`](examples/demo_browser_flow.ps1) is a complete multi-phone script.
</details>

---

## AI agents (MCP)

`mirrorpilot mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/) server over stdio with **22 tools**:

- **See:** `list_devices`, `get_status`, `doctor`, `get_ui_tree`, `capture_screenshot` (`inline_image: true` returns the PNG to vision models), `current_app`, `read_logcat`, `list_automations`, `list_pictures` (saved pictures and which automations use them), `list_runs` (past automation runs: who started them, how each phone did, screenshots)
- **Control:** `start_mirror`, `stop_mirror`, `unlock_devices`, `tap_text`, `tap_position`, `scroll`, `type_text`, `press_key`, `open_url`, `launch_app`
- **Install and run:** `install_apk`, `run_automation`

`start_mirror` shows the phone screen unless the agent passes `show: "second_screen"` (with optional `display_size: "1920x1080"`) or `show: "camera"` (with optional `camera_facing: "front"`/`"back"`); `h265` and `lock_on_close` follow Settings unless given. Nothing it picks is saved. When a mirror shows a second screen, the screen tools act on it; they take an optional `display` (`"main"`, `"second"` or `"auto"`, the default), and `list_devices` shows each mirror's `second_screen`.

### Connect your AI app

**Easiest:** open **AI Agents** in MirrorPilot, pick your app, click **Copy**, paste where the page says, then click **Test connection**. The page fills in the full path to `mirrorpilot.exe` for you. By hand (with `mirrorpilot` on your `PATH`):

<details open>
<summary><strong>Claude Desktop</strong>: <code>%APPDATA%\Claude\claude_desktop_config.json</code> (Settings › Developer › Edit Config)</summary>

```json
{
  "mcpServers": {
    "mirrorpilot": {
      "command": "mirrorpilot",
      "args": ["mcp"]
    }
  }
}
```
Quit and reopen Claude afterwards.
</details>

<details>
<summary><strong>Claude Code</strong></summary>

```powershell
claude mcp add --scope user mirrorpilot -- mirrorpilot mcp
```
</details>

<details>
<summary><strong>Cursor</strong>: <code>%USERPROFILE%\.cursor\mcp.json</code> (Settings › MCP › Add new global MCP server)</summary>

```json
{
  "mcpServers": {
    "mirrorpilot": { "command": "mirrorpilot", "args": ["mcp"] }
  }
}
```
</details>

<details>
<summary><strong>OpenAI Codex</strong> (app, CLI and IDE extension): <code>%USERPROFILE%\.codex\config.toml</code></summary>

```toml
[mcp_servers.mirrorpilot]
command = "mirrorpilot"
args = ["mcp"]
```
Restart Codex. ChatGPT itself can't start tools on your PC; use Codex.
</details>

<details>
<summary><strong>Google Antigravity</strong>: agent panel › … › MCP Servers › Manage MCP Servers › View raw config</summary>

```json
{
  "mcpServers": {
    "mirrorpilot": { "command": "mirrorpilot", "args": ["mcp"] }
  }
}
```
</details>

Any other MCP app: the command is `mirrorpilot` with the single argument `mcp`. Configs that still say `"command": "adb-mirror"` keep working.

### You stay in charge

- **Paused by default.** On a new install agents start paused: they can look (list phones, screenshots, screen contents, logs), but every other tool answers `PAUSED_BY_HUMAN` until you click **Let agents continue**. **Take over** (always visible in the left rail) pauses them again instantly. If the pause setting can't be read, agents count as paused.
- **Permissions.** Switches for *Control phones* and *Install apps & run automations*, and an optional list of the only phones agents may touch. Blocked calls answer `NOT_PERMITTED` or `PHONE_NOT_ALLOWED`.
- **Ask me first** (off by default). MirrorPilot shows each action before it happens, with **Allow**, **Deny** and **Allow for 5 minutes**: before every action, or only to control phones, to install apps and run automations, or to open links and apps. Looking is never asked. The prompt shows above every page and the taskbar button flashes when MirrorPilot isn't in front. The agent waits for your answer and then goes on, or gets one of these:
  - `DENIED_BY_HUMAN`: you clicked **Deny**.
  - `APPROVAL_TIMEOUT`: no answer in time (45 s unless you pick another wait, 15 s to 5 min).
  - `APPROVAL_UNAVAILABLE`: MirrorPilot isn't open, so nobody can be asked. The message tells the agent to ask you to open it. It comes back at once.

  Only you can answer, in the MirrorPilot window: no agent tool can approve a request. With the setting off, tools and replies are exactly as before.
- **Failures are errors.** When a tool that acts on phones worked on none of them (the app isn't installed, the text isn't on screen), the agent gets an error starting with `FAILED_ON_ALL_PHONES`, followed by each phone's reason. When it worked on some phones, the reply is a normal one and its `results` say which phones failed.
- **Activity log.** The connected app and every call it made, with phone and result, and how you answered when you were asked. Typed text is logged only as its length.

### Example agent session

You ask Claude: *"Open the Settings app on all my test phones and tell me which Android versions they run."*

1. The agent calls `list_devices` and `get_status` (allowed while paused, so it can see the phones).
2. It calls `launch_app` with `com.android.settings`. While you haven't let agents continue, MirrorPilot refuses with `PAUSED_BY_HUMAN`, and the agent tells you so.
3. You click **Let agents continue** on the AI Agents page. The agent retries, opens Settings on each phone, takes `capture_screenshot` with `inline_image: true` and reads the screens.
4. Something looks wrong? Click **Take over**: the next call is refused at once, and you carry on by hand in the mirror windows. Every step is listed under **Recent activity**.

<details>
<summary><strong>What that looks like on the wire</strong> (real <code>mirrorpilot mcp</code> replies, demo phones)</summary>

Requests (one JSON-RPC message per line on stdin) and the replies, shortened where marked:

```jsonc
// → initialize
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"readme-demo","version":"1"}}}
// ←
{"id":1,"jsonrpc":"2.0","result":{"capabilities":{"tools":{}},"protocolVersion":"2024-11-05","serverInfo":{"name":"mirrorpilot","version":"0.10.1"}}}

// → a "see" tool works while agents are paused
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_devices","arguments":{}}}
// ← (device list shortened)
{"id":2,"jsonrpc":"2.0","result":{"content":[{"text":"{\n  \"devices\": [ … 3 phones … ]\n}","type":"text"}],"isError":false}}

// → a control tool while paused
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"press_key","arguments":{"keycode":"HOME"}}}
// ←
{"id":3,"jsonrpc":"2.0","result":{"content":[{"text":"PAUSED_BY_HUMAN: Human operator has paused AI agent actions in ADB Mirror GUI. Wait until human resumes control.","type":"text"}],"isError":true}}

// … you click "Let agents continue" (or run: mirrorpilot agent-pause off) …
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"press_key","arguments":{"keycode":"HOME"}}}
// ← (one of three results shown)
{"id":4,"jsonrpc":"2.0","result":{"content":[{"text":"{\n  \"results\": [\n    {\n      \"message\": \"Sent 'input keyevent KEYCODE_HOME' to 192.168.1.41:5555\",\n      \"ok\": true, … } … ]\n}","type":"text"}],"isError":false}}
```

The refusal text still says "ADB Mirror GUI" on purpose: MCP replies are kept identical to 0.7 so existing agent prompts and skills keep matching them.
</details>

---

## Configuration and data

Everything stays on your PC. The data folder keeps its ADB Mirror name so upgrades need no migration.

| What | Where |
| :-- | :-- |
| Programs | `%LOCALAPPDATA%\Programs\MirrorPilot\` (`mirrorpilot.exe`, `mirrorpilot-gui.exe`, the `adb-mirror*.exe` launchers, `uninstall.ps1`) |
| Settings, phone nicknames, Wi-Fi addresses, encrypted notes/PINs | `%LOCALAPPDATA%\adb-mirror\config.json` |
| Automations, and the previous version | `…\adb-mirror\automations.json`, `automations.backup.json` |
| Copy of automations that 0.7 can read (only while you use steps 0.7 doesn't know, or a step is turned off) | `…\adb-mirror\automations.for-0.7.json` |
| Saved pictures (for picture steps) / game key sets | `…\adb-mirror\pictures\`, `…\adb-mirror\keymaps.json` |
| Agent pause, permissions, activity log | `…\adb-mirror\agent_pause.json`, `agent_permissions.json`, `agent_activity.jsonl` |
| Ask me first requests and answers (removed once answered) | `…\adb-mirror\agent_approvals\` |
| Automation run history (newest runs up to 1 MB) | `…\adb-mirror\run-history.jsonl` |
| Mirror sessions and per-phone scrcpy logs | `…\adb-mirror\sessions.json`, `…\adb-mirror\logs\<serial>.log` |
| App log (errors, failed starts, finished automation runs; 1 MB, one older copy) | `…\adb-mirror\logs\app.log`, `app.log.1` |
| Crash reports | `…\adb-mirror\logs\crash-<date>-<time>.txt` |
| Window size and theme | `%APPDATA%\ADB Mirror\` |
| Screenshots | `%USERPROFILE%\Pictures\ADB Mirror\` |

| Environment variable | Use |
| :-- | :-- |
| `ADB_PATH`, `SCRCPY_PATH` | Full path to `adb.exe` / `scrcpy.exe` when they aren't on `PATH` or in the usual WinGet folders. |

**Files that can't be read are never overwritten.** If `config.json` or `automations.json` is damaged (or written by a newer version), MirrorPilot renames it to `<name>.unreadable-<date>-<time>` in the data folder, carries on with defaults or the starter automations, and tells you: a banner on **Devices** (with **Open folder**), a `"warnings"` list in `--json` replies and a `Warning:` line on stderr. Fix the JSON and rename it back while MirrorPilot is closed to restore it.

## Upgrading from ADB Mirror

- Run the new `install.ps1`. It removes only ADB Mirror 0.7's program files (`adb-mirror.exe`, `adb-mirror-gui.exe`, `adb-mirror.ico` in the data folder), its shortcuts and its `PATH` entry, then installs MirrorPilot. Your data stays where it is.
- `adb-mirror` and `adb-mirror-gui` are installed as small launchers that start MirrorPilot with the same arguments. Through `adb-mirror` you get the same output, `--json` keys, exit codes and MCP tool names as before (we compared v0.7.0 and the launcher on 22 commands and the MCP tool list and found no differences). Calling it costs one extra process start (about 20 ms).
- A real v0.7.0 `config.json` and `automations.json` load unchanged; this is covered by tests (`tests/fixtures/v0.7.0/`).

> **Going back to 0.7?** ADB Mirror 0.7 can't read the new **Tap picture** step and would replace your whole `automations.json` with its starters. Before running 0.7 again, **Export** your automations, or copy `automations.for-0.7.json` over `automations.json` (it has the picture steps left out).

> **Going back to MirrorPilot 0.8?** 0.8 can't read automations with the new **If** steps or **Wait until picture gone**, and it runs steps you turned off. **Export** your automations first; the [changelog](CHANGELOG.md#090---2026-12-13) lists what else to keep.

## Uninstall

Use **Settings › Apps › MirrorPilot › Uninstall**, or run `uninstall.ps1` in the program folder. It removes the programs, shortcuts and `PATH` entry, and asks before deleting your data (it keeps it unless you type `YES`; pass `-KeepData` or `-RemoveData` to answer in advance). Screenshots are never deleted. The portable version is removed by deleting its folder.

---

## Troubleshooting and FAQ

<details><summary><b>My phone doesn't appear, or shows as "unauthorized".</b></summary>

Unlock the phone and look for **Allow USB debugging?**; tick *Always allow from this computer* and tap **Allow**. No prompt? Replug the cable, try another cable or port (some are charge-only), or turn USB debugging off and on. `mirrorpilot doctor --json` lists what is missing.
</details>

<details><summary><b>I see the screen but taps don't work (Xiaomi / Redmi / POCO).</b></summary>

Also turn on Developer options › **USB debugging (Security settings)**, then restart the phone once. See the [guide](GUIDE.md) for other brands.
</details>

<details><summary><b>The mirror is black on the lock screen.</b></summary>

Android hides PIN and password screens from screen capture on purpose. Save the phone's PIN in MirrorPilot (encrypted) and use **Unlock**, or turn on **Type with your PC keyboard** and type the PIN into the mirror window. Details in the [guide](GUIDE.md#5-why-lockscreen-passwords-show-a-black-screen-and-how-to-handle-it).
</details>

<details><summary><b>Camera, second screen or H.265 does nothing.</b></summary>

These need a newer scrcpy (see the table above); Settings shows the version you need. Update with `winget upgrade Genymobile.scrcpy`, or click **Update scrcpy** on the card. If a phone can't do H.265, MirrorPilot switches it to H.264 by itself (or offers **Try H.264**). If the camera won't open, the card says why (Android 11 or older, in use by another app, or turned off by the privacy switch) and offers **Show screen instead**.
</details>

<details><summary><b>A mirror won't start, or closes at once.</b></summary>

The phone card says why, read from what scrcpy wrote, with a button for the fix. **Open log** (also in the card's **⋯** menu, and in Settings › Diagnostics › **Mirror logs**) shows the whole scrcpy log; the last two starts of each phone are kept in the data folder's `logs` folder. From the command line, `mirrorpilot start <serial> --json` gives the same reason as `error_code`.
</details>

<details><summary><b>Wi-Fi mirroring is laggy.</b></summary>

Keep **Smoother over Wi-Fi** on, use 5 GHz Wi-Fi, or lower the size and frame rate in Settings. Each phone streams about 4 Mbps. More in the [Wi-Fi tips](GUIDE.md#6-how-to-get-the-best-wi-fi-performance--reliability).
</details>

<details><summary><b>A "Tap picture" step doesn't find the button.</b></summary>

Cut out a tighter box around just the button (no changing text or background), from the same screen it should be found on. Raise the wait time for slow screens, or tick **Skip if not seen** for buttons that only sometimes appear. The run log says how close it got ("best match 0.74, needs 0.80"): close to the bar, set **Match** to Loose; when it taps the wrong thing, set it to Strict, turn on **Check colour**, or narrow **Look in**.
</details>

<details><summary><b>MirrorPilot says it couldn't read my settings or automations.</b></summary>

Nothing was deleted. Click **Open folder** on the banner: the old file is there as `config.json.unreadable-…` or `automations.json.unreadable-…`. Fix it (or attach it to a bug report) and rename it back while MirrorPilot is closed. For automations, `automations.backup.json` holds the version before your last save.
</details>

<details><summary><b>Nothing happens when I open MirrorPilot over Remote Desktop.</b></summary>

Up to 0.10.1, the window needs OpenGL 2.0, which many Remote Desktop sessions, virtual machines and PCs without their graphics driver don't have. Newer versions draw it with Direct3D 12 there. On 0.10.1 or older, update (`mirrorpilot update` works without the window) or open MirrorPilot at the PC itself. If no window can be opened at all, MirrorPilot shows a message with the reason: install the graphics driver from the maker of your PC or graphics card.
</details>

<details><summary><b>MirrorPilot closed unexpectedly, or a button stopped working.</b></summary>

MirrorPilot saves a crash report in the data folder's `logs` folder and shows it once on the next start (**Open report**, **Copy report**). Settings › Diagnostics › **Copy report** copies versions, phone counts and the last 50 lines of `logs\app.log`, with serials, names and Wi-Fi addresses replaced; from the command line, `mirrorpilot doctor --report`. Attach both to a [bug report](https://github.com/Kokfu/mirrorpilot/issues/new/choose).
</details>

<details><summary><b>How many phones can it handle?</b></summary>

We measured up to 3 phones. As an estimate, plan on about 70 MiB for the app and adb plus 50–85 MiB per mirrored phone, depending on scrcpy version and size (see [Performance](#performance)), and 4 Mbps of Wi-Fi each. For big benches use powered USB hubs or 5 GHz Wi-Fi, lower the size, or run automations without mirror windows (`mirrorpilot run`).
</details>

<details><summary><b>Can an AI agent do something I didn't allow?</b></summary>

Not through MirrorPilot: while paused, every action is refused, and when allowed, agents are limited by the switches on the AI Agents page. If you find a way around that, please [report it privately](SECURITY.md).
</details>

<details><summary><b>Is my data sent anywhere? Do I need to root the phone?</b></summary>

No and no. There is no account and no telemetry; MirrorPilot only talks to your phones through `adb` on your PC. The one exception is the optional update check (Settings › Updates, off by default; the app asks you once): it only asks GitHub for the latest MirrorPilot and scrcpy version numbers and sends nothing about you or your phones. A new version is only downloaded when you click **Update now**. Logs and crash reports stay in the data folder unless you copy them yourself. USB debugging is enough, and scrcpy leaves nothing installed on the phone.
</details>

---

## How it compares

All four tools below use scrcpy to show and control the phone; MirrorPilot adds a device manager, group control, automations and an AI-agent connection around it. Features come from each project's README (checked 2026-12-11); only MirrorPilot's numbers are our measurements. Sources and method: **[docs/COMPARISON.md](docs/COMPARISON.md)**.

| | **MirrorPilot** | scrcpy | QtScrcpy | Escrcpy |
| :-- | :-: | :-: | :-: | :-: |
| Runs on | Windows x64 | Windows, macOS, Linux | Windows, macOS, Linux | Windows, macOS, Linux |
| Built with | Rust (native) | C / SDL | C++ / Qt | Electron |
| Windows download (per GitHub Releases API) | 4.0 MiB + scrcpy | 10.7 MiB (v5.0.1) | 30.9 MiB (v4.2.1) | 116–162 MiB (v3.3.1) |
| Group control | Yes | No | Yes | Yes |
| Game key mapping | Yes (tap, hold, swipe, direction pad, turbo) | No | Yes | Yes |
| No-code automations | Yes (steps, recorder, schedule) | No | No | Yes (visual workflows) |
| Find and tap by image | Yes | No | No | Yes |
| Camera / virtual display | Yes | Yes | Not listed | Not listed |
| Built-in MCP for AI agents | Yes: 22 tools, paused by default, permissions, log | No | No | In-app copilot built on MCP |
| JSON CLI | Yes | No | No | No |
| License | MIT | Apache-2.0 | Apache-2.0 | Apache-2.0 (some features paid) |

**Where the others are better:**

- **Mac and Linux.** MirrorPilot is Windows-only.
- **Game mapping with several fingers.** MirrorPilot's game keys use one finger at a time (tap, hold, swipe, direction pad, turbo), so you can't move and shoot at the very same moment; QtScrcpy's and Escrcpy's key mapping offer more kinds of mapping.
- **Visual workflow editor and in-app AI.** Escrcpy has both; MirrorPilot uses a step list and outside AI apps over MCP.
- **Maturity.** scrcpy, QtScrcpy and Escrcpy have years of releases and large communities. MirrorPilot is new.

---

## Performance

Every number says how it was measured. Raw data: [`docs/benchmarks/`](docs/benchmarks/).

**Desktop app, v0.8.0 vs ADB Mirror v0.7.0** (simulated: empty profile, no phones; `scripts/Measure-Desktop.ps1`, 6 alternating runs × 9 samples, medians of all 54 samples per build; Windows 11 x64, 2026-12-11). The PC was not idle (16–63% CPU from other apps), so compare the two columns rather than the absolute times. Raw: [`2026-12-11-v0.8.0-desktop.json`](docs/benchmarks/2026-12-11-v0.8.0-desktop.json).

| Metric | ADB Mirror v0.7.0 | MirrorPilot v0.8.0 | Change |
| :--- | :---: | :---: | :---: |
| Programs on disk, in the published release zips (built by CI) | 6.46 MiB (2 files) | 6.62 MiB (4 files, incl. the two `adb-mirror` launchers) | +2.5% |
| Programs on disk, local release builds used for the timings | 5.96 MiB | 6.20 MiB | +4.1% |
| GUI idle private memory | 43.9 MiB | 42.3 MiB | −3.6% |
| GUI idle working set (includes shared graphics pages) | 87.9 MiB | 97.0 MiB | +10% |
| GUI start to responsive window | 302 ms | 285 ms | −5.5% |
| CLI `--version` | 30.9 ms | 31.1 ms | +0.9% |
| Release zip (published) | 2.90 MiB | 2.79 MiB | −4.0% |

**Real devices** (ADB Mirror v0.7.0 with scrcpy 4.1; the mirroring engine is unchanged): 3 phones mirrored over Wi-Fi (OPPO A76 720×1612 Android 13, Huawei nova 2i 1080×2340 Android 10, Xiaomi 11T 1080×2400 Android 14) used 257 MiB private memory in total: 50 MiB GUI + 187 MiB for 3 × scrcpy + 20 MiB adb. A headless `mirrorpilot run` used about 15 MiB.

**Group Control input delay** (real devices over Wi-Fi, ADB Mirror v0.7.0 engine, unchanged since):

| Phone | Fast path (`monkey --port`) | `adb shell input` | Speed-up |
| :--- | :---: | :---: | :---: |
| Xiaomi 11T (Android 14, HyperOS) | 25.8 ms avg | 120.0 ms | 4.7× |
| Huawei nova 2i (Android 10, EMUI) | 34.9 ms avg | 1,228.8 ms | 35.2× |
| OPPO A76 (Android 13, ColorOS) | 39.4 ms avg | 134.2 ms | 3.4× |

**scrcpy 5.0.1 vs 4.1** (real devices over Wi-Fi, max 1024 px, 30 fps, no audio; CPU and private memory of the scrcpy processes that MirrorPilot starts):

| | scrcpy 4.1 | scrcpy 5.0.1 | Change |
| :-- | :-: | :-: | :-: |
| CPU, camera as source, H.264, OPPO A76 / Xiaomi 11T (% of one core) | 21.4 / 22.1 | 8.1 / 6.2 | about −68% |
| CPU, camera, H.265 | 39.3 | 7.2 | about −82% |
| Memory, 2 phones (camera, H.264) | 131 MiB | 162–164 MiB | +24% |
| Memory, 3 phones (lock screen) | 180–182 MiB | 243–244 MiB | +34% |

scrcpy 5.0.1 decodes on the GPU (D3D11VA) by default, so it uses about two-thirds less CPU but 25–35% more memory. All MirrorPilot switches work with both versions.

**New in v0.9.0, compared with v0.8.0 (local release builds, 2026-12-12, alternating old and new on the same PC; details in [`docs/maturity/performance.md`](docs/maturity/performance.md), raw: [`2026-12-12-performance-branch.json`](docs/benchmarks/2026-12-12-performance-branch.json)):**

| Metric | Before | After |
| :--- | :-: | :-: |
| Picture match ("Tap picture", "Watch picture"), 1080×2400 screen, 100×100 picture | 12.8–13.2 ms | 3.0–3.6 ms (about 4× faster) |
| Desktop app waiting for a phone, window minimized | 4.4–4.8% of one CPU core | 0.5% |
| `mirrorpilot broadcast tap` / `current-app`, 3 phones | 13 / 13 adb processes | 7 / 4 adb processes |
| Programs on disk, local release builds (4 files) | 6.31 MiB | 5.81 MiB (−8%) |

Start-up time and idle memory stayed the same (within ±10 ms and −0.6 MiB).

**The seven features added after that** (one window for all phones, pictures manager, editor upgrades, run history, clear mirror failures, Ask me first, second screen everywhere) add 608 KiB to the programs: 6.67 → 7.27 MiB for the 4 local release builds. Idle with 3 made-up phones (3 rounds each, old and new in turn): private memory 45.9–47.2 MiB before and 45.9–46.5 MiB after, the same threads and adb calls. Idle CPU (0.7–3.5% before, 0.9–1.8% after) was within the noise of a busy PC. Nothing new runs until you use it.

**The 0.9.0 release** (2026-12-13): 7.35 MiB of programs (4 files, local release build) and a 3.7 MiB published zip. Start-up and idle memory are unchanged from 0.8.0: with the two versions run in turn on the same idle PC (3 rounds, `scripts/Measure-Desktop.ps1 -Samples 7`), the window was ready in 284–367 ms (0.8.0: 344–515 ms, medians per round) and idle private memory was 42–47 MiB for both. Raw numbers: [`2026-12-13-v0.9.0-desktop.json`](docs/benchmarks/2026-12-13-v0.9.0-desktop.json).

**Estimate, not measured beyond 3 phones:** total memory ≈ 70 MiB (app + adb) + N × 60–85 MiB per mirrored phone at 1024 px (lower on scrcpy 4.x, higher on 5.x), i.e. roughly 0.7–0.9 GiB for 10 phones.

---

## Architecture

```mermaid
flowchart LR
    Human["You"] --> GUI["mirrorpilot-gui.exe<br/>(native Rust / egui)"]
    Agents["AI apps & scripts<br/>(Claude · Cursor · Codex · Antigravity · PowerShell)"] --> CLI["mirrorpilot.exe<br/>(CLI --json & MCP stdio)"]
    Legacy["adb-mirror.exe / adb-mirror-gui.exe<br/>(launchers for old scripts & configs)"] -.-> CLI
    Legacy -.-> GUI

    GUI <--> State["Local data: %LOCALAPPDATA%\adb-mirror\<br/>config.json (DPAPI PINs) · automations.json · keymaps.json<br/>agent_pause.json · agent_permissions.json · agent_activity.jsonl"]
    CLI <--> State

    GUI --> Sync["Group Control & game keys<br/>Win32 hooks → monkey --port TCP<br/>(fallback: adb shell input)"]
    GUI --> Scrcpy["scrcpy windows<br/>one per phone · camera · second screen · --record"]
    CLI --> Scrcpy
    CLI --> ADB["Parallel adb workers<br/>uiautomator · screencap · image match · apk · logcat"]
    GUI --> ADB

    Sync --> Phones["Android phones<br/>(USB & Wi-Fi)"]
    Scrcpy --> Phones
    ADB --> Phones
```

- **One library, two programs.** `src/lib.rs` (devices, mirroring, settings), `automation.rs`, `imagematch.rs` (picture matching), `sync.rs` (Group Control), `keymap.rs`, `mcp.rs` and `agents.rs` are shared by the GUI (`src/bin/mirrorpilot-gui/`, egui) and the CLI (`src/bin/mirrorpilot.rs`, clap).
- **No server, no database.** State is a few JSON files; every write is atomic (temp file + rename), and unreadable files are kept aside, never overwritten.
- **scrcpy does the video.** MirrorPilot starts one scrcpy per phone with the right flags, closes it cleanly (so recordings finish) and reconnects it when the phone drops.
- **The window is drawn with OpenGL**, or with Direct3D 12 (`wgpu`) where Windows only offers OpenGL 1.1, such as many Remote Desktop sessions.
- Dependencies: `eframe`/`egui`, `wgpu`, `clap`, `serde`/`serde_json`, `png` and `windows-sys`. See [CONTRIBUTING.md](CONTRIBUTING.md) for the code map.

## Contributing

Bug reports, ideas and pull requests are welcome. Please read **[CONTRIBUTING.md](CONTRIBUTING.md)** first. Before opening a PR:

```powershell
cargo test --locked --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Screenshots in the docs are taken with made-up phones (`scripts/demo/Start-DemoGui.ps1`); never commit real serials, IP addresses, PINs or screens. Use the [issue forms](https://github.com/Kokfu/mirrorpilot/issues/new/choose) and attach `mirrorpilot doctor --json`.

## Security

PINs and notes are encrypted with Windows DPAPI for your account, agents start paused, and nothing leaves your PC. Please report vulnerabilities privately as described in **[SECURITY.md](SECURITY.md)**, not in public issues.

## License

[MIT](LICENSE) © Kokfu. MirrorPilot is built on [scrcpy](https://github.com/Genymobile/scrcpy) by Genymobile and Google's Android platform tools, and isn't affiliated with either.

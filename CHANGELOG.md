# Changelog

All notable changes to **MirrorPilot** (formerly **ADB Mirror**) are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed
- **MirrorPilot opens in Remote Desktop sessions and on PCs without a graphics driver.** Its window needs OpenGL 2.0, but many Remote Desktop sessions, virtual machines and PCs without their graphics driver only have the OpenGL 1.1 that is part of Windows, so `mirrorpilot-gui.exe` closed at once. It now draws the window with Direct3D 12 there; where OpenGL works, nothing changes. `logs\app.log` says when Direct3D 12 is used.
- **MirrorPilot says why it can't open its window.** If neither OpenGL nor Direct3D 12 works, a message gives both reasons and what to do, instead of nothing happening.

## [0.10.1] - 2026-12-23

### Highlights
- **MirrorPilot opens on a clean Windows PC**, without the Visual C++ Redistributable, and installing it no longer changes the rest of your `PATH`.

### Updating
- **0.10.0 doesn't open on your PC?** It can't update itself then. Paste this into PowerShell instead: `irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex`.

### Fixed
- **MirrorPilot starts on a PC without the Visual C++ Redistributable.** `mirrorpilot.exe`, `mirrorpilot-gui.exe` and the two `adb-mirror` launchers needed `VCRUNTIME140.dll`, which a clean Windows doesn't have, so they didn't open (exit code 0xC0000135). The C runtime is now built into the programs (`.cargo/config.toml`), and the release build stops if one of them needs a C runtime DLL again (`scripts/Test-ExeImports.ps1`).
- **Installing and uninstalling leave the rest of your `PATH` as it was.** `install.ps1` and `uninstall.ps1` wrote back your user `PATH` with variables such as `%USERPROFILE%` replaced by their current values, and as plain text (`REG_SZ`). They now add or remove only MirrorPilot's own folders, and keep your other entries and the value's type. A `PATH` an earlier version already changed isn't changed back.
- **`install.ps1` stops when MirrorPilot can't start on this PC.** It used to say *Done* and leave the version in **Settings › Apps** empty. It now starts the new `mirrorpilot.exe` once before changing anything; if that fails, it says why, installs nothing, keeps the version you have and exits with code 1.

## [0.10.0] - 2026-12-19

### Highlights
- **Update now**: new versions install from inside MirrorPilot, checked against their published SHA-256, while MirrorPilot and its mirrors keep running. `mirrorpilot update` does the same from the command line.
- **Text steps read screenshots** when Android's screen text doesn't have the words (games, Flutter and Canvas apps), with Windows' own offline text recognition.
- **Fixes for redroid and emulators**: apps open where `monkey` won't run, a device without a virtual keyboard keeps its mirror, and AI agents are told when an action worked on no phone.

### Updating from 0.9.0 or older
- Paste this into PowerShell once: `irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex`. It downloads the latest release from GitHub, checks it against its published SHA-256 and runs its `install.ps1`. From this version on, **Update now** does that from inside the app.

### Before you update
- **Going back to 0.9 later?** 0.9 reads automations with the new **screenshot** choice but ignores it (its text steps only use Android's screen text), and drops it if it saves them.

### Added
- **Update now.** When a newer MirrorPilot is out, **Settings › Updates** and the daily check's toast offer **Update now**: it downloads the release zip from github.com/Kokfu/mirrorpilot/releases, installs nothing unless it matches the SHA-256 published with it, and installs it over this copy while MirrorPilot keeps running (mirrors and AI-app connections included). **Restart now** then opens the new version. `mirrorpilot update` (`--json`) does the same from the command line. Works for MirrorPilot installed with `install.ps1`; WinGet and unzipped copies are told how to update instead.
- **One-line updater** for any version, also as a first install: `irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex` (`docs/update.ps1`, also attached to each release).
- **MirrorPilot asks once whether to check for updates.** On the first start after the setup guide, it asks whether to turn on the daily check (still off until you say yes). Settings files get a new `asked_about_updates` key.
- `install.ps1 -Update` updates an install in place while MirrorPilot is running: programs in use are renamed to `<name>.old-<time>` (deleted on the next start or update), and a Desktop shortcut you deleted isn't added back. `uninstall.ps1` also removes those files.
- Each release also has `mirrorpilot-windows-x64.zip` (and its `.sha256`), the same zip without the version in its name, so `https://github.com/Kokfu/mirrorpilot/releases/latest/download/mirrorpilot-windows-x64.zip` is always the newest.
- **Text steps can read a screenshot.** *Tap text*, *Tap if shown*, *Wait for text* and *If text shown* have a new **screenshot** choice: when Android's screen text doesn't have the words (games, Flutter and Canvas apps), MirrorPilot reads them from a screenshot with Windows' own offline text recognition and taps their middle. **Auto** (new steps) reads a screenshot only when Android shows almost no text, so ordinary apps cost nothing extra; **Always** reads one whenever the text isn't found; **Never** is how text steps worked before. Steps saved before keep **Never**. Nothing is downloaded or sent anywhere. Taps found this way say *(read from a screenshot)*.
- It reads in the language of the words you look for (English, Chinese, Japanese or Korean when Windows has that recognition language; otherwise your Windows language). A language Windows can't read yet can be added in **Settings › Time & language › Language & region**.
- `broadcast click-text` and `broadcast wait-text` take `--read-screenshot auto|always|never` (default `auto`), and the MCP tool `tap_text` takes `read_screenshot` (default `"auto"`).

### Fixed
- **Opening an app works on devices whose `monkey` won't run.** The **App or game** step, `mirrorpilot broadcast launch` and the MCP tool `launch_app` opened apps only with Android's `monkey` tool, which refuses to run on some devices (redroid stops with "SYS_KEYS has no physical keys"), so the app never opened. MirrorPilot now tries `am start` when `monkey` fails. A `package/activity` name now opens that screen on the phone's own screen too (it went to `monkey`, which only takes a package). An app that isn't installed is reported in plain words ("no app with that name is installed…") instead of `monkey`'s debug output, and a successful open says "Opened <app> on <phone>".
- **AI agents are told when an action worked on no phone.** A tool that acts on phones answered as a success even when every phone failed, with the failures only inside its `results`, and **Recent activity** showed a tick. It now answers with an error starting with `FAILED_ON_ALL_PHONES`, followed by each phone's reason, and Recent activity says *failed on every phone*. When it worked on some phones, the reply is unchanged.
- **A device that can't make the virtual keyboard no longer loses its mirror.** With **Type with your PC keyboard** on, scrcpy's virtual keyboard (`--keyboard=uhid`) fails on devices without a usable `/dev/uhid` (redroid and some emulators), and the whole mirror stopped. MirrorPilot now recognises this (new `error_code` `keyboard_unsupported`, fix `plain_keyboard`), remembers the device and opens its mirror again with normal typing: in the app, on the command line and for AI agents. **Settings › Mirroring › Devices typing the normal way › Use the PC keyboard again** clears the list. Settings files get a new `plain_keyboard_phones` key, left out while empty.

## [0.9.0] - 2026-12-13

### Highlights
- **All phones in one window**: every mirrored phone, live, in one MirrorPilot window that you can control directly, with **Pop out**, **Put back** and **Separate windows**.
- **Ask me first, for AI agents**: MirrorPilot asks you before an agent acts (every action, or only the kinds you pick), with **Allow**, **Deny** or **Allow for 5 minutes**. Off by default.
- **Automations that decide**: **If picture shown** and **If text shown** with **Else** and **End if**, and **Wait until picture gone**, in a bigger editor with undo and redo, steps you can turn off, drag, or run on their own, and **Add a step** in four menus.
- **Run history**: every run, whoever started it, with each phone's result, the step that failed and its screenshots, and **Run again**.
- **Pictures manager and better picture matching**: see, rename and clean up saved pictures; a **Match** menu for strictness, colour and where to look; and the run log says how close a picture came.
- **Mirror failures say why**, with a button for the fix, H.265 falls back to H.264 per phone, and a **second screen** now works with everything from taps to automations.
- **Back up and restore everything** in one file, plus crash reports, a diagnostics report that hides your serials and addresses, and an optional update check (off by default).

Also 30 security fixes, mostly around what AI agents may do (see *Security*).

### Before you update
- **Going back to 0.8 later?** 0.8 reads automations with the new **Screen** choice but ignores it (it acts on the phone's own screen), and drops it if it saves them.
- **Going back to 0.8 later?** MirrorPilot 0.8 can't read automations that use the new **If** steps or **Wait until picture gone**. It won't lose them (it moves `automations.json` aside in the data folder and starts with its starter automations), but to keep using your automations in 0.8, **Export** them before you go back: the ones without the new steps import into 0.8 again. `automations.for-0.7.json`, written while you use these steps, also opens in 0.8; it leaves out picture steps and whole If blocks.
- **Going back to 0.8 later?** MirrorPilot 0.8 reads `agent_permissions.json` but doesn't know **Ask me first**: while 0.8 runs, agents aren't asked, and if you change an agent switch in 0.8 it saves the file without the setting (turn it on again after you update).
- **Going back to 0.8 later?** MirrorPilot 0.8 reads `keymaps.json` but doesn't know the new swipe, direction pad and turbo keys: it leaves them out, and if you change game keys in 0.8 it saves the file without them. Copy `keymaps.json` somewhere first if you might go back. Tap and hold keys are kept either way.
- **Going back to 0.8 later?** Automation steps you turn off are saved with `"enabled": false`. 0.8 still reads the file (when it has no If steps) but doesn't know the field, so it runs those steps. `automations.for-0.7.json`, which 0.8 can also open, leaves steps that are turned off out, and is now written whenever a step is off.

### Added

#### Mirroring
- **Mirror failures say why.** When scrcpy can't start a mirror, MirrorPilot reads what scrcpy wrote and says the reason in plain words: the phone can't do H.265, the camera needs Android 12 or is in use or turned off, the phone refused a second screen, scrcpy is too old for an option (and which version is needed), scrcpy's files don't match, USB debugging isn't allowed yet, the phone is offline or not found, the PC port was taken, or a Xiaomi phone blocks taps from the PC. The phone card and a message show the reason with a button for the fix (**Try H.264**, **Show screen instead**, **Update scrcpy**) and **Open log**. Auto-reconnect now only reopens real drops (an unplugged cable, a Wi-Fi drop, HyperOS after unlocking, a busy port); a failure that would only happen again stops at once with its reason instead of trying three times.
- **H.265 falls back to H.264 per phone.** When a phone can't do H.265, MirrorPilot switches just that phone to H.264, starts it again and remembers it (**Settings › Mirroring › If a phone can't do H.265, use H.264**, on by default; turn it off to be asked instead). **Phones using H.264 › Use H.265 again** clears the list. Saved in `config.json` as `h264_phones` and `h265_fallback`; older versions ignore both.
- **The last two scrcpy logs per phone are kept**: `logs\<serial>.log` for the latest start and `<serial>.prev.log` for the one before (a log over 256 KB is cut to its last 64 KB when it moves). The first line lists the scrcpy options MirrorPilot used. **Settings › Diagnostics › Mirror logs** shows the end of each phone's latest log and its reason, with **Open latest** and **Open previous**; each card's **⋯** menu has **Open mirror log**.
- **`mirrorpilot start` reports why a start failed.** It waits a moment (until the first picture arrives, at most about 8 s, longer while a busy phone hasn't answered) and, when the mirror stopped, exits with code 1. `--json` gives each result an `error_code` (such as `h265_unsupported`, `camera_unavailable`, `option_unsupported`, `unauthorized`, `port_in_use`) and `fix` (`use_h264`, `show_screen`, `update_scrcpy`), plus the first `error_code` at the top. Without `--json` the reason and the log path go to the error output. **Start all** works the same, checking all phones in one wait.
- **All phones in one window**: **One window** on the Devices page (or **Settings › Appearance › All phones in one window**, off by default) shows every mirrored phone, live, in one MirrorPilot window instead of a window each. Each phone keeps a label with its name, battery and whether it's in the Group Control group, and the phones are arranged to fill the window as it's resized, a phone turned sideways getting a wider place. Click a phone to control it as in its own window: taps, swipes, scrolling, typing, right-click for Back, middle-click for Home and scrcpy's shortcuts. Group Control, game keys and the automation recorder work there too. **Pop out** (or double-click a name) gives a phone its own window again, and **Put back** at the top brings it back in. **Separate windows**, or closing the window, gives every phone its own window again; mirrors keep running. Phones started from the command line or by an AI agent join it, and stopping them works as before. The video is still scrcpy's own (MirrorPilot moves each phone's scrcpy window inside its window, so nothing is decoded twice), and nothing runs until you open it. MirrorPilot 0.8 ignores the new setting.

#### Second screen and camera
- **The second screen works with the rest of MirrorPilot.** When a phone's mirror shows a second screen (**Show: Second screen**), **Launch app**, **Open URL**, taps, swipes, typing, keys, screenshots, **Tap picture**, **Watch picture (fast)**, **If picture shown**, **Tap text**, **Wait for text**, **If text shown**, **Cut out**, live previews, **Group Control** and **game keys** act on that screen instead of the phone's own. MirrorPilot reads the screen's number from scrcpy's log the first time it's needed. Pictures of a second screen are copied from its mirror window (keep it open, not minimised; Android 11 can't take one itself), and text steps first move Android's focus to it with a key that does nothing. Group Control and game keys there use Android's slower `input` (about 0.2–0.8 s per tap instead of 26–39 ms), as the fast input can't pick a screen. **Unlock** stays on the phone's own screen. Checked on an Android 11 emulator.
- **Choose the screen**: an automation's **Screen** choice in its **Run on** row (shown when a phone has a second screen open: **What the mirror shows**, **Phone's own screen**, **Second screen**; JSON `display`, left out unless set), `--display main|second` on every CLI command, and an optional `display` (`auto`, `main`, `second`) on the MCP screen tools. `list_devices` (CLI and MCP) shows each mirror's `second_screen`. Without a second screen open nothing changes.
- **Camera, second screen and H.265 from the command line**: `mirrorpilot start` takes `--show screen|second-screen|camera`, `--h265` / `--no-h265` and `--lock-on-close` / `--no-lock-on-close`. They apply to that start only and don't change Settings; flags you leave out still follow Settings.
- **Which camera, and how big a second screen**: **Settings › Mirroring** shows a **Camera** choice (Phone's pick, Front, Back; scrcpy 2.2+) under **Show: Camera** and a **Second screen size** choice (same as the phone, 720p, 1080p, 1440p; scrcpy 3.0+) under **Show: Second screen**. On the command line: `--camera-facing front|back` and `--display-size 1920x1080` (each side 200 to 4096).
- **AI agents can ask for a camera or second screen**: the MCP `start_mirror` tool takes `show` (`screen`, `second_screen`, `camera`), `h265`, `lock_on_close`, `camera_facing` and `display_size`. Unknown values get a clear error instead of being ignored.

#### Automations
- **A bigger automation editor.** **Undo** and **Redo** (buttons, or **Ctrl+Z** and **Ctrl+Y** / **Ctrl+Shift+Z** when you aren't typing in a box) for every change to an automation, recorded steps too; typing in one box is one step, and each automation keeps its last 50 changes until the app closes. **Turn a step off** with the tick box in front of it: it stays, greyed out, and runs skip it, in the app, in `mirrorpilot run` and in the agents' `run_automation`, with *Turned off: skipped* in the run log (not counted as run). Turning off an If skips its whole block; steps inside an If can be turned off on their own. **▶** on a step has **Run this step** (an If runs with its block) and **Run from here**, once, on the automation's phones; **Stop** works as usual. **Drag a step** by its handle to move it, also into or out of an If block; the arrows still work. In the JSON a step that is off has `"enabled": false`; steps that are on save exactly as before.
- **Conditions in automations**: **If picture shown** and **If text shown** run the steps up to **End if** only on the phones where the picture or text shows (each phone is checked on its own; it looks for up to 3 s by default), and the steps after an optional **Else** run on the other phones. Blocks can sit inside each other, and steps inside a block are indented. Adding an If also adds its End if. A step no phone reaches is logged as skipped, not failed, and **Run** won't start while an If, Else or End if is unmatched (the CLI's `run` and the agents' `run_automation` refuse the same way). **Stop** ends a check at once. JSON kinds `if_image`, `if_text`, `else`, `end_if`.
- **Wait until picture gone** automation step (`wait_image_gone`): waits until a picture is no longer on screen, such as a loading circle or a pop-up that closes by itself.
- **Watch picture (fast)** automation step, for things that are on screen only briefly (a reward to catch, a button that flashes). It looks for a saved picture many times a second and taps it at once. With the phone's mirror open it reads the mirror window and taps through Group Control's fast input: on an Android 11 emulator it looked every 40–60 ms and caught a screen shown for only 0.4 s in 5 of 5 tries, where a "Tap picture" screenshot from a phone over Wi-Fi takes 1.2–4 s. Works with any display scaling. Without a mirror it uses uncompressed adb screenshots, which skip the phone's PNG step (quicker over USB and on emulators, about the same over Wi-Fi), so open the mirror for anything quick. **Keep tapping** taps every time the picture shows (falling or moving things) until it's been gone for 3 seconds. Steps can watch for up to an hour, and **Stop** ends them at once. The run log says how often each phone was looked at.
- **Duplicate step** button on each automation step, and a **Description** field under the automation's name (it was already saved with shared automations, but you couldn't see or edit it).
- **Import from a file**: **From file…** next to the paste box takes an exported automation, or a whole `automations.json` (every automation in it is added).

#### Pictures
- **Pictures manager** (Automations › **Pictures**): every saved picture with a small preview, its size in pixels and on disk, and which automations use it. Pictures no automation uses are marked **Not used**; **Only unused** shows just those and **Delete N unused…** clears them out. **Rename** changes a picture's name and, after asking, every step that uses it. **Delete** first lists the automations that would lose it. Deleted pictures go to the Recycle Bin. Steps that look for a picture that isn't saved are listed under **Missing pictures**. Previews are made only for the rows on screen, at the size shown, and are dropped when the window closes. From the command line: `mirrorpilot pictures [--json]`, `mirrorpilot pictures rename <name> <new name>` and `mirrorpilot pictures delete <name>` (refused while automations use it, unless `--force`). AI agents get a read-only `list_pictures` tool; renaming and deleting stay with you.
- **Export carries the pictures** an automation's steps use, as base64 PNG in a `"pictures"` object at the end of the JSON (with where each was cut out). **Import** saves them, and when a picture with the same name is already saved with something else in it, asks: **Replace**, **Keep both** (saved as `name 2`, and the imported steps use it) or **Keep mine**. Exports without pictures import as before, and MirrorPilot 0.8 imports the new exports too (without the pictures).
- **More robust picture matching** for **Tap picture** and **Watch picture**. A **Match** menu on each step sets how strict it is (**Loose** 0.70, **Normal** 0.80, **Strict** 0.90), **Check colour** (after a match, the mean colour must agree too, so a red button isn't taken for a green one of the same shape) and **Look in** (whole screen, top, bottom, left or right half, or around where the picture was cut out). When a picture isn't found, the run log says how close it got: "not seen on 1 (best match 0.74, needs 0.80)", or that it matched in another colour. Pictures shown a little smaller or bigger than where they were cut (0.8 to 1.25 times) are found too: Tap picture tries those sizes when the usual one misses; Watch picture tries all of them on its first look and one more every 5th look after, which costs it about a fifth more matching time per look (about 2 ms on a 432×960 mirror window). New pictures are saved in colour with a small `<name>.json` that records where they were cut out; pictures cut out with 0.8 still work, but need cutting out again for the colour check. In the JSON the new step fields are `min_score`, `check_colour` and `region`, written only when set, so existing automations save exactly as before and 0.8 still reads them (it ignores the new fields).

#### Run history
- **Automation run history**: every run is kept, whoever started it (you, the app's schedule, `mirrorpilot run` or an AI agent, by name). **Automations › History** lists runs with who started them, when and how long they took; filter by automation, by phone or **Failed or stopped only**. A run's details show each phone's result, how long it took, the first step that failed and its message, and small pictures of the screenshots the run saved. **Run again** (same phones), **Open folder**, **Copy report** (Markdown) and **Clear history**. From the command line: `mirrorpilot history [--automation X] [--serial S] [--failed] [--limit N] [--json]`, `--report <id|latest>` and `--clear`. AI agents get a read-only `list_runs` tool (with `list_pictures`, 22 tools now), which only shows the phones they may use. Runs are kept in a new `run-history.jsonl` in the data folder, newest runs up to 1 MB; a damaged line is skipped. Older versions don't use this file and leave it alone.

#### AI agents
- **Ask me first, for AI agents** (AI Agents page, off by default). With it on, MirrorPilot asks you before an agent acts: before every action, or only to control phones (tap, type, swipe, keys, unlock), to install apps and run automations, or to open links and apps. Looking (lists, status, screenshots, screen contents, logs) is never asked. The request shows at once above every page, with what the agent wants to do and on which phones (typed text only as its number of characters), and MirrorPilot's taskbar button flashes when the window isn't in front. **Allow**, **Deny** or **Allow for 5 minutes** (the same kind of action from the same AI app, without asking; **Ask again now** ends it early). The buttons wait a moment before they work, so a click meant for something else can't answer. With no answer in 45 s (you can pick 15 s to 5 min) the agent is told no. Agents get new refusals: `DENIED_BY_HUMAN`, `APPROVAL_TIMEOUT`, and `APPROVAL_UNAVAILABLE` at once when MirrorPilot isn't open, telling the agent to ask you to open it. Answers show in **Recent activity**. Nothing runs while the setting is off, and agents' tools and replies are exactly as before.
- **AI agents get a clear error code**: MCP `start_mirror` waits the same way, and a failed start for one phone is an error whose text is JSON with `error_code`, `message`, `fix` and `log_path`. With several phones, each result carries them.

#### Game keys
- **More kinds of game keys**: **Swipe** (one key swipes from one spot to another, 200 ms unless you change it), **Direction pad** (WASD or the arrow keys put a finger down at the pad's centre and push it up, down, left, right or diagonally, like a joystick; changing keys moves the finger without lifting it) and **Turbo** (taps a spot again and again while the key is held, every 100 ms unless you change it, 50 ms at the fastest). Group Control phones follow, as with tap and hold keys. Game keys use one finger: pressing another game key while a hold key or the pad is down lifts that finger first, and the pad puts it back when you change direction. They are saved in a new `gestures` list in `keymaps.json`, next to the tap and hold keys.
- **Game keys editor on a phone screenshot** (Group Control › Game keys): **Take screenshot** shows a phone's screen (kept until MirrorPilot closes, not saved), every key is drawn on it (pads as circles, swipes as arrows), and you drag keys to move them, click one to change its kind, key, timing or reach or to remove it, and add any kind by clicking on the picture. Two entries with the same key are marked in red. Without a screenshot it draws the phone outline.

#### Backup, diagnostics and updates
- **Back up and restore everything**: **Settings › Backup** (and `mirrorpilot backup` / `mirrorpilot restore`) saves settings, automations, pictures, game keys and agent permissions to one `.mpbackup` file. Restoring shows what's in the file and lets you pick parts; agent permissions are only restored when you tick them. Automations can replace yours or be added to them (same-name pictures are then kept as `name 2`). Every file a restore replaces is copied to a `before-restore-…` folder in the data folder first. Saved notes and PINs only work on the Windows account that made the backup.
- **Crash reports and an app log.** When something inside MirrorPilot fails, it saves a crash report in the data folder's `logs` folder (version, Windows version, where it failed). On the next start the app says **MirrorPilot closed unexpectedly last time**, once, with **Open report**, **Copy report** and **Dismiss**. A small `logs\app.log` keeps errors you were shown, mirrors that failed to start, finished automation runs and set-aside files (1 MB, then moved to `app.log.1`). It never keeps typed text, PINs, notes or settings.
- **Settings › Diagnostics**: **Copy report** copies the MirrorPilot, adb, scrcpy and Windows versions, setup tips, phone counts and the last 50 log lines for a bug report, with phone serials, names and Wi-Fi addresses replaced. **Open logs folder** opens `logs`. From the command line: `mirrorpilot doctor --report`.
- **`doctor` checks more**: it says when scrcpy is older than 2.0 (and how to update it), lists settings files that couldn't be read and were set aside in the data folder, and checks that MirrorPilot can save files there. New JSON keys `scrcpy_outdated`, `data_folder`, `data_folder_writable` and `set_aside_files`; the existing keys are unchanged.
- **Settings › Phone tools shows the versions** of adb and scrcpy instead of just "Found", and marks a scrcpy that is too old. **Type with your PC keyboard** says when it needs a newer scrcpy (2.4).
- **Optional update check**, off by default: **Settings › Updates › Check for updates once a day**, and **Check now**. It asks GitHub for the latest MirrorPilot and scrcpy version numbers (nothing about you or your phones) and shows "MirrorPilot X.Y.Z is available" with **Open download page**, "You're up to date" or why it couldn't check. Nothing is downloaded or installed. From the command line: `mirrorpilot update-check [--json]`.

### Changed

#### Speed
- **Faster and lighter.** Picture matching is about 4 times faster (3 ms instead of 13 ms on a 1080×2400 screen, with the same results), the app uses about 89% less CPU while it's minimized and waiting for a phone, a tap on 3 phones starts 7 adb processes instead of 13, the automation editor saves when you finish an edit instead of on every keystroke, and the programs are 8% smaller.
- **Quicker screenshots for picture steps.** Over USB, Tap picture, If picture, previews and cutting out a picture now take the phone's screen without making a PNG first: 0.62 s instead of 0.89 s on a 720×1612 phone. Over Wi-Fi they keep using PNGs, and Watch picture (fast) now does too when its mirror window isn't open: a 1080×2400 phone took 6.4 s per look over Wi-Fi before, 1.4 s now. The pixels are the same either way, so pictures match exactly as before.

#### Mirroring and devices
- **`mirrorpilot start` and MCP `start_mirror` take a moment longer** (about 1–3 s per start, all phones at once for Start all) because they now wait to see the mirror running. Before, they answered after 0.2 s and said "Started" even when scrcpy stopped a second later. A start that fails at once is still answered at once.
- **Click a phone card's preview** to open that phone's mirror, or to bring its window to the front when it's already open.
- **Previews show the phone's screen without a play icon on top.** A black preview is labelled **Screen off or protected** (the screen is off, or the app on it blocks screenshots).
- **APK installs and file copies say why a phone failed**, in plain words: "APK installed on 0/3 device(s). R58M…: A newer version of this app is already on the phone. Uninstall it first…" instead of only the count. Covers the common refusals (older version, signed by someone else, not enough space, needs a newer Android, wrong processor type, blocked by the phone, damaged or test-only APK). `mirrorpilot install-apk` prints the same words; `--json` still gives adb's own message.

#### Automations
- **Add a step is four menus instead of 16 buttons**: **Phone** (Unlock, App or game, Website, Key, Scroll, Type), **Text** (Tap text, Tap if shown, Wait for text, If text shown), **Picture** (Tap picture, Watch picture, If picture shown, Wait until picture gone) and **Flow** (Wait, Screenshot, Else, End if). Each entry says in a line what the step does.
- **A step keeps the name of the button that added it**, in sentence case, on its card and in the block warnings: "Unlock" instead of "Wake & Unlock", "App or game" instead of "Open App / Game", "Tap if shown" instead of "If Text -> Tap", "Wait" instead of "Wait / Pause", "Screenshot" instead of "Take Screenshot", "Key" instead of "Press Button", and so on. The run log, History and the `step_summary` of `mirrorpilot run --json` and the agents' `run_automation` follow suit: "Unlock (using each phone's saved Note/PIN)", "Tap 'Skip' if shown", "Scroll down (feed)", "Screenshot on every phone". Scripts that matched the old summary text need the new words; the saved automations' JSON (`kind`) is unchanged.
- **Smaller wording fixes**: the App or game step's **Use Open App** is now **Use app open on phone**; the Pictures window says "1 saved picture" rather than "1 saved picture(s)"; starting mirrors says "Mirroring 3 phones" and mentions phones already running or failed only when there are some; History with no runs yet says how runs get there and hides the filters until there is one.
- **`mirrorpilot run` reports failed steps, and exits with code 1 when any step failed.** Before, it said `"ok": true` and exited 0 as long as the run wasn't stopped, even when steps failed. The JSON reply now has `failed_steps` (how many steps failed) and `"ok"` is `false` when any step failed; the text output says "Finished 'X' with N failed step(s)." and lists each failed step and why. The agents' `run_automation` tool adds `failed_steps` too and answers with an error result (the full report still in it) when steps failed. Scripts that relied on exit code 0 after a run with failed steps must now check the exit code or `failed_steps`.
- **`mirrorpilot run` and the agents' `run_automation` only run an automation the name clearly fits**: its id, its full name (any case), or a part of the name that fits only one. When a part fits several, they list the candidates instead of running the first one found.
- **Run waits until every step is set up**: a Tap or Watch picture step with no picture, a text step with no text, a Website step with no address or an automation with no name shows a red note on the step, and **Run** says which one to fix first.
- **Deleting an automation asks first.**
- **Cut out asks before replacing a picture** that's already saved under that name, and says how many other steps use it (they'll look for the new picture too). **Use another name** picks a free one.

#### AI agents
- **Mirrors started by AI agents show the phone screen** unless the agent asks for something else. Before, MCP `start_mirror` used whatever **Show** was picked in Settings, so an agent could open a camera or second-screen window without meaning to. H.265 and lock-on-close still follow Settings.

#### Command line
- **`mirrorpilot doctor` exits with code 1 when adb or scrcpy is missing**, so scripts can check it without reading the JSON (which already said `"ok": false`). The `adb-mirror` launcher behaves the same.

### Fixed

#### Mirroring
- **Mirror windows leaving All phones in one window come to the front.** **Separate windows** left them behind the MirrorPilot window, so the mirrors looked gone. **Pop out** now puts the phone beside the all-phones window, on the same monitor and wholly on screen, instead of over its **Put back** button; with no room beside it, the phone goes against the screen's edge, below that button.
- **Older scrcpy no longer fails to open a mirror.** The sound, bit-rate and keyboard options are left out when the installed scrcpy is too old for them (scrcpy 1.x failed on every Wi-Fi mirror; the PC keyboard option needs 2.4). With scrcpy 1.x the bit rate is still applied under its old name.
- **Camera needs scrcpy 2.2**, not 2.0: with 2.0 or 2.1 the mirror is now opened on the phone screen instead of failing, and Settings says so. README and GUIDE are corrected.
- **When WinGet has several scrcpy versions installed**, MirrorPilot uses the newest one instead of whichever folder it found first.
- **Phones too old for a mirror setting still open.** Camera (Android 12+), Second screen (Android 10+) and phone sound on the PC (Android 11+) are left out on older phones, with a note, instead of the mirror failing. For example, with Camera on, an Android 10 phone shows its screen.

#### Automations
- **A run with failed steps no longer says "Completed"**: the message now reads "Finished 'X' with N failed step(s)" and shows as an error.
- **Stop now stops a Tap picture step** within a fraction of a second; before, it kept looking for up to its full wait (as much as 120 s).
- The **Skip if not seen** tip said the run stops when a picture doesn't show up; it never did. It now says what the switch really does: whether the step is marked failed. The run carries on either way.
- **An automation that fails inside MirrorPilot no longer stays "running"** with its editor locked; the run ends with an error message and a saved report.
- **Long step rows wrap instead of running under their buttons.** In a narrower window, a Watch picture or Tap picture step's options (Match, Keep tapping, Skip if not seen) slid under the row's ▶ ↑ ↓ Duplicate ✕ buttons. They now go onto a second line when the row runs out of room.
- **Pictures added to the `pictures` folder outside the app show in the steps' picture menus** as soon as you open a menu or the Pictures window. Before, they showed in the Pictures window only, until something was renamed or deleted there or the app restarted.
- **Last run shows the selected automation's own run.** After switching to another automation, the panel kept showing the previous one's steps (and its running step stayed lit in the other automation). Each automation now shows its own last run, or nothing if it hasn't run since MirrorPilot started.

#### AI agents
- **The sidebar's agent card names the AI app that acted.** It took the name from the AI app that connected last and the time from the newest action by any app, so a second app that had done nothing showed as "Second app · last action 9 s ago". The name and time now come from the same action; with no action yet it says which app is connected.
- **The AI Agents page's banner names the AI app that acted**, like the sidebar card: its title named the app that connected last while its "Last: …" line was the newest action by any app. Both now come from the same action.
- **A keypress can no longer answer the next "Ask me first" request.** When a request was answered or ran out of time while you were moving between its buttons with Tab, Shift+Tab could jump to the next request's Deny and Space would deny it. Now nothing on the next request is focused until you click it or Tab to it, and Shift+Tab from nowhere no longer jumps onto the prompt. The same goes for the waiting list on the AI Agents page.

#### Group Control and game keys
- **Game keys and Group Control taps land on target when the mirror window has black bars.** Clicks were measured across the whole window, so after resizing it to another shape than the phone's, taps drifted. They are now measured on the phone's picture, and clicks on the bars are ignored. A game key you placed while the window had bars may need placing again.
- Stopping a leftover fast-input listener on the phone didn't work: the process is named `com.android.commands.monkey`, which `pkill -f 'monkey --port 1080'` never matched.

#### Settings, backups and saving
- **Settings or automations that can't be saved now show an error** saying why (a full disk, a read-only or locked file), instead of being lost without a word.
- **Buttons keep working after a failure in background work.** Before, one failure in the part that talks to the phones made every later button (Mirror, Stop, Refresh, installs) silently do nothing until a restart. Now it shows "Something went wrong: …", saves a report and carries on.
- **Game key sets are no longer lost when `keymaps.json` can't be read.** MirrorPilot used to start with an empty key set and overwrite the file at the next change. Now it keeps the file as `keymaps.json.unreadable-<time>` in the data folder and says so, as it does for settings and automations.
- **Restoring a backup with Add to mine points If picture shown and Wait until picture gone steps at the renamed picture too** when a same-name picture is kept as `name 2`. Before, only Tap picture and Watch picture steps followed the new name.

#### Wording
- Leftover "ADB Mirror" names: the install window now says "Restart MirrorPilot", and the MCP `get_status` description names MirrorPilot. The screenshots folder keeps its old name (`Pictures\ADB Mirror`), and Settings now says why.

### Security

#### AI agents
- **Ask me first covers running automations under Control phones and Open links & apps too.** An automation unlocks, taps, types and opens links, but with only **Control phones** (or only **Open links & apps**) ticked, an agent's `run_automation` went ahead without asking. It now asks whenever **Control phones**, **Open links & apps** or **Install apps & run automations** is ticked.
- **A second "Ask me first" request can't be answered by a double-click.** The buttons' short wait started when a request arrived, so a request waiting behind another one was ready the moment it moved onto the card or up the list. The wait now starts again when a request moves onto the card, when the waiting list changes order, and when the MirrorPilot window comes to the front.
- **Links with a user name before the address are refused for agents** (`https://accounts.google.com@evil.example/` opens evil.example), with `URL_NOT_ALLOWED`. The prompt for `open_url` now shows the site first, so a long link can't push it out of view.
- **Run history shows agents only their own phones.** `list_runs` left other phones out of each run's phone list, but a failed step's message still named them (`serial: why`), and filtering by a phone the agent may not use told it whether that phone took part. Failed steps now leave out what happened on other phones, their serials read "another phone", and asking about a phone that isn't allowed returns no runs.
- **AI agents can save screenshots only inside the screenshots folder.** `capture_screenshot`'s `out_path` used to accept any path, even while agents were paused, so an agent could overwrite any of your files with an image. Other paths now get `OUT_PATH_NOT_ALLOWED`.
- **Pausing AI agents now stops an automation they already started.** Before, an agent's automation kept tapping and typing after you clicked **Take over** until it finished, and an agent could ask for billions of repeats. Now it stops within a moment when you pause agents, turn off "Control phones" or "Install apps & run automations", or untick one of its phones, and Recent activity says why. Agents can repeat an automation at most 100 times, and a **Wait** step stops at once when a run is stopped.
- **AI agents can install apps only from your own drives.** `install_apk` takes only a full path to an `.apk` file on a local drive (like `C:\Users\you\Downloads\app.apk`). Network shares and other paths get `APK_PATH_NOT_ALLOWED`, so an agent can no longer make Windows sign in to another computer and hand over your password hash.
- **Running automations also needs "Control phones".** Automations unlock, tap and type, so with "Control phones" off agents can't run them either. Agents must give an automation's exact name or ID: a blank or partial name used to run the first match, and now gets a list of close names instead.
- **Every AI action shows in Recent activity.** An AI app could hide its actions by calling itself MirrorPilot's connection test. Very long app and tool names are now shortened in the log.
- **"Only these phones" can't be emptied by accident.** No phones ticked means all phones, so the last ticked phone now stays ticked, with a hint to use **Pause** or turn off "Control phones" to block every phone.

#### Backups, imports and pictures
- **A backup from someone else can't change how mirrors start.** Restoring Settings used to bring in the backup's `extra_args`, which go to scrcpy unchanged, so a shared backup could make every mirror record the phone (and its microphone) to a place the sender picked, with no screen in the app to see or undo it. A restore now keeps this PC's own `extra_args` and says when it left the backup's out.
- **Imported and restored automations don't run by themselves.** An automation imported with **From file…** or pasted, or restored from a backup, kept its **Run every** schedule and started on every phone without a click. Imports and restores now turn schedules off and say so; turn one back on with **Run every**.
- **A picture file that claims a huge size no longer crashes MirrorPilot.** A PNG of a few bytes could claim 1,000,000 × 1,000,000 pixels and make MirrorPilot try to reserve a terabyte and close. Pictures larger than 16,384 pixels on a side or 40 million pixels in all are refused before anything is reserved, and a backup or import with such a picture leaves it out instead of saving it (a saved one would have crashed every picture step and the Pictures window).
- **Shared pictures can't exhaust memory.** A picture from someone else's automation could claim a tiny screen size and make **Tap picture** build a picture gigabytes large. The recorded size is now kept in a sensible range, and a picture bigger than the screen is skipped before any work is done.

#### PINs and notes
- **Custom PINs in an automation's Unlock step are encrypted** with Windows DPAPI, like phone PINs. Files from older versions are encrypted when the app opens, and so is `automations.backup.json`. Agents (`list_automations`), `mirrorpilot automations` and **Export** show `(hidden)` instead of the PIN. ADB Mirror 0.7 can't read the encrypted PIN; type it again there if you go back.
- **PINs are never saved unencrypted.** If Windows can't encrypt a phone's PIN or note, MirrorPilot now says so and doesn't save it, instead of writing it in plain text. A note that happens to start with `dpapi:` is now encrypted and reads back correctly.
- **Copied PINs stay on this PC.** **Copy PIN / note** keeps the PIN out of Windows clipboard history (Win+V) and cloud clipboard sync, and clears it after 30 seconds if you haven't copied anything else.
- **Keep PINs out of your shell history.** `mirrorpilot broadcast unlock --pin-stdin` and `mirrorpilot note <serial> --stdin` read the PIN or note from the keyboard or a pipe. The old forms still work, but `--help` warns that PowerShell saves them in its history file.

#### Phones and Group Control
- **Group Control's fast input can't be taken over by another app on the phone.** `monkey --port` listens on the phone's 127.0.0.1 without a password and serves whichever client connects first. MirrorPilot now notices when another client got there first, ends that session, switches the phone to the slower `adb shell input` until the next restart, and shows a warning.
- **Group Control's fast input closes when MirrorPilot closes.** Its adb connection, local port and the input service on the phone used to stay open after you quit, and any app on the phone or program on the PC could then tap and type on it without a password. Closing the app now ends all three, and anything a crash left behind is cleaned up the next time Group Control starts.
- **Fast input uses an unpredictable port and never takes over a busy one.** If no port is free, that phone uses the slower input instead of borrowing another phone's connection.
- **Screen text no longer stays on the phone.** Reading the screen for **Tap text**, **Wait for text** or an agent's UI tree used one fixed file on the phone that was never deleted. Each read now uses its own file and deletes it straight away, and runs at the same time no longer read each other's screens.
- **Wi-Fi setup checks the phone's address.** **Switch to Wi-Fi** only accepts a real IPv4 address from the phone.
- **Tighter input checks.** App names can't start with `-`, typed text turns tabs into spaces and drops other control characters, and positions from unusual screen layouts can't overflow.

#### Reports and logs
- **Copy report leaves out more of what could identify you.** It used to replace only the serials and Wi-Fi addresses MirrorPilot knew at that moment, letter for letter, so an old phone's serial, a pairing or **Connect** address, a Wi-Fi phone's network name (`adb-…._adb-tls-connect._tcp`) or an IPv6 address could end up in your bug report. Now every IPv4 and IPv6 address (with its port) becomes `address N`, those network names and the serials in your run history and on the H.264 list become `phone N`, and letter case no longer matters. The same phone or address keeps one number throughout. Version numbers such as `36.0.0` stay.
- **Crash reports leave out addresses and your user folder.** A crash report saved the panic message as it was, and its **Copy report** copied the file unchanged. Addresses, phone network names and your profile folders are now replaced before the report is saved, and **Copy report** also replaces phone serials and names, like the diagnostics report. Text in backticks (`` `…` ``) is now left out of the app log like other quoted text, and a quote written as `\"` inside a message no longer ends the hidden part early.

#### Your PC
- **adb is never run from the current folder.** Empty or relative entries in `PATH` (and in `LOCALAPPDATA`) are skipped when looking for adb and scrcpy, so an `adb.exe` planted in a folder an AI app was started in can't be picked up. The data folder ignores an empty or relative `LOCALAPPDATA` too, and on Linux and macOS it's now `~/.local/share/adb-mirror` instead of the shared temp folder.
- **Stopping a mirror can't close the wrong program.** If Windows can't say which program now has a mirror's old process ID, MirrorPilot leaves it alone.
- **The uninstaller only deletes MirrorPilot's own data.** `uninstall.ps1 -RemoveData` refuses a `-DataDir` or `-WindowStateDir` that isn't a MirrorPilot data folder inside `%LOCALAPPDATA%` or `%APPDATA%`, before changing anything.
- **SECURITY.md describes the update check and the limit of Ask me first.** The optional update check (off by default) asks GitHub for the latest MirrorPilot and scrcpy version numbers; beyond what any web request shows (your IP address), it sends nothing about you or your phones. **Ask me first** guards against agents that can only use MirrorPilot's tools; an AI app with its own file or shell tools (Claude Code, Cursor) runs as you and could answer for itself.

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

[Unreleased]: https://github.com/Kokfu/mirrorpilot/compare/v0.10.1...HEAD
[0.10.1]: https://github.com/Kokfu/mirrorpilot/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/Kokfu/mirrorpilot/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/Kokfu/mirrorpilot/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Kokfu/mirrorpilot/releases/tag/v0.3.0

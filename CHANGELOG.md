# Changelog

All notable changes to **MirrorPilot** (formerly **ADB Mirror**) are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Before you update
- **Going back to 0.8 later?** 0.8 reads automations with the new **Screen** choice but ignores it (it acts on the phone's own screen), and drops it if it saves them.
- **Going back to 0.8 later?** MirrorPilot 0.8 can't read automations that use the new **If** steps or **Wait until picture gone**. It won't lose them (it moves `automations.json` aside in the data folder and starts with its starter automations), but to keep using your automations in 0.8, **Export** them before you go back: the ones without the new steps import into 0.8 again. `automations.for-0.7.json`, written while you use these steps, also opens in 0.8; it leaves out picture steps and whole If blocks.
- **Going back to 0.8 later?** MirrorPilot 0.8 reads `agent_permissions.json` but doesn't know **Ask me first**: while 0.8 runs, agents aren't asked, and if you change an agent switch in 0.8 it saves the file without the setting (turn it on again after you update).
- **Going back to 0.8 later?** MirrorPilot 0.8 reads `keymaps.json` but doesn't know the new swipe, direction pad and turbo keys: it leaves them out, and if you change game keys in 0.8 it saves the file without them. Copy `keymaps.json` somewhere first if you might go back. Tap and hold keys are kept either way.

### Added
- **Mirror failures say why.** When scrcpy can't start a mirror, MirrorPilot reads what scrcpy wrote and says the reason in plain words: the phone can't do H.265, the camera needs Android 12 or is in use or turned off, the phone refused a second screen, scrcpy is too old for an option (and which version is needed), scrcpy's files don't match, USB debugging isn't allowed yet, the phone is offline or not found, the PC port was taken, or a Xiaomi phone blocks taps from the PC. The phone card and a message show the reason with a button for the fix (**Try H.264**, **Show screen instead**, **Update scrcpy**) and **Open log**. Auto-reconnect now only reopens real drops (an unplugged cable, a Wi-Fi drop, HyperOS after unlocking, a busy port); a failure that would only happen again stops at once with its reason instead of trying three times.
- **H.265 falls back to H.264 per phone.** When a phone can't do H.265, MirrorPilot switches just that phone to H.264, starts it again and remembers it (**Settings › Mirroring › If a phone can't do H.265, use H.264**, on by default; turn it off to be asked instead). **Phones using H.264 › Use H.265 again** clears the list. Saved in `config.json` as `h264_phones` and `h265_fallback`; older versions ignore both.
- **The last two scrcpy logs per phone are kept**: `logs\<serial>.log` for the latest start and `<serial>.prev.log` for the one before (a log over 256 KB is cut to its last 64 KB when it moves). The first line lists the scrcpy options MirrorPilot used. **Settings › Diagnostics › Mirror logs** shows the end of each phone's latest log and its reason, with **Open latest** and **Open previous**; each card's **⋯** menu has **Open mirror log**.
- **`mirrorpilot start` reports why a start failed.** It waits a moment (until the first picture arrives, at most about 8 s, longer while a busy phone hasn't answered) and, when the mirror stopped, exits with code 1. `--json` gives each result an `error_code` (such as `h265_unsupported`, `camera_unavailable`, `option_unsupported`, `unauthorized`, `port_in_use`) and `fix` (`use_h264`, `show_screen`, `update_scrcpy`), plus the first `error_code` at the top. Without `--json` the reason and the log path go to the error output. **Start all** works the same, checking all phones in one wait.
- **AI agents get a clear error code**: MCP `start_mirror` waits the same way, and a failed start for one phone is an error whose text is JSON with `error_code`, `message`, `fix` and `log_path`. With several phones, each result carries them.
- **All phones in one window**: **One window** on the Devices page (or **Settings › Appearance › All phones in one window**, off by default) shows every mirrored phone, live, in one MirrorPilot window instead of a window each. Each phone keeps a label with its name, battery and whether it's in the Group Control group, and the phones are arranged to fill the window as it's resized, a phone turned sideways getting a wider place. Click a phone to control it as in its own window: taps, swipes, scrolling, typing, right-click for Back, middle-click for Home and scrcpy's shortcuts. Group Control, game keys and the automation recorder work there too. **Pop out** (or double-click a name) gives a phone its own window again, and **Put back** at the top brings it back in. **Separate windows**, or closing the window, gives every phone its own window again; mirrors keep running. Phones started from the command line or by an AI agent join it, and stopping them works as before. The video is still scrcpy's own (MirrorPilot moves each phone's scrcpy window inside its window, so nothing is decoded twice), and nothing runs until you open it. MirrorPilot 0.8 ignores the new setting.
- **Ask me first, for AI agents** (AI Agents page, off by default). With it on, MirrorPilot asks you before an agent acts: before every action, or only to control phones (tap, type, swipe, keys, unlock), to install apps and run automations, or to open links and apps. Looking (lists, status, screenshots, screen contents, logs) is never asked. The request shows at once above every page, with what the agent wants to do and on which phones (typed text only as its number of characters), and MirrorPilot's taskbar button flashes when the window isn't in front. **Allow**, **Deny** or **Allow for 5 minutes** (the same kind of action from the same AI app, without asking; **Ask again now** ends it early). The buttons wait a moment before they work, so a click meant for something else can't answer. With no answer in 45 s (you can pick 15 s to 5 min) the agent is told no. Agents get new refusals: `DENIED_BY_HUMAN`, `APPROVAL_TIMEOUT`, and `APPROVAL_UNAVAILABLE` at once when MirrorPilot isn't open, telling the agent to ask you to open it. Answers show in **Recent activity**. Nothing runs while the setting is off, and agents' tools and replies are exactly as before.
- **Conditions in automations**: **If picture shown** and **If text shown** run the steps up to **End if** only on the phones where the picture or text shows (each phone is checked on its own; it looks for up to 3 s by default), and the steps after an optional **Else** run on the other phones. Blocks can sit inside each other, and steps inside a block are indented. Adding an If also adds its End if. A step no phone reaches is logged as skipped, not failed, and **Run** won't start while an If, Else or End if is unmatched (the CLI's `run` and the agents' `run_automation` refuse the same way). **Stop** ends a check at once. JSON kinds `if_image`, `if_text`, `else`, `end_if`.
- **Wait until picture gone** automation step (`wait_image_gone`): waits until a picture is no longer on screen, such as a loading circle or a pop-up that closes by itself.
- **More robust picture matching** for **Tap picture** and **Watch picture**. A **Match** menu on each step sets how strict it is (**Loose** 0.70, **Normal** 0.80, **Strict** 0.90), **Check colour** (after a match, the mean colour must agree too, so a red button isn't taken for a green one of the same shape) and **Look in** (whole screen, top, bottom, left or right half, or around where the picture was cut out). When a picture isn't found, the run log says how close it got: "not seen on 1 (best match 0.74, needs 0.80)", or that it matched in another colour. Pictures shown a little smaller or bigger than where they were cut (0.8 to 1.25 times) are found too: Tap picture tries those sizes when the usual one misses; Watch picture tries all of them on its first look and one more every 5th look after, which costs it about a fifth more matching time per look (about 2 ms on a 432×960 mirror window). New pictures are saved in colour with a small `<name>.json` that records where they were cut out; pictures cut out with 0.8 still work, but need cutting out again for the colour check. In the JSON the new step fields are `min_score`, `check_colour` and `region`, written only when set, so existing automations save exactly as before and 0.8 still reads them (it ignores the new fields).
- **More kinds of game keys**: **Swipe** (one key swipes from one spot to another, 200 ms unless you change it), **Direction pad** (WASD or the arrow keys put a finger down at the pad's centre and push it up, down, left, right or diagonally, like a joystick; changing keys moves the finger without lifting it) and **Turbo** (taps a spot again and again while the key is held, every 100 ms unless you change it, 50 ms at the fastest). Group Control phones follow, as with tap and hold keys. Game keys use one finger: pressing another game key while a hold key or the pad is down lifts that finger first, and the pad puts it back when you change direction. They are saved in a new `gestures` list in `keymaps.json`, next to the tap and hold keys.
- **Game keys editor on a phone screenshot** (Group Control › Game keys): **Take screenshot** shows a phone's screen (kept until MirrorPilot closes, not saved), every key is drawn on it (pads as circles, swipes as arrows), and you drag keys to move them, click one to change its kind, key, timing or reach or to remove it, and add any kind by clicking on the picture. Two entries with the same key are marked in red. Without a screenshot it draws the phone outline.
- **Watch picture (fast)** automation step, for things that are on screen only briefly (a reward to catch, a button that flashes). It looks for a saved picture many times a second and taps it at once. With the phone's mirror open it reads the mirror window and taps through Group Control's fast input: on an Android 11 emulator it looked every 40–60 ms and caught a screen shown for only 0.4 s in 5 of 5 tries, where a "Tap picture" screenshot from a phone over Wi-Fi takes 1.2–4 s. Works with any display scaling. Without a mirror it uses uncompressed adb screenshots, which skip the phone's PNG step (quicker over USB and on emulators, about the same over Wi-Fi), so open the mirror for anything quick. **Keep tapping** taps every time the picture shows (falling or moving things) until it's been gone for 3 seconds. Steps can watch for up to an hour, and **Stop** ends them at once. The run log says how often each phone was looked at.
- **`doctor` checks more**: it says when scrcpy is older than 2.0 (and how to update it), lists settings files that couldn't be read and were set aside in the data folder, and checks that MirrorPilot can save files there. New JSON keys `scrcpy_outdated`, `data_folder`, `data_folder_writable` and `set_aside_files`; the existing keys are unchanged.
- **Settings › Phone tools shows the versions** of adb and scrcpy instead of just "Found", and marks a scrcpy that is too old. **Type with your PC keyboard** says when it needs a newer scrcpy (2.4).
- **The second screen works with the rest of MirrorPilot.** When a phone's mirror shows a second screen (**Show: Second screen**), **Launch app**, **Open URL**, taps, swipes, typing, keys, screenshots, **Tap picture**, **Watch picture (fast)**, **If picture shown**, **Tap text**, **Wait for text**, **If text shown**, **Cut out**, live previews, **Group Control** and **game keys** act on that screen instead of the phone's own. MirrorPilot reads the screen's number from scrcpy's log the first time it's needed. Pictures of a second screen are copied from its mirror window (keep it open, not minimised; Android 11 can't take one itself), and text steps first move Android's focus to it with a key that does nothing. Group Control and game keys there use Android's slower `input` (about 0.2–0.8 s per tap instead of 26–39 ms), as the fast input can't pick a screen. **Unlock** stays on the phone's own screen. Checked on an Android 11 emulator.
- **Choose the screen**: an automation's **Screen** choice in its **Run on** row (shown when a phone has a second screen open: **What the mirror shows**, **Phone's own screen**, **Second screen**; JSON `display`, left out unless set), `--display main|second` on every CLI command, and an optional `display` (`auto`, `main`, `second`) on the MCP screen tools. `list_devices` (CLI and MCP) shows each mirror's `second_screen`. Without a second screen open nothing changes.
- **Camera, second screen and H.265 from the command line**: `mirrorpilot start` takes `--show screen|second-screen|camera`, `--h265` / `--no-h265` and `--lock-on-close` / `--no-lock-on-close`. They apply to that start only and don't change Settings; flags you leave out still follow Settings.
- **Which camera, and how big a second screen**: **Settings › Mirroring** shows a **Camera** choice (Phone's pick, Front, Back; scrcpy 2.2+) under **Show: Camera** and a **Second screen size** choice (same as the phone, 720p, 1080p, 1440p; scrcpy 3.0+) under **Show: Second screen**. On the command line: `--camera-facing front|back` and `--display-size 1920x1080` (each side 200 to 4096).
- **AI agents can ask for a camera or second screen**: the MCP `start_mirror` tool takes `show` (`screen`, `second_screen`, `camera`), `h265`, `lock_on_close`, `camera_facing` and `display_size`. Unknown values get a clear error instead of being ignored.
- **Duplicate step** button on each automation step, and a **Description** field under the automation's name (it was already saved with shared automations, but you couldn't see or edit it).
- **Import from a file**: **From file…** next to the paste box takes an exported automation, or a whole `automations.json` (every automation in it is added).
- **Back up and restore everything**: **Settings › Backup** (and `mirrorpilot backup` / `mirrorpilot restore`) saves settings, automations, pictures, game keys and agent permissions to one `.mpbackup` file. Restoring shows what's in the file and lets you pick parts; agent permissions are only restored when you tick them. Automations can replace yours or be added to them (same-name pictures are then kept as `name 2`). Every file a restore replaces is copied to a `before-restore-…` folder in the data folder first. Saved notes and PINs only work on the Windows account that made the backup.
- **Crash reports and an app log.** When something inside MirrorPilot fails, it saves a crash report in the data folder's `logs` folder (version, Windows version, where it failed). On the next start the app says **MirrorPilot closed unexpectedly last time**, once, with **Open report**, **Copy report** and **Dismiss**. A small `logs\app.log` keeps errors you were shown, mirrors that failed to start, finished automation runs and set-aside files (1 MB, then moved to `app.log.1`). It never keeps typed text, PINs, notes or settings.
- **Settings › Diagnostics**: **Copy report** copies the MirrorPilot, adb, scrcpy and Windows versions, setup tips, phone counts and the last 50 log lines for a bug report, with phone serials, names and Wi-Fi addresses replaced. **Open logs folder** opens `logs`. From the command line: `mirrorpilot doctor --report`.
- **Optional update check**, off by default: **Settings › Updates › Check for updates once a day**, and **Check now**. It asks GitHub for the latest MirrorPilot and scrcpy version numbers (nothing about you or your phones) and shows "MirrorPilot X.Y.Z is available" with **Open download page**, "You're up to date" or why it couldn't check. Nothing is downloaded or installed. From the command line: `mirrorpilot update-check [--json]`.

### Changed
- **`mirrorpilot start` and MCP `start_mirror` take a moment longer** (about 1–3 s per start, all phones at once for Start all) because they now wait to see the mirror running. Before, they answered after 0.2 s and said "Started" even when scrcpy stopped a second later. A start that fails at once is still answered at once.
- **Faster and lighter.** Picture matching is about 4 times faster (3 ms instead of 13 ms on a 1080×2400 screen, with the same results), the app uses about 89% less CPU while it's minimized and waiting for a phone, a tap on 3 phones starts 7 adb processes instead of 13, the automation editor saves when you finish an edit instead of on every keystroke, and the programs are 8% smaller.
- **Quicker screenshots for picture steps.** Over USB, Tap picture, If picture, previews and cutting out a picture now take the phone's screen without making a PNG first: 0.62 s instead of 0.89 s on a 720×1612 phone. Over Wi-Fi they keep using PNGs, and Watch picture (fast) now does too when its mirror window isn't open: a 1080×2400 phone took 6.4 s per look over Wi-Fi before, 1.4 s now. The pixels are the same either way, so pictures match exactly as before.
- **`mirrorpilot run` reports failed steps, and exits with code 1 when any step failed.** Before, it said `"ok": true` and exited 0 as long as the run wasn't stopped, even when steps failed. The JSON reply now has `failed_steps` (how many steps failed) and `"ok"` is `false` when any step failed; the text output says "Finished 'X' with N failed step(s)." and lists each failed step and why. The agents' `run_automation` tool adds `failed_steps` too and answers with an error result (the full report still in it) when steps failed. Scripts that relied on exit code 0 after a run with failed steps must now check the exit code or `failed_steps`.
- **`mirrorpilot doctor` exits with code 1 when adb or scrcpy is missing**, so scripts can check it without reading the JSON (which already said `"ok": false`). The `adb-mirror` launcher behaves the same.
- **Mirrors started by AI agents show the phone screen** unless the agent asks for something else. Before, MCP `start_mirror` used whatever **Show** was picked in Settings, so an agent could open a camera or second-screen window without meaning to. H.265 and lock-on-close still follow Settings.
- **`mirrorpilot run` and the agents' `run_automation` only run an automation the name clearly fits**: its id, its full name (any case), or a part of the name that fits only one. When a part fits several, they list the candidates instead of running the first one found.
- **Run waits until every step is set up**: a Tap or Watch picture step with no picture, a text step with no text, a Website step with no address or an automation with no name shows a red note on the step, and **Run** says which one to fix first.
- **Deleting an automation asks first.**
- **Cut out asks before replacing a picture** that's already saved under that name, and says how many other steps use it (they'll look for the new picture too). **Use another name** picks a free one.
- **Click a phone card's preview** to open that phone's mirror, or to bring its window to the front when it's already open.
- **Previews show the phone's screen without a play icon on top.** A black preview is labelled **Screen off or protected** (the screen is off, or the app on it blocks screenshots).
- **APK installs and file copies say why a phone failed**, in plain words: "APK installed on 0/3 device(s). R58M…: A newer version of this app is already on the phone. Uninstall it first…" instead of only the count. Covers the common refusals (older version, signed by someone else, not enough space, needs a newer Android, wrong processor type, blocked by the phone, damaged or test-only APK). `mirrorpilot install-apk` prints the same words; `--json` still gives adb's own message.

### Fixed
- **Game key sets are no longer lost when `keymaps.json` can't be read.** MirrorPilot used to start with an empty key set and overwrite the file at the next change. Now it keeps the file as `keymaps.json.unreadable-<time>` in the data folder and says so, as it does for settings and automations.
- **Older scrcpy no longer fails to open a mirror.** The sound, bit-rate and keyboard options are left out when the installed scrcpy is too old for them (scrcpy 1.x failed on every Wi-Fi mirror; the PC keyboard option needs 2.4). With scrcpy 1.x the bit rate is still applied under its old name.
- **Camera needs scrcpy 2.2**, not 2.0: with 2.0 or 2.1 the mirror is now opened on the phone screen instead of failing, and Settings says so. README and GUIDE are corrected.
- **When WinGet has several scrcpy versions installed**, MirrorPilot uses the newest one instead of whichever folder it found first.
- Leftover "ADB Mirror" names: the install window now says "Restart MirrorPilot", and the MCP `get_status` description names MirrorPilot. The screenshots folder keeps its old name (`Pictures\ADB Mirror`), and Settings now says why.
- **A run with failed steps no longer says "Completed"**: the message now reads "Finished 'X' with N failed step(s)" and shows as an error.
- **Stop now stops a Tap picture step** within a fraction of a second; before, it kept looking for up to its full wait (as much as 120 s).
- The **Skip if not seen** tip said the run stops when a picture doesn't show up; it never did. It now says what the switch really does: whether the step is marked failed. The run carries on either way.
- **Game keys and Group Control taps land on target when the mirror window has black bars.** Clicks were measured across the whole window, so after resizing it to another shape than the phone's, taps drifted. They are now measured on the phone's picture, and clicks on the bars are ignored. A game key you placed while the window had bars may need placing again.
- **Settings or automations that can't be saved now show an error** saying why (a full disk, a read-only or locked file), instead of being lost without a word.
- **Buttons keep working after a failure in background work.** Before, one failure in the part that talks to the phones made every later button (Mirror, Stop, Refresh, installs) silently do nothing until a restart. Now it shows "Something went wrong: …", saves a report and carries on.
- **An automation that fails inside MirrorPilot no longer stays "running"** with its editor locked; the run ends with an error message and a saved report.
- **Phones too old for a mirror setting still open.** Camera (Android 12+), Second screen (Android 10+) and phone sound on the PC (Android 11+) are left out on older phones, with a note, instead of the mirror failing. For example, with Camera on, an Android 10 phone shows its screen.
- Stopping a leftover fast-input listener on the phone didn't work: the process is named `com.android.commands.monkey`, which `pkill -f 'monkey --port 1080'` never matched.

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

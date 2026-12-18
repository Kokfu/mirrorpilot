# MirrorPilot: User & Agent Guide

**MirrorPilot** (formerly **ADB Mirror**) is a small native Windows app and command-line tool built on `scrcpy` and `adb`. It mirrors and controls one or many Android phones at once, repeats your actions on several phones together (**Group Control**), runs no-code **Automations**, and gives AI apps a supervised MCP server. The GUI and the CLI share the same phones, sessions and settings.

> **Coming from ADB Mirror?** Nothing to migrate: MirrorPilot reads the same data folder (`%LOCALAPPDATA%\adb-mirror`). The old `adb-mirror` and `adb-mirror-gui` commands still work and behave exactly as before; new setups should use `mirrorpilot`.

---

## 1. Quick Start (No Commands Needed)

1. Open **MirrorPilot** from the Start menu or the Desktop shortcut.
2. On a new install, the **setup guide** walks you through four steps: get the phone tools (one click installs `scrcpy` and `adb` via WinGet), turn on **USB debugging** (with tips per brand), connect, and see your screen. Reopen it any time from **Settings › Show the setup guide**.
3. Phones appear on the **Devices** page on their own (refreshed every 2 seconds).
4. Click **`Mirror`** on a phone, or **`Mirror all`** at the top to open every ready phone at once.

> **Tip:** in **Settings › Mirroring**, turn on **Mirror every phone when MirrorPilot starts** to open all phones automatically.

---

## 2. The Window

The left rail has five pages: **Devices**, **Group Control**, **Automations**, **AI Agents** and **Settings**. Below it, the agent card shows whether AI apps may control your phones, with a **`Take over`** button that pauses them at once.

### Devices
| Control | What it does |
| :--- | :--- |
| **`Mirror all`** / **`Stop all`** | Open a mirror window for every ready phone, or close every mirror window (closing cleanly, so recordings are finished). |
| **`One window`** / **`Separate windows`** | Show every mirrored phone together in one window, or give each its own window again. See [All phones in one window](#all-phones-in-one-window). |
| **`Add device`** | Connect over Wi-Fi: switch a plugged-in phone to Wi-Fi, type an address, reconnect to a phone you used before, or pair an Android 11+ phone with a code. |
| **Phone card** | Name (click to rename; empty resets to the model), battery, connection, and **`Mirror`** / **`Stop`**. **⋯ › Switch to Wi-Fi** on a USB phone (or **`Use over Wi-Fi`** under **Add device**) switches it to wireless so you can unplug it. |
| **Note / PIN** | A private note or unlock PIN per phone, hidden by default and encrypted for your Windows account (DPAPI). **`Unlock`** uses it. |
| **Selection bar** | With phones selected: **`Control together`**, **`Unlock`**, **`Install APK…`** and **`Tile windows`** (arrange mirror windows side by side). |
| **Drag & drop** | Drop an `.apk` on the window to install it on the selected phones, or another file to copy it to `/sdcard/Download/`. If a phone refuses, the message says why in plain words (a newer version is already installed, not enough space, the app needs a newer Android…). |

### All phones in one window

With several phones mirrored, a window each gets crowded. **`One window`** (top of the Devices page, shown while phones are mirroring) puts every mirrored phone, live, into one MirrorPilot window.

- **Labels.** Each phone has a bar above it with its name, battery (⚡ while charging) and **Group** when it's in the Group Control group. The phone you're typing on has a blue bar.
- **Layout.** The phones fill the window and rearrange when you resize it. A phone turned sideways gets a wider place.
- **Control.** Click a phone and use it as in its own window: tap, swipe, scroll, type, right-click for Back, middle-click for Home, and scrcpy's shortcuts (such as `Alt`+`H` for Home). Typing goes to the phone you clicked last. Group Control, game keys and the automation recorder work the same.
- **Pop out.** **`Pop out`** on a phone's bar (or double-click its name) gives it its own window again, where it was. It shows at the top of the window under **In their own windows**; **`Put back`** brings it back in.
- **Closing.** **`Separate windows`** on the Devices page, or closing the window, gives every phone its own window again. The mirrors keep running.
- **Always.** Turn on **Settings › Appearance › All phones in one window** to open it whenever a phone starts mirroring. Turning it off gives every phone its own window again.

Phones mirrored from the command line or by an AI agent join the window too, and `mirrorpilot stop` still closes them cleanly. Nothing runs for this window until you open it: the video is still drawn by each phone's scrcpy (MirrorPilot only moves the scrcpy windows inside its own), so it costs no extra CPU.

If MirrorPilot itself crashes while phones are in the window, their mirrors lose their windows: use **`Stop`** and **`Mirror`** again.

---

## 3. Group Control: the Same Action on Several Phones

1. Mirror two or more phones.
2. Open **Group Control** and include the phones you want under **Phones in the group** (only mirrored phones follow along).
3. Click **`Start controlling together`**. Now use **any** of their mirror windows; the others repeat it:
   - **Click** → tap at the same relative spot (works across different screen sizes and orientations)
   - **Click & hold** → long press · **Drag** → swipe · **Wheel** → scroll
   - **Right-click** → Back · **Middle-click** → Home
   - **Typing** → text and keys (`Enter`, `Backspace`, `Tab`, `Space`, arrows, `Esc`)
4. **Quick keys** (`Unlock`, `Wake`, `Home`, `Back`, `Recent apps`), **Tap a button by its text** and **Scroll and turn pages** act on every included phone, mirrored or not.
5. Click **`Stop controlling together`** to control each phone on its own again.

### Game keys (keyboard → touch)

Also on the **Group Control** page. A game key touches the phone when you press a PC key while that phone's mirror window is in front. There are five kinds:

| Kind | What the key does |
|---|---|
| **Tap** | Taps one spot. |
| **Hold** | Keeps a finger on the spot while the key is held (moving, charging a shot). |
| **Swipe** | Swipes from one spot to another (200 ms unless you change it). |
| **Direction pad** | `W` `A` `S` `D` (or the arrow keys) work like a joystick: holding one puts a finger down at the pad's centre and pushes it up, left, down or right, two keys together go diagonally, changing keys moves the finger without lifting it, and letting go of all of them lifts it. **Reach** sets how far the finger moves (a share of the screen's width). |
| **Turbo** | Taps one spot again and again while the key is held (every 100 ms unless you change it; 50 ms at the fastest). |

1. Mirror the phone and open **Group Control › Game keys**.
2. Click **`Take screenshot`** (beside the key list) to see the phone's screen. Pick the phone first if several are connected. The screenshot stays until MirrorPilot closes; it isn't saved.
3. Click **Tap**, **Hold**, **Swipe**, **Direction pad** or **Turbo**, then click on the screenshot where it should touch (a swipe takes two clicks: where it starts, then where it ends). Then press the key to use (`Esc` leaves it without a key for now). A pad uses WASD, or the arrow keys when another pad already has WASD.
4. **Drag** a key on the screenshot to move it (a swipe's small dot is where it ends). **Click** a key to change its kind, its key, its timing or the pad's reach, or to remove it.
5. Turn on **Use game keys**. It starts **off** each time MirrorPilot opens, so your typing is never taken over by surprise.

Without a screenshot the keys are drawn on a phone outline. You can still add a tap key the first way: **`Add key`**, click the spot in the phone's mirror window, then press the key. Spots are a share of the phone's picture, so they work at any window size. Black bars around the picture (when the window's shape differs from the phone's) don't count: clicks there are ignored.

**One finger at a time.** MirrorPilot touches the phone with a single finger, so pressing another game key while a hold key or the direction pad is down lifts that finger first (a tap, swipe or turbo tap happens instead). The pad puts its finger back the next time you change direction; a hold key needs pressing again. Moving and shooting at the very same moment isn't possible yet.

If two entries use the same key, the editor marks them in red and only one works: tap and hold keys first, then swipe and turbo keys, then pads.

Keys you haven't set keep working as usual, and `Ctrl`/`Alt` shortcuts are left alone. Keep several layouts as **Key sets** (**`New set`**, **`Rename`**, **`Delete set`**). With **controlling together** on, every phone in the group follows. Key sets are saved in `keymaps.json` in the data folder; if that file can't be read, MirrorPilot keeps it as `keymaps.json.unreadable-<time>` and starts with an empty set instead of overwriting it. MirrorPilot 0.8 reads the file but leaves out swipe, pad and turbo keys, and drops them if you change game keys there.

---

## 4. Automations (No Coding)

Open **Automations** to build routines that run on several phones at once:

1. **Run on:** tick the phones to use (or **`All`** / **`None`**). The choice is saved per automation.
2. **Try a starter:** pick **Browse Website & Scroll**, **Open Google & Screenshot** or **Clean Return Home** in the **Automation** list and click **`Run on N phones`**.
3. **Unlock first:** an **Unlock** step wakes each phone, swipes up and enters that phone's saved PIN (skipped if it's already unlocked).
4. **Record:** click **`Record`**, then tap, swipe, scroll, right-click (Back), middle-click (Home) or type in any mirror window. Steps appear as you go; click **`Stop recording`** when done.
5. **Add steps by hand** under **Add a step**:
   - **Website**: opens a link in Chrome (skips browser and dual-app choosers).
   - **App or game**: opens an app by package name (or `package/activity` for one screen of it). It uses Android's `monkey` tool, and `am start` on devices where `monkey` won't run (such as redroid). Easiest: open the app on the phone and click **`Use app open on phone`** on the step, or **`Load apps from phone`** to pick from a list.
   - **Tap text** / **Tap if shown** / **Wait for text**: find buttons by their visible label, so they work on any screen size. *Tap if shown* skips quietly when the text isn't there (handy for pop-ups).
     These steps (and **If text shown**) have a **screenshot** choice for games and apps whose text Android can't see (Flutter, Canvas): **Auto** (new steps) also reads the text from a screenshot, but only when Android shows almost no text on screen; **Always** reads a screenshot whenever the text isn't found (about 0.5–1.5 s more each time); **Never** uses only Android's text. It uses Windows' own offline text recognition, so nothing is sent anywhere, and taps found this way say *(read from a screenshot)*. It can't read text that's crossed by a line or very stylised, and it reads the languages Windows has text recognition for (add one in **Settings › Time & language › Language & region**).
   - **Tap picture**: for buttons with no text (game buttons, icons). Click **`Cut out…`**: MirrorPilot takes a screenshot of the first phone and you drag a box around the button. The step waits up to the time you set (10 s by default) for that picture to appear and taps its centre. It still finds the picture on phones with a different screen size. Tick **Skip if not seen** for optional pop-ups. Pictures are kept in the data folder's `pictures` folder. Cutting out a picture under a name that's already saved asks first, because every step that uses that name will look for the new picture.
   - **Watch picture**: for things on screen only briefly (a reward to catch, a button that flashes). It looks for a saved picture many times a second and taps it the moment it shows. Open the phone's mirror first: it then reads the mirror window, which is much quicker than screenshots over Wi-Fi. Tick **Keep tapping** for falling or moving things: it taps every time the picture shows until it's been gone for 3 seconds. A step can watch for up to an hour, and **`Stop`** ends it at once.
   - **Fine-tuning a picture step**: both picture steps have a **Match** menu.
     - **Match: Loose / Normal / Strict** sets how alike the screen has to look (0.70, 0.80, 0.90). When a picture isn't found, the run log says how close it got, for example "not seen on 1 (best match 0.74, needs 0.80)": a best match just under the bar means Loose will find it; if a step taps the wrong thing, choose Strict.
     - **Other sizes**: a picture that shows a little smaller or bigger than where you cut it (another display size, bigger text, a game that scales) is still found: Tap picture tries a few other sizes when the usual one misses, and Watch picture tries one now and then so it keeps looking quickly.
     - **Check colour** also compares the colour of what it found with the picture's, so a red button isn't taken for a green one of the same shape (the run log then says "it matched, but in another colour"). Pictures cut out with 0.8 are saved without colour: cut them out again to use this.
     - **Look in** limits the search to part of the screen: **Whole screen**, **Top half**, **Bottom half**, **Left half**, **Right half**, or **Around where it was cut out** (shown for pictures cut out with this version, which remembers the spot). It's faster and leaves out look-alikes elsewhere. A picture counts when its centre is inside. Watch picture takes the part of the phone's screen, not of the mirror window's black bars.
   - **If picture shown** / **If text shown**, **Else**, **End if**: do something only where it's needed. Adding an **If** also adds its **End if**; move the steps that belong to it in between with **↑ ↓** (they're indented, with a line on the left). Each phone is checked on its own: the steps inside the If run only on the phones where the picture or text shows (it looks for up to 3 seconds by default; set **look**), and the steps after **Else** run on the other phones. After **End if** every phone carries on together. An If can sit inside another one. A step that no phone reaches shows as *skipped* in **Last run**, not as failed. For example, to claim a reward where there is one and close the screen everywhere else:

     ```
     If picture shown   'Claim'
         Tap picture    'Claim'
     Else
         Key            BACK
     End if
     ```

     An If without its End if, or an Else or End if without an If, is marked in red and **`Run`** won't start until it's fixed.
   - **Pictures** (next to **Import**) shows every saved picture with a small preview, its size and which automations use it. Pictures no automation uses are marked **Not used**; tick **Only unused** to see just those, or **Delete N unused…** to clear them out. **Rename** changes the picture's name and every step that uses it, after asking. **Delete** says which automations would lose it first. Deleted pictures go to the Recycle Bin, so you can get them back from there. Steps that look for a picture that isn't saved are listed under **Missing pictures**.
   - **Wait until picture gone**: waits until a picture is no longer on screen, such as a loading circle or a pop-up that closes by itself. Tick **Fine if it stays** when it doesn't matter.
   - **Scroll**, **Type**, **Key**, **Wait**, **Screenshot**. Reorder with **↑ ↓**, copy a step with **`Duplicate`**, remove with **✕**.

   **Changing the steps:**
   - **Move a step** by dragging it by its dotted handle on the left. A line shows where it will go. Drag it between **If** and **End if** to put it inside the If, or out to take it out. Near the top or bottom of the list, the list scrolls. **Esc** cancels the drag. The **↑ ↓** buttons still move it one place at a time.
   - **Turn a step off** with the tick box in front of its number. It stays in the automation, greyed out, and runs skip it: **Last run** shows *Turned off: skipped*. Turning off an **If** skips its whole block, up to its **End if**. **Else** and **End if** have no tick box: they go with their If. A step that is turned off doesn't stop **`Run`**, even if it isn't set up yet.
   - **Try one step:** **▶** on a step has **Run this step** (once, on the phones ticked under **Run on**) and **Run from here** (that step and every step after it, once). On an **If**, Run this step runs its whole block. A step inside an If runs as if the If had shown; with Run from here, its **Else** part is then skipped. **`Stop`** works as usual.
   - **Undo** and **Redo** (next to the automation's name list, or **Ctrl+Z** and **Ctrl+Y** / **Ctrl+Shift+Z**) take back any change to the automation: steps added, moved, turned off or removed, recorded steps, the name, **Repeat**, **Run every** and **Run on**. Typing in one box counts as one change. While you're typing in a box, **Ctrl+Z** undoes the typing in that box only. Each automation keeps its last 50 changes until MirrorPilot closes. Deleting a whole automation can't be undone.

   A step that isn't set up yet (no picture chosen, no text to look for, no web address) says so in red, and **`Run`** tells you the first one to fix. **Description** under the name is for a note on what the automation does.
6. **Repeat** (1×–20×) and **Run every** (5–60 min) run it again automatically; **Export** / **Import** share it as JSON. **Import** takes pasted JSON or a `.json` file (**`From file…`**); an imported automation's **Run every** is turned off, so it only runs when you start it. **`Delete`** asks before removing an automation.
   - **Pictures go with Export.** The JSON carries the pictures its steps use, so the automation works on another PC straight away. If a picture with the same name is already saved there with something else in it, Import asks: **Replace** (yours goes to the Recycle Bin), **Keep both** (the imported one is saved as `name 2` and the imported steps use it) or **Keep mine**. Exports from older versions import as before, without pictures. MirrorPilot 0.8 imports the new exports too, but leaves the pictures out.
7. **When a run ends**, the message says whether every step worked, or how many failed; **Last run** below the steps shows each one. A failed step doesn't stop the run: the next step still runs. (**Skip if not seen** only decides whether a missing picture counts as failed.)
   - **`History`** (top right) keeps every run, whoever started it: you, the schedule (**Run every**), the command line or an AI agent. Pick a run to see, for each phone, whether it passed, how long it took, the first step that failed and its message, and the screenshots the run saved. Click a small picture to open it.
   - Filter by automation, by phone, or **Failed or stopped only**. **`Run again`** runs the automation on the same phones (those online now). **`Open folder`** shows the screenshots. **`Copy report`** copies a short report to paste into a chat or a ticket. **`Clear history`** asks first, then forgets every run; the screenshots stay where they are.
   - Steps report on all their phones at once. When a step names the phones that went wrong (most steps do), only those phones are marked failed. When it doesn't (picture steps, Screenshot), every phone in the run is marked failed at that step.
   - The history is `run-history.jsonl` in the data folder. It keeps the newest runs up to 1 MB (roughly 800 to 1,500 runs, fewer when runs use many phones) and drops the oldest. A damaged line is skipped, never a reason to lose the rest.
8. Automations are saved in `%LOCALAPPDATA%\adb-mirror\automations.json`, so scripts and AI apps can run them too: `mirrorpilot run "Routine Name" --json`. The name can be the automation's id, its full name in any case, or a part of the name that fits only one automation; when several fit, MirrorPilot lists them instead of guessing. `run` exits with code 0 only when every step worked: when any step failed, it exits with 1 and its `--json` reply has `"ok": false` and `failed_steps` (how many failed); without `--json` it lists the failed steps and why. Each save keeps the previous version as `automations.backup.json`.

> **Going back to ADB Mirror 0.7?** 0.7 doesn't know the **Tap picture** step and would replace a file that contains one with its starter automations. Export your automations first, or copy `automations.for-0.7.json` (kept up to date by 0.8 while you use Tap picture, with those steps left out) over `automations.json` before you start 0.7.
>
> **Going back to MirrorPilot 0.8?** 0.8 can't read automations that use **If** blocks or **Wait until picture gone**. It doesn't lose them: it moves `automations.json` aside in the data folder and starts with its starter automations. **Export** your automations before you go back; the ones without these steps can be imported into 0.8 again. `automations.for-0.7.json` (written while you use these steps, with picture steps and whole If blocks left out) also opens in 0.8.

### Settings › Mirroring: what the mirror window shows

| Setting | What it does | Needs |
| :--- | :--- | :--- |
| **Show: Phone screen** | The normal mirror (default). | |
| **Show: Second screen** | Opens a new, empty virtual display on the phone, without disturbing the phone's own screen. Open apps on it with an **App or game** step or `mirrorpilot broadcast launch` (or the phone's launcher, where it shows one). Screenshots, taps, automations, Group Control and game keys then act on the second screen too (see below). | scrcpy 3.0+, Android 10+ |
| **Second screen size** *(with Second screen)* | **Same as the phone** (default), or 1280 x 720, 1920 x 1080 or 2560 x 1440. Bigger sizes give apps more room, like a tablet. | scrcpy 3.0+ |
| **Show: Camera** | Shows a phone camera instead of the screen. Control and screen-only options don't apply. | scrcpy 2.2+, Android 12+ |
| **Camera** *(with Camera)* | **Phone's pick** (the first camera the phone lists, default), **Front** or **Back**. | scrcpy 2.2+ |
| **Sharper video (H.265)** | Better picture at the same bit rate. Not every phone can encode it; turn it off if the window stays black. | scrcpy 2.0+ |
| **If a phone can't do H.265, use H.264** *(on)* | When a phone's H.265 fails, switches just that phone to H.264, starts it again and remembers it. Off: the card offers **Try H.264** instead. **Phones using H.264 › Use H.265 again** clears the list (after a phone or scrcpy update). | |
| **Lock the phone when its window closes** | Turns the phone's screen off when you close its mirror. | scrcpy 1.21+ |

If your scrcpy is too old for a switch, MirrorPilot leaves that switch out (the mirror still opens) and Settings says which version you need. The command line can choose these for one start without changing Settings (`mirrorpilot start --show camera --camera-facing back`, `--show second-screen --display-size 1920x1080`, `--h265` / `--no-h265`, `--lock-on-close` / `--no-lock-on-close`). AI agents get the phone screen unless they ask for a second screen or camera (see section 8). **Settings › Appearance › Live previews on phone cards** shows a small, slowly refreshed picture of each phone on the Devices page (off by default; one phone at a time, at most every 10 s, only while Devices is open). Click a preview to open that phone's mirror, or to bring its window to the front when it's already open. A black preview is labelled **Screen off or protected**: the screen is off, or what's on it blocks screenshots (see section 5).

### The second screen and the rest of MirrorPilot

When a phone's mirror shows a second screen, MirrorPilot acts on that screen, the one you see:

- **App or game**, **Website**, **Tap screen**, **Swipe screen**, **Scroll**, **Type** and **Key** steps go to the second screen, and so do the same commands and agent tools.
- **Screenshots**, **Tap picture**, **Watch picture**, **If picture shown**, **Wait until picture gone**, **Cut out** and the live preview on the phone card copy the picture from the second screen's mirror window. Keep that window open. It can sit behind other windows, but not minimised: Android can't take a picture of a second screen itself on every version (Android 11 can't).
- **Tap text**, **Wait for text** and **If text shown** read the second screen's text. Android only reads the text of the screen that has its focus, so MirrorPilot first sends a key that does nothing to the second screen to move the focus there. That needs an app open on it: an empty second screen can't take the focus, and the step says so.
- **Group Control** and **game keys** on a phone showing a second screen use Android's `input` command with the screen's number. That is slower than the fast input the phone's own screen uses: about 0.2–0.8 s per tap instead of 26–39 ms.
- **Unlock** always works on the phone's own screen, where the lock screen is.

To act on the phone's own screen while its mirror shows a second screen, pick **Screen: Phone's own screen** in the automation's **Run on** row (it shows when a phone has a second screen open). On the command line, add `--display main` (or `--display second`) to any command. AI agents pass `display: "main"` or `"second"` to the screen tools. Without a second screen open, nothing changes.

**Checked on:** an Android 11 emulator with scrcpy 4.1 (every item above). Android 10 and 12+ should work the same way (second screens need Android 10); on Android 12 and newer Android may also take a picture of a second screen itself, so a minimised window may not matter there. Not yet checked on real phones.

---

## 5. Why Lockscreen Passwords Show a Black Screen (and How to Handle It)

- **Why the screen turns black**: Android sets the OS-level **`FLAG_SECURE`** flag on lockscreen PIN/password screens (and banking/DRM apps). Android's compositor intentionally blocks `scrcpy` and `adb screencap` from capturing `FLAG_SECURE` windows so screen-capture software cannot read passwords. This is enforced by Android itself (and cannot be bypassed without root).
- **Why typing your PIN may be blocked on some phones (especially Huawei EMUI / Xiaomi MIUI / Oppo)**:
  1. Many OEMs block injected software keyboard/touch events on secure screens unless you enable extra Developer Options such as **"USB debugging (Security settings)"** or **"Allow ADB debugging in charge-only mode"**.
  2. **Built-in workaround (keyboard mode)**: in **Settings › Mirroring**, turn on **Type with your PC keyboard** (`--keyboard=uhid`), then click **`Apply to open windows`**. Click the phone window, press **Space** / **Enter** to open the PIN/password prompt, and type your PIN/password + **Enter** on your PC keyboard even while the screen is black.
  3. **Xiaomi HyperOS (Android 14) disconnect on unlock**: HyperOS momentarily resets its ADB/display bridge the instant you unlock a secure lockscreen, causing `scrcpy` to drop (`WARN: Device disconnected`). **Reconnect automatically** (on by default in **Settings › Mirroring**) automatically detects this and re-opens the unlocked mirror after a short 1.2s settle delay — while still leaving windows closed if you click **X** or **Stop** manually. It tries 3 times, and only for real drops: a failure that would happen again with the same settings stops at once, with the reason on the card (see **When a mirror fails** in section 9).
  4. **Best setup for test phones**: Keep **Keep the phone awake** on (the default in **Settings › Mirroring**), or set Screen Lock to **Swipe / None** on dedicated test devices so they don't re-lock during sessions.

---

## 6. How to Get the Best Wi-Fi Performance & Reliability

1. **Smoother over Wi-Fi (on by default)**: in **Settings › Mirroring** it caps Wi-Fi streams to `1024px`, `4 Mbps`, and disables audio over Wi-Fi — cutting Wi-Fi bandwidth by ~60% so even 3+ wireless phones stay smooth with low latency.
2. **Reconnect quickly**: every Wi-Fi address you connect to is listed under **Add device › Connected before**; click it to reconnect without retyping.
3. **USB → Wi-Fi in one click**: plug in once, choose **⋯ › Switch to Wi-Fi** on the phone card (or **`Use over Wi-Fi`** under **Add device**), wait for the confirmation, and unplug.
4. **Android 11+ wireless pairing (no cable)**: in **Add device**, open the pairing tab, enter the `IP:port` and 6-digit code from **Developer options → Wireless debugging → Pair device with pairing code**, click **`Pair`**, then connect to the main Wireless debugging `IP:port`.
5. **Network tips**:
   - Connect PC + phones to **5 GHz Wi-Fi** (avoid crowded 2.4 GHz).
   - For the lowest possible wireless latency (~15–25ms), turn on **Windows Mobile Hotspot (5 GHz)** on your PC and connect your test phones directly to it.

---

## 7. Useful `scrcpy` Shortcuts Inside Any Mirrored Window

| Shortcut | Action |
| :--- | :--- |
| **Left-click / Drag** | Tap / Swipe |
| **Right-click** | Back button |
| **Middle-click** | Home button |
| **`Alt + F`** | Toggle fullscreen |
| **`Alt + O`** | Turn physical phone screen OFF (keeps mirroring) |
| **`Alt + Shift + O`** | Turn physical phone screen ON |
| **`Alt + P`** | Power button |
| **`Alt + S`** | App switcher (Recents) |
| **`Alt + N`** | Expand notification panel |
| **`Ctrl + C` / `Ctrl + V`** | Copy / Paste between PC and Android |
| **Drag & drop `.apk`** | Installs the APK onto the phone |
| **Drag & drop any file** | Pushes the file to `/sdcard/Download/` |

---

## 8. Using `mirrorpilot` with AI Agents, MCP & Scripts

**Any AI app that supports MCP or shell commands** (Claude Desktop, Claude Code, Cursor, Antigravity, Codex, Windsurf, Gemini CLI, or PowerShell/Python scripts) can work with your phones. `mirrorpilot` is on your user `PATH`, shares live sessions with the GUI, supports **`--json`** on every command, includes a **22-tool MCP server (`mirrorpilot mcp`)** with optional `inline_image: true` screenshots, and never blocks the caller's pipes when it starts mirrors.

### Supervising agents (AI Agents page)
- **Paused by default** on a new install: agents can look (list phones, screenshots, screen contents, logs) but every other tool returns `PAUSED_BY_HUMAN` until you click **`Let agents continue`**. **`Take over`** pauses them again at any time. If the pause setting can't be read, agents are treated as paused.
- **What agents may do**: switches for **Control phones** and **Install apps & run automations**, and **Which phones** to limit them to specific devices. Blocked calls return `NOT_PERMITTED` or `PHONE_NOT_ALLOWED`.
- **Ask me first** (off by default): MirrorPilot asks you before an agent acts. Pick **Before every action**, or **Only for** any of **Control phones** (tap, type, swipe, keys, unlock), **Install apps & run automations** and **Open links & apps**. Running an automation is asked with any of the three, because its steps tap, type and open links. Looking is never asked. Each request shows at the top of the window, whatever page you're on, with the AI app, what it wants to do (what it would tap, which link or app, or how many characters it would type, never the text itself) and the phones. When MirrorPilot isn't in front, its taskbar button flashes. Click **Allow**, **Deny** or **Allow for 5 minutes** (the same kind of action from the same AI app goes ahead without asking for 5 minutes; **Ask again now** on the AI Agents page ends that early). The buttons work after a moment (again whenever another request moves up, and when the window comes to the front), so a click you meant for something else can't answer. For a link, the prompt shows the site first; links with a user name before the address (`name@site`) are refused. **Wait for an answer** (45 s unless you change it) says how long the agent waits before it's told no: many AI apps give up on a tool after about a minute, so keep it short. The agent gets `DENIED_BY_HUMAN` when you deny, `APPROVAL_TIMEOUT` when you didn't answer, and `APPROVAL_UNAVAILABLE` at once when MirrorPilot is closed: keep it open while agents work. Only you can answer, in the window; agents have no tool that approves anything.
- **Recent activity** lists each call with its phone and result; typed text is recorded only as a length.
- **When nothing worked**: a tool that acts on phones and worked on none of them answers with an error starting with `FAILED_ON_ALL_PHONES`, followed by each phone's reason, so the agent can't take it for a success. Recent activity shows it as *failed on every phone*. When it worked on some phones, the reply's `results` say which ones failed.
- **Mirrors an agent opens** show the phone screen, whatever **Show** says in Settings, unless the agent asks for `show: "second_screen"` (optionally with `display_size: "1920x1080"`) or `show: "camera"` (optionally with `camera_facing: "front"` or `"back"`). H.265 and lock-on-close follow Settings unless the agent passes `h265` or `lock_on_close`. Nothing an agent picks is saved.
- **Second screens**: when a phone's mirror shows a second screen, the screen tools (`capture_screenshot`, `get_ui_tree`, `tap_text`, `tap_position`, `scroll`, `type_text`, `press_key`, `open_url`, `launch_app`, `run_automation`) act on it. They take an optional `display`: `"main"` for the phone's own screen, `"second"` for the second screen (an error when none is open), `"auto"` (the default) for whatever the mirror shows. `list_devices` shows each mirror's `second_screen` (its number and size).
- **Connect an AI app** shows a ready config for Claude Desktop, Claude Code, Cursor, Codex and Antigravity with the full program path, and **`Test connection`** runs a real handshake.

### CLI Command Reference

```powershell
# Diagnostics & device discovery
mirrorpilot doctor --json   # exits 1 if adb or scrcpy is missing; also warns about an old scrcpy, set-aside files and a data folder it cannot write to
mirrorpilot doctor --report # the shareable report from Settings › Diagnostics (serials, names, Wi-Fi addresses replaced)
mirrorpilot update-check --json   # asks GitHub for the latest MirrorPilot and scrcpy versions; never downloads anything
mirrorpilot update                # downloads, checks and installs the latest MirrorPilot over this install
mirrorpilot list --json
mirrorpilot status --json

# Mirror ALL online devices concurrently (non-blocking, pipe-safe)
mirrorpilot start --all --json

# Mirror with options or hardware-encoded MP4 screen recording
mirrorpilot start DEMO7F3A21 --always-on-top --keyboard-uhid --max-size 1280 --max-fps 60 --json
mirrorpilot start --all --record demo.mp4 --json

# This start only (Settings stay as they are): back camera, or a 1920x1080 second screen in H.265
mirrorpilot start DEMO7F3A21 --show camera --camera-facing back --json
mirrorpilot start DEMO7F3A21 --show second-screen --display-size 1920x1080 --h265 --json

# Gracefully stop one device or all active mirrors (finalizes recordings cleanly)
mirrorpilot stop DEMO7F3A21 --json
mirrorpilot stop --all --json

# Rename a device, save an encrypted local note/PIN, or tile windows
mirrorpilot rename DEMO7F3A21 "Bench phone" --json
mirrorpilot note DEMO7F3A21 "PIN: 123456" --json
mirrorpilot tile --json

# Wireless ADB helpers
mirrorpilot wireless DEMO7F3A21 --port 5555 --json
mirrorpilot pair 192.168.1.50:37123 123456 --json
mirrorpilot connect 192.168.1.50:5555 --json
mirrorpilot disconnect 192.168.1.50:5555 --json

# Screenshots, UI tree inspection, foreground app & logcat
mirrorpilot screenshot DEMO7F3A21 --out screen.png --json
mirrorpilot open-shots --json
mirrorpilot ui-tree DEMO7F3A21 --json
mirrorpilot current-app --json
mirrorpilot logcat DEMO7F3A21 -n 80 --json

# Batch app & file operations across all online (or --serial) devices
mirrorpilot install-apk app.apk --json
mirrorpilot push-file test.pdf --remote /sdcard/Download/ --json
mirrorpilot stop-app com.example.app --json
mirrorpilot clear-app com.example.app --json

# Broadcast synchronized input concurrently across all online (or selected) devices
mirrorpilot broadcast unlock --json
mirrorpilot broadcast tap 0.5 0.5 --json
mirrorpilot broadcast swipe 0.5 0.8 0.5 0.2 --ms 260 --json
mirrorpilot broadcast scroll left --json
mirrorpilot broadcast open-url "https://example.com" --package chrome --json
mirrorpilot broadcast launch com.android.chrome --json
mirrorpilot broadcast wait-text "Rust" --timeout 15 --json
mirrorpilot broadcast click-text "Settings" --json
mirrorpilot broadcast key HOME --json
mirrorpilot broadcast text "hello world" --json
mirrorpilot broadcast tap 0.5 0.5 --serial SERIAL1 --serial SERIAL2 --json

# Saved no-code automations, Human Takeover lock, MCP server & GUI
mirrorpilot automations --json
mirrorpilot pictures --json                       # saved pictures, their size and which automations use them
mirrorpilot pictures rename "Claim" "Claim button" --json   # the steps that use it follow
mirrorpilot pictures delete "Old button" --json   # to the Recycle Bin; refused while automations use it, unless --force
mirrorpilot run "Browse Website & Scroll" --json
mirrorpilot history --failed --limit 5 --json      # past runs, newest first; also --automation X, --serial S
mirrorpilot history --report latest > run.md       # one run as a short Markdown report (or give its id)
mirrorpilot history --clear                        # forget every recorded run (screenshots stay)
mirrorpilot agent-pause on --json
mirrorpilot agent-pause off --json
mirrorpilot mcp
mirrorpilot gui

# Back up and restore (see "Back up and restore" in section 9)
mirrorpilot backup --json
mirrorpilot restore MirrorPilot-backup-2026-12-12.mpbackup --only settings,automations --add --json
```

### Giving Other AI Agents Instructions (e.g., `CLAUDE.md` / `.cursorrules`)
If you have an Antigravity skill for ADB Mirror (in `%USERPROFILE%\.agents\skills\`), it keeps working through the `adb-mirror` command. For other agents, you can paste:
> *Use `mirrorpilot` (on PATH) with `--json` to manage connected Android devices: `mirrorpilot status --json`, `mirrorpilot start --all --json`, `mirrorpilot stop --all --json`, `mirrorpilot screenshot <serial> --out screen.png --json`, and `mirrorpilot broadcast tap|swipe|key|text ... --json`.*

---

## 9. Building & Re-installing After Code Changes

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

### File Locations
| What | Location |
| :--- | :--- |
| Programs (`mirrorpilot*.exe`, `adb-mirror*.exe` launchers, `uninstall.ps1`) | `%LOCALAPPDATA%\Programs\MirrorPilot\` |
| Options, device names, Wi-Fi addresses, encrypted notes/PINs | `%LOCALAPPDATA%\adb-mirror\config.json` |
| Automations, and the previous version | `%LOCALAPPDATA%\adb-mirror\automations.json`, `automations.backup.json` |
| Copy of your automations that 0.7 can read (only while you use steps 0.7 doesn't know, or a step is turned off) | `%LOCALAPPDATA%\adb-mirror\automations.for-0.7.json` |
| Saved pictures for picture steps | `%LOCALAPPDATA%\adb-mirror\pictures\` |
| Game key sets | `%LOCALAPPDATA%\adb-mirror\keymaps.json` |
| Agent pause, permissions and activity log | `%LOCALAPPDATA%\adb-mirror\agent_pause.json`, `agent_permissions.json`, `agent_activity.jsonl` |
| Ask me first requests and answers (small files, removed when answered) | `%LOCALAPPDATA%\adb-mirror\agent_approvals\` |
| Automation run history (newest runs up to 1 MB) | `%LOCALAPPDATA%\adb-mirror\run-history.jsonl` |
| Live mirror sessions | `%LOCALAPPDATA%\adb-mirror\sessions.json` |
| Per-phone `scrcpy` logs (last two starts) | `%LOCALAPPDATA%\adb-mirror\logs\<serial>.log` and `<serial>.prev.log` |
| App log (1 MB, then moved to `app.log.1`) | `%LOCALAPPDATA%\adb-mirror\logs\app.log` |
| Crash reports | `%LOCALAPPDATA%\adb-mirror\logs\crash-<date>-<time>.txt` (UTC) |
| Window size and theme | `%APPDATA%\ADB Mirror\` |
| Screenshots | `%USERPROFILE%\Pictures\ADB Mirror\` |

### When a mirror fails

MirrorPilot reads what scrcpy wrote during the start and says why in plain words, on the phone card and in a message, with a button for the fix:

| Reason | Fix offered | `error_code` |
| :--- | :--- | :--- |
| The phone can't encode H.265 (or its H.265 encoder failed to start) | **Try H.264** (done by itself when **If a phone can't do H.265, use H.264** is on) | `h265_unsupported` |
| The camera needs Android 12; it is in use, turned off by the privacy switch, or there's no such camera | **Show screen instead** | `camera_unsupported`, `camera_unavailable` |
| A second screen needs Android 10, or the phone refused one | **Show screen instead** | `new_display_unsupported`, `new_display_refused` |
| scrcpy is too old for an option (the message says which version is needed), or its files don't match | **Update scrcpy** (opens a WinGet window) | `option_unsupported`, `scrcpy_mismatch` |
| USB debugging isn't allowed yet, or the phone is offline or not found | Unlock the phone, tap Allow, or plug it in again | `unauthorized`, `phone_offline`, `phone_not_found` |
| A Xiaomi phone blocks taps and typing from the PC | Turn on **USB debugging (Security settings)** in Developer options and restart the phone | `input_blocked` |
| The device can't make the virtual keyboard that **Type with your PC keyboard** uses (common on emulators such as redroid) | **Type normally** (done by itself: that device is mirrored without the virtual keyboard from then on) | `keyboard_unsupported` |
| The named encoder in Extra options isn't on the phone | Remove `--video-encoder` | `encoder_unavailable` |
| The PC port was taken, or the connection dropped | Started again by itself (auto-reconnect) | `port_in_use`, `disconnected` |
| Anything else scrcpy reports | The scrcpy line is shown | `scrcpy_error` |

**Show screen instead** opens the phone screen this once; Settings stay as they are. **Open log** opens the start's scrcpy log in Notepad. The latest start is `logs\<serial>.log` and the one before `logs\<serial>.prev.log`; the first line lists the scrcpy options MirrorPilot used. **Settings › Diagnostics › Mirror logs** shows the end of each phone's latest log and its reason (read only when you open it).

On the command line, `mirrorpilot start <serial>` waits until the first picture arrives (at most about 8 s, a little longer while a busy phone hasn't answered yet). If scrcpy stopped, it exits with code 1, and `--json` gives `error_code`, `message`, `fix` and `log_path` for each phone. AI agents' `start_mirror` answers a failed start with an error whose text is the same JSON. A phone that can't do H.265 is switched to H.264 there too (when the setting is on), and a device that can't make the virtual keyboard is switched to normal typing; the start is then tried again. **Settings › Mirroring › Devices typing the normal way › Use the PC keyboard again** clears that list.

### Logs, crash reports and Diagnostics

- **App log** (`logs\app.log`): one line per event, `UTC time  LEVEL  message`. It records errors MirrorPilot showed you, mirrors that failed to start, finished automation runs (name, steps run, failed steps), problems it recovered from and set-aside data files. It never records text you type, PINs, notes or your settings, and text in quotes inside error messages is replaced with `…`. At 1 MB it is moved to `app.log.1` (one older copy is kept).
- **Crash reports** (`logs\crash-<date>-<time>.txt`): written when something inside MirrorPilot fails (a "panic"): the version, Windows version, which part failed and where in the code. On the next start the app says **MirrorPilot closed unexpectedly last time**, once, with **`Open report`**, **`Copy report`** and **`Dismiss`**. If the failure was in background work (a button that talks to the phones, or an automation run), the app keeps running instead: you get a "Something went wrong" message, the automation stops, and a report is saved.
- **Settings › Diagnostics**: **`Copy report`** copies the MirrorPilot, adb, scrcpy and Windows versions, the data folder, the setup recommendations, how many phones are connected and saved, and the last 50 app-log lines. Phone serials, names and Wi-Fi addresses are replaced with "phone 1", "address 1", and your user folders with `%LOCALAPPDATA%` / `%USERPROFILE%`; notes, PINs and settings are left out. **`Open logs folder`** opens `logs`. The same report from the command line: `mirrorpilot doctor --report`.

### Update check and Update now

**Settings › Updates › Check for updates once a day** is off by default; the first time you open MirrorPilot after its setup guide, it asks you once whether to switch it on. When on, MirrorPilot asks GitHub (`api.github.com`) at most once a day, while the app is open, for the latest MirrorPilot and scrcpy release numbers, using Windows' own `curl.exe`. The request carries only a fixed `User-Agent: MirrorPilot-update-check` header: nothing about you, this PC or your phones. **`Check now`** asks right away. If the check can't run, Settings says why (offline, GitHub asked to wait, no release published yet). `mirrorpilot update-check` runs the same check from the command line.

A newer MirrorPilot shows **`Update now`** (in Settings and in the toast the daily check shows) and **`What's new`**. **Update now**:

1. downloads the release's `mirrorpilot-vX.Y.Z-windows-x64.zip` and its `.sha256`, only from `github.com/Kokfu/mirrorpilot/releases/download/`;
2. installs nothing unless the zip matches that SHA-256, holds a complete release and its `mirrorpilot.exe` reports the expected version;
3. runs the `install.ps1` inside with `-Update`. Programs that are running (the app, `mirrorpilot mcp` started by an AI app, a terminal command) are renamed to `<name>.old-<time>` and the new files put in their place, so nothing has to be closed and mirrors keep running. Shortcuts, `PATH` and the Settings › Apps entry are refreshed; a Desktop shortcut you deleted isn't added back.

Then **`Restart now`** opens the new version; phone windows stay open. AI apps keep using the old `mirrorpilot mcp` until they restart it. The `.old-` files are deleted on the next start (or the next update). `mirrorpilot update` (`--json` for scripts) does the same from the command line.

Update now works for MirrorPilot installed with `install.ps1`. Installed with WinGet, use `winget upgrade Kokfu.MirrorPilot`; run from an unzipped folder, use the new zip. For 0.9.0 and older, which have no Update now, paste this into PowerShell once (it finds your install, or installs MirrorPilot if it isn't there; `-Force` reinstalls, `-InstallDir` picks the folder when run as a file):

```powershell
irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex
```

### If a settings or automations file can't be read

MirrorPilot never overwrites a data file it can't read. It renames it to `<name>.unreadable-<date>-<time>` (UTC) in the data folder, carries on with default settings or the starter automations, and tells you: a banner on **Devices** (**`Open folder`** shows the file), a `"warnings"` list in `--json` replies, and a `Warning:` line on stderr. To get your data back, fix the JSON in that file (or send it with a bug report) and rename it back while MirrorPilot is closed. **`Dismiss`** hides the banner for that file.

### Back up and restore

**Settings › Backup › Back up…** (or `mirrorpilot backup`) saves one file, `MirrorPilot-backup-<date>.mpbackup`, with your settings, automations, saved pictures, game key sets and agent permissions. Logs, live sessions, the agent activity log and set-aside files are left out.

**Restore…** (or `mirrorpilot restore <file>`) first checks the file and shows what's in it, then lets you choose the parts:

- **Agent permissions are off unless you tick them** (on the command line: `--only …,agents`), because restoring them can change what AI agents may do on your phones.
- **Replace mine** puts the backup's automations in place of yours, and its pictures replace saved ones with the same name. **Add to mine** (`--add`) adds them next to yours with new ids; a picture whose name you already use is kept as `name 2` and the added automations use it. Identical pictures are left alone.
- **Before anything is replaced**, the current files are copied to `before-restore-<date>-<time>` (UTC) in the data folder, so you can go back by copying them in while MirrorPilot is closed.
- **Saved notes and PINs are encrypted for your Windows account.** On another PC or Windows account they are restored as stored but can't be read there, so type them again.
- **Schedules are off after a restore**, so no restored automation starts by itself; turn them back on with **Run every**.
- **Extra scrcpy options (`extra_args` in `config.json`) are never restored**: this PC keeps its own, because a backup from someone else could use them to record your phones.

After a restore in the app, settings, automations, pictures and game keys show at once. After `mirrorpilot restore`, close and reopen MirrorPilot if it was open. Only backup files made by MirrorPilot are accepted (a file from a newer version asks you to update first), and a restore only ever writes inside the data folder.

To uninstall, use **Settings › Apps › MirrorPilot**, or run `uninstall.ps1` in the program folder. It keeps your data unless you type `YES` (or pass `-RemoveData`).

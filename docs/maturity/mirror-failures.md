# Clear mirror failures (X12)

Branch `claude/feature-mirror-failures-d63bfb`, cut from `claude/maturity-integration` (`9459517`).

Before: when scrcpy couldn't start a mirror, `start_mirror` checked the process once after
0.2 s. Most failures (no H.265 encoder, camera busy, second screen refused) come after the
phone's scrcpy-server has started, 1–3 s later, so the CLI said "Started", agents got success,
and the GUI's auto-reconnect saw `ERROR: Could not…` or `ERROR: Demuxer` in the log and tried
three times before giving up silently. Each start also overwrote the phone's only log.

## Design

- **`src/mirrorlog.rs`** (new, no new crates). `classify(log)` reads one start's scrcpy output
  and returns a `MirrorFailure { error_code, message, fix, detail }`, or `None` for a clean
  close. Codes: `h265_unsupported`, `encoder_unavailable`, `camera_unsupported`,
  `camera_unavailable`, `new_display_unsupported`, `new_display_refused`,
  `option_unsupported`, `scrcpy_mismatch`, `unauthorized`, `phone_offline`,
  `phone_not_found`, `port_in_use`, `input_blocked`, `keyboard_unsupported`, `disconnected`,
  `scrcpy_error`. Fixes: `use_h264`, `show_screen`, `update_scrcpy`, `plain_keyboard`. `retry_helps()` is true only for
  `disconnected`, `phone_offline`, `phone_not_found` and `port_in_use`.
  - Specific causes are checked before the generic drop lines, because a failed start also
    ends with `ERROR: Demuxer error`.
  - The same encoder error means two things: before the first frame it is a broken H.265
    encoder; after video worked (`INFO: Texture:` was logged) it is a drop, such as HyperOS
    resetting after unlock, and is reconnected as before. H.265 is blamed only when the
    log's first line shows `--video-codec=h265`.
  - An unknown option names the scrcpy version it needs (small table: `--new-display` 3.0,
    camera options 2.2, `--keyboard` 2.4, `--video-codec` 2.0 and so on).
- **Logs.** `mirrorlog::create_log` moves `<serial>.log` to `<serial>.prev.log` (cut to its
  last 64 KB if it grew over 256 KB) and writes a first line, `MirrorPilot started scrcpy
  with: <options>`, so the classifier knows what was asked for and the user sees it in the log.
  Two files per phone, no other cleanup needed.
- **`src/lib.rs`.** `start_mirror` keeps its signature (other sessions and callers use it);
  an exit within 0.2 s now carries the classified message. New:
  - `start_mirror_result` (no wait, a failure becomes a `StartResult` with `error_code`/`fix`),
  - `start_mirror_checked` (waits, then one more try for a real drop or busy port, or with
    H.264 when the phone's H.265 failed and `h265_fallback` is on),
  - `last_mirror_failure`, `mirror_log_paths`, `remember_h264_phone`, `open_mirror_log`,
    `launch_scrcpy_update`.
  - `last_session_disconnected_unexpectedly` is now `last_mirror_failure(..).retry_helps()`.
  - `start_all` starts every phone, then checks them all in **one** wait
    (`mirrorlog::wait_for_starts`), and only retries what `retry_helps` (before it slept
    1.2 s and retried every phone that had stopped).
  - The wait ends when the first frame is logged (`INFO: Texture:`) or the process exits,
    at most 8 s, plus 7 s while an `ERROR:` is logged or the phone hasn't answered
    (`[server] INFO: Device:`). It polls the log file every 150 ms, only during a CLI/MCP
    start or Start all, never in the GUI's idle loop.
- **Settings** (`config.json`, both `#[serde(default)]`, older versions ignore them):
  `h264_phones` (serials mirrored with H.264 even when H.265 is on; written only when not
  empty) and `h265_fallback` (default on).
- **GUI** (`src/bin/mirrorpilot-gui/mirror_failures.rs`, new). The 2-second refresh already
  noticed a wanted mirror that had gone; it now reads the reason (one small file read, only
  on that change) and either reconnects (real drop, up to 3 times as before), switches the
  phone to H.264 and starts it again, or shows the reason. Reasons are also shown when
  **Reconnect automatically** is off. The card gets a red note with the fix button, **Open
  log** and **Dismiss**; the error toast gets the same buttons; the card's ⋯ menu has **Open
  mirror log**. **Show screen instead** starts the phone screen once without changing Settings.
  Settings › Mirroring gets the fallback switch and **Phones using H.264 › Use H.265 again**;
  Settings › Diagnostics gets **Mirror logs** (reads the logs folder only when opened or
  refreshed; last 40 lines of each phone's latest log, its reason, Open latest / previous).
  A start request time per phone keeps a refresh that was already running from reading the
  previous start's log as this start's failure.
- **CLI** `mirrorpilot start` uses `start_mirror_checked`: exit code 1 on failure, `--json`
  results carry `error_code`, `fix`, `log_path`, and the first `error_code` is also at the top.
- **MCP** `start_mirror` (one serial) returns `isError` with JSON text
  `{error_code, message, fix, serial, log_path}`; with several phones each result carries them.
- **Fake scrcpy** (`scripts/demo/fake_scrcpy.rs`): prints what a working scrcpy prints, and
  `MP_DEMO_SCRCPY_FAIL=h265|camera|camera_busy|second_screen|old|unauthorized|port|drop`
  (or `serial=kind`) makes it fail with scrcpy's real messages after 0.8 s.

## What was verified, and how

- **Classifier**: 19 unit tests in `src/mirrorlog.rs` over 21 samples in
  `tests/fixtures/scrcpy/`. Seven were captured from scrcpy 4.1 on the Android 11 emulator
  (`emulator-5554`) on 2026-12-12 (H.265 with no encoder, camera on Android 11, unknown
  option, named encoder missing, phone not found, port taken, a drop); the rest were put
  together from scrcpy's own message texts (read from its source on GitHub) for failures the
  emulator can't produce. Phone serials and paths in the captured ones were replaced.
  `tests/fixtures/scrcpy/README.md` says which is which.
- **CLI and MCP against the fake scrcpy** (`tests/cli.rs`, 4 new tests): H.265 failure with the
  fallback off (exit 1, `h265_unsupported`, `use_h264`, log first line), unauthorized, both
  logs kept, the H.264 switch remembered in `config.json` and used on the next start, a camera
  failure (`camera_unsupported`, `show_screen`), and MCP `start_mirror` returning
  `new_display_refused` as an error.
- **Real scrcpy 4.1 on the emulator, through the CLI** (scratch `LOCALAPPDATA`; no taps or
  typing, the mirrors only showed the screen):
  - `start emulator-5554 --h265` with the fallback off: `h265_unsupported`, exit 1.
  - with the fallback on: "This phone can't do H.265, so it now uses H.264…", started, the
    serial saved in `h264_phones`, and the second start's log has no `--video-codec=h265`.
  - Extra options `--frobnicate`: `option_unsupported`, exit 1, log path printed.
  - Extra options `--video-encoder=OMX.fake.encoder`: `encoder_unavailable`.
- **GUI** (release build, fake phones from `scripts/demo`, scratch profile, two runs):
  - Run 1, fallback off. `MP_DEMO_SCRCPY_FAIL` was set so phone A fails H.265, phone B is
    unauthorized, and the bench phone drops.
    - A's card showed "…can't encode H.265…" with **Try H.264**, **Open log** and **Dismiss**.
    - B's card showed "…hasn't allowed USB debugging…" with **Open log** and **Dismiss**.
    - The dropping phone was reconnected automatically 3 times. Then a toast said "The
      connection to the phone dropped." with **Open log**.
  - Run 2, fallback on. **Start all** switched A to H.264 by itself: it was mirroring, and
    `config.json` had A in `h264_phones`. B still showed its reason.
  - Screenshots were taken with `PrintWindow`. They are not committed because they come
    from a scratch profile.
  - **Not checked by hand:**
    - Clicking the buttons. Posted mouse messages don't reach egui, and desktop control was
      held by another session. The code behind them, though, is tested:
      - the H.264 switch, through the CLI;
      - the log paths, through `mirror_log_paths`.
    - The Settings rows.
    - The Settings › Diagnostics "Mirror logs" view.

## Performance

Release builds, measured on 2026-12-12 against the base (`9459517`). Other sessions were
building and running emulators at the same time, so expect about ±0.5 % noise on CPU.

**Size** (bytes)

| File | Before | After | Change |
|---|---|---|---|
| `mirrorpilot-gui.exe` | 4,103,168 | 4,184,064 | +80,896 |
| `mirrorpilot.exe` | 2,129,408 | 2,163,712 | +34,304 |
| `adb-mirror-gui.exe` / `adb-mirror.exe` | 760,320 | 760,320 | 0 |
| **Total** | 6,992,896 | 7,108,096 | **+115,200 (+1.6 %)** |

No new crates were added.

**Idle desktop app** (`scripts/bench/Measure-Idle.ps1 -Phones 3`, 30 s window, fake phones,
two runs each, alternating)

| | CPU (one core) | Private memory | Threads | adb calls/s |
|---|---|---|---|---|
| Before | 0.99 %, 0.62 % | 45.63, 46.21 MiB | 13, 12 | 0.633 |
| After | 0.52 %, 1.09 % | 45.62, 45.77 MiB | 12, 12 | 0.633 |

There is no measurable change, as expected:

- Nothing runs while idle. There are no new threads, timers or polling.
- The adb call pattern is identical.

**While mirroring**

- scrcpy writes its log straight into the file, as it did before. Nothing reads it while a
  mirror runs.
- A log is read only in these cases:
  - after a start, by a worker that is already running;
  - when the regular device refresh finds that a phone you wanted mirrored has stopped;
  - when you open the Diagnostics view.
- Input and Group Control paths are untouched.

**Starting**

- GUI starts don't wait. They return as before, and a failure shows up on the next refresh.
- `mirrorpilot start --json`, one fake phone, three runs each:
  - before: 2,292 / 1,737 / 1,635 ms;
  - after: 1,421 / 1,267 / 1,223 ms.
- It is now *quicker*, because it returns once the first frame arrives instead of waiting a
  fixed time. On a phone that fails, it waits until scrcpy exits, up to 8 s (15 s while an
  error is logged or the phone hasn't answered yet).
- App start-up does no new work.

## Left over

- The CLI/MCP wait can't tell a slow, working phone from one that is about to fail until the
  phone answers. On the emulator, under a load average of 16 from other sessions, H.265 took
  about 25 s to fail once; the wait gives up after 15 s and says "Started", and the GUI's
  refresh then shows the reason when the mirror stops. Real phones answer in 1–3 s.
- `input_blocked` (Xiaomi "USB debugging (Security settings)") and the camera-in-use and
  camera-disabled samples are built from Android's and scrcpy's texts, not captured from a
  phone. If scrcpy keeps running when input is blocked, the reason only shows once it stops.
- `start_all` names a phone by its saved name or serial in GUI messages (the worker has no
  model names).
- H.265 is remembered per serial: a phone connected over Wi-Fi and USB has two serials and
  learns it once for each.

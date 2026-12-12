# Automation run history and reports

Branch `claude/feature-run-history-6c2275`, cut from `claude/maturity-integration` (`9459517`).

## What it does

Every automation run is recorded when it ends, whoever started it:

| Started by | Where the hook is |
| :--- | :--- |
| You (Run, Run again) | GUI `main.rs`, `start_selected_automation` (the run thread) |
| The app's schedule (Run every) | GUI `main.rs`, the interval scheduler sets `history_ui.next_trigger` before it starts the run |
| `mirrorpilot run` | `src/bin/mirrorpilot.rs`, `Commands::Run` |
| An AI agent (`run_automation`) | `src/mcp.rs`, with the AI app's name from the MCP handshake and the reason when a pause or a permission change stopped the run |

A record has the automation's id and name, who started it, start and end time (Unix ms), outcome (passed, failed, stopped), why it stopped (agent runs), rounds, steps run, how many step runs failed (the first 20 are kept with their messages), and per phone: outcome, the first failed step with its message, how long until that failure (or the end), and the screenshots the run saved.

Ways to see it:

- **GUI**: **Automations › History** (a Steps / History switch in the top bar). Filters (automation, phone, failed or stopped only), a list of runs, and the picked run's details: phones with results and screenshot thumbnails, failed steps, **Run again**, **Open folder**, **Copy report** (Markdown) and **Clear history** (asks first).
- **CLI**: `mirrorpilot history [--automation X] [--serial S] [--failed] [--limit N] [--json]`, `--report <id|latest>` (Markdown) and `--clear`.
- **MCP**: read-only `list_runs` (`automation`, `serial`, `failed_only`, `limit` up to 200). It is in the Read class in `src/agents.rs`, so it works even when agents may only look, and it only shows the phones in the agent's "Only these phones" list (a run on none of them is left out).

## Design

All code is in two new modules, with small hooks in the existing files (about 50 changed lines in `main.rs`, `mirrorpilot.rs`, `mcp.rs`, `agents.rs`, `lib.rs`, `applog.rs`). `src/automation.rs` and GUI `automations.rs` are not touched, so the editor-upgrades and pictures-manager branches merge cleanly.

- `src/history.rs`: `Recorder` (made before a run, `step_done()` from the progress callback, `finish()` after), the record types, the file, filters, labels, local time and the Markdown report.
- `src/bin/mirrorpilot-gui/history.rs`: `HistoryUi` and the view.

**File.** `run-history.jsonl` in the data folder, one JSON line per run (about 500–900 bytes for 3 phones). Every field is `#[serde(default)]`, so older and newer lines read. Writing:

- An append of one whole line with one `write_all` on a file opened for append, under a lock file (`run-history.lock`, `create_new`). Another process waits up to 2 s; a lock older than 10 s is taken over (a process that died). If the lock can't be had, the line is still appended rather than losing the run.
- Past 1 MiB the file is trimmed, under the same lock: the newest whole runs that fit 768 KiB (at most 2,000) are written to a temporary file that is renamed over the old one (`atomic_write`). So the file never passes 1 MiB, and a trim never meets a half-written line from another process.
- Reading skips lines that don't parse and counts them; the GUI and CLI say how many were skipped. A damaged file is never set aside or emptied.

**Per-phone results.** The runner runs each step on all phones together and returns one message per step, so `automation.rs` didn't need to change: a phone counts as failed at a step when the step's message names it as `serial: why` (the form all broadcast steps and If checks use, also in steps that partly worked, like "OK 2/3 (serial: not found)"). A failed step that names no phone (picture steps, Screenshot, adb missing) fails every phone of the run. Serials match as whole words. Per-phone duration comes from the time each step finished (`step_done`).

**Screenshots.** A Screenshot step saves `<serial>_<unix seconds>.png` in the screenshots folder. When the automation has a Screenshot step, `finish()` lists that folder once and keeps the files of the run's phones whose time is inside the run (at most 50 per phone). Nothing is copied.

**GUI cost.** The history is read when the view opens, then again only when the file's size or time changes, checked at most once a second while the view shows (the app already repaints every 600 ms, so no timer is added). The filtered list is cached and recomputed only when the runs or filters change; the list draws only visible rows (`show_rows`). Thumbnails (at most 12 per run, 240 px) are made on one helper thread for the picked run only, and freed when another run is picked. Leaving the view or the page drops everything it held.

**Local time.** `FileTimeToLocalFileTime` (already in the `windows-sys` features) gives the offset; no new crate.

No new dependencies.

## Verified

- `cargo test`: 11 new unit tests in `history.rs` (per-phone failures, whole-word serials, stopped runs and reasons, damaged lines skipped, old/unknown fields, the 1 MiB cap keeping the newest runs, 8 threads × 25 appends all landing whole with no lock left behind, screenshots found per phone by time, filters, report text) and an end-to-end CLI test (`tests/cli.rs`, `runs_from_the_cli_and_agents_land_in_the_history`): `run` twice through the CLI and once through MCP `run_automation`, MCP `list_runs` (agent name, who started it), a damaged line appended by hand, `history --json`, `--failed`, `--automation`, `--report`, text output and `--clear`, against the fake adb with 3 phones.
- `cargo clippy --all-targets`: clean.
- In the running app (fake phones, throwaway profile): see "In the app" below; the History view itself still needs a look.

## Performance

Measured on the user's PC (about 150% scaling) while six other sessions were building and running an emulator, so CPU numbers are noisy. Baseline: a release build of the base commit `9459517` from a clean export; "after": this branch. Same `Cargo.toml` profile (opt-level "s", fat LTO, stripped).

**Program sizes**

| Program | Before | After | Change |
| :--- | --: | --: | --: |
| `mirrorpilot-gui.exe` | 4,103,168 | 4,204,032 | +100,864 |
| `mirrorpilot.exe` | 2,129,408 | 2,210,304 | +80,896 |
| `adb-mirror.exe`, `adb-mirror-gui.exe` | 385,024 + 375,296 | same | 0 |
| Total | 6,992,896 (6.67 MiB) | 7,174,656 (6.84 MiB) | +181,760 (+2.6%) |

Most of the growth is serde code for the record types and the CLI/MCP text; no new crate.

**Idle** (`scripts/bench/Measure-Idle.ps1`, 3 fake phones, window visible, 20 s, 2 runs each, runs alternated)

| | CPU (% of one core) | Private memory | Threads |
| :--- | --: | --: | --: |
| Before | 0.94 / 1.48 | 46.5 / 47.6 MiB | 13 / 12 |
| After | 0.94 / 0.70 | 46.2 / 45.3 MiB | 12 / 12 |

Unchanged within noise: nothing of the history runs until a run ends or the view opens (no thread, timer or polling).

**Start-up** (`mirrorpilot --version`, 15 alternated runs): 105 ms median before, 90 ms after (noise; no history code runs at start). `scripts/bench/Measure-Cli.ps1` gave the same picture for `list`, `status` and MCP calls (differences went both ways, within run-to-run noise on the busy PC).

**A run's own cost**: `finish()` appends one line (and, only for automations with a Screenshot step, lists the screenshots folder once). Group Control input and mirroring don't touch this code.

**Concurrent writers** (fake phones, scratch profile): six `mirrorpilot run` processes at once while the GUI was open on the same profile: all six lines landed, none damaged, no lock file left. With the file padded to just under 1 MiB, six more at once: the file was trimmed to 787 KB (603 runs), none damaged, all six new runs kept.

## In the app

- The release GUI ran with 3 fake phones (`scripts/demo/Start-DemoGui.ps1`, throwaway profile in the session scratch folder) while CLI runs wrote the history next to it. CLI runs against the fake phones recorded per-phone failures (a `wait_text` timeout naming one phone, a picture step failing all three) and picked up only the screenshot files whose time fell inside the run (a file stamped one second before the start was left out).
- **The History view, checked by eye** with the release GUI, 3 fake phones and the demo profile, at 150% display scaling:
  - With 609 recorded runs (a 790 KB file): the run list scrolls, the filters and **Failed or stopped only** work, and picking a run shows each phone's result, its failed step and a screenshot thumbnail.
  - **Copy report** put the Markdown report on the clipboard, with phone nicknames.
  - **Run again** started the run on the same three phones and switched to Steps to show its progress. The new run was recorded as started by "You".
  - **Clear history** asked first ("Forget all 604 recorded run(s)? ..."), then emptied the list and showed the empty-list hint.
  - Two layout faults found and fixed: the Steps / History switch stretched its frame across the whole top bar, and the date in each run row pushed the phone count off the end. The switch now gets a box its own size, and rows use a short date (`12 Dec 16:42`; the year only for older runs).
- **Memory with the view open** (same 790 KB history, private bytes): 42.2 MiB just after start, 53.4 MiB with History open and three thumbnails, 51.3 MiB a few seconds after going back to Steps. About 2 MiB is spent while the view is open and given back when you leave it.


## Left over

- Picture steps and Screenshot don't say which phone missed, so when they fail every phone of the run is marked failed at that step. Naming the phone needs a change in `automation.rs` (each broadcast result carrying its serial up to the report); left out to keep this branch out of that file.
- A screenshot taken by hand (or by another run on the same phone) inside a run's time window is counted as that run's.
- A run that crashes (caught by the panic guard) is not recorded. A `mirrorpilot run` ended with Ctrl+C is not recorded.
- `cargo fmt` was run on the two new files only: the base branch isn't `cargo fmt` clean, and formatting everything would touch every file the other sessions edit.

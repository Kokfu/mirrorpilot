# Ask me first (agent approvals)

An optional mode on the AI Agents page: MirrorPilot asks the person before an AI agent acts,
and the agent waits for **Allow**, **Deny** or **Allow for 5 minutes**. Off by default.

## Design

**Settings.** `agent_permissions.json` gains an `ask` object (`#[serde(default)]`, so older
files read as "off"):

```json
"ask": { "every": false, "control": true, "install_and_automations": false,
         "open_and_launch": false, "timeout_secs": 45 }
```

**Which tools ask: one place.** `agents::ask_group(tool)` (`src/agents.rs`). It first asks
`tool_class`: a read-only tool never asks. The rest map to a group:

| Group | Tools | Asked with |
|---|---|---|
| Control phones | `tap_text`, `tap_position`, `scroll`, `type_text`, `press_key`, `unlock_devices` | Control phones, or Every |
| Install apps & run automations | `install_apk`, `run_automation` | that box, or Every; `run_automation` also with Control phones or Open links & apps (`AskFirst::asks_for_tool`) |
| Open links & apps | `open_url`, `launch_app` | that box, or Every |
| Other | `start_mirror`, `stop_mirror`, any tool added later that isn't listed as read-only | Every only |

A new read-only tool (pictures, run history) only needs adding to `tool_class`'s read list,
which it needs anyway; a new tool left out of that list is never treated as read-only.

**Order in the MCP server** (`src/mcp.rs`, `call_tool` → `ask_first`): pause
(`PAUSED_BY_HUMAN`) → permission switches (`NOT_PERMITTED`) → refusals that need no question
(named phone not allowed, bad APK path, unknown automation) → ask → re-check pause, switches
and the phone list (the person may have changed them while deciding) → run the tool.

**IPC: small files in `%LOCALAPPDATA%\adb-mirror\agent_approvals\`**
(`src/agents/approvals.rs`), all written with `atomic_write`:

| File | Written by | What |
|---|---|---|
| `gui.json` | GUI, while the setting is on | its pid; a dead pid means "not open" |
| `req-<id>.json` | MCP server, during one call | tool, group, AI app, phones, safe detail, expiry |
| `ans-<id>.json` | GUI only | the answer for that id |
| `grants.json` | GUI only | "Allow for 5 minutes": MCP pid + group + end time |

* `<id>` is 128 bits from `BCryptGenRandom`. The MCP side checks the id inside the answer
  matches; the GUI only reads `req-` files whose name is 32 lower-case hex digits and matches
  the id inside.
* **No polling while idle.** The MCP server waits on `FindFirstChangeNotificationW` for the
  folder, only during a request (it wakes at least once a second to notice a closed GUI). The
  GUI starts one thread, only while the setting is on, that sleeps in
  `WaitForMultipleObjects` on the same kind of notification plus a stop event; on a change it
  sets a flag and calls `request_repaint`. With the setting off there is no thread, no file
  and no extra read: the 2 s refresh already reads `agent_permissions.json`.
* **GUI not running:** no `gui.json`, or its pid isn't a live `*-gui.exe` → the call returns
  `APPROVAL_UNAVAILABLE` at once.
* **Clean-up:** the MCP server removes its request and answer when it finishes. The GUI drops
  requests whose MCP process is gone or that are over time, and answers with no request.
* **Nobody else can approve through MCP:** no tool writes into the data folder (the only file
  writer, `capture_screenshot`, saves `.png` files inside the screenshots folder), and the
  MCP code never writes `ans-` or `grants.json`. Local programs running as the same Windows
  user can write the data folder, as they can `agent_permissions.json` today; that is outside
  what MirrorPilot can guard.
* **Safe summary:** the request holds what the activity log holds (typed text only as its
  number of characters) plus a tap position in percent, the APK file name and the automation's
  name. Agent-chosen text is stripped of line breaks, control characters and invisible
  direction marks, and capped at 200 characters, so it can't make the prompt read differently
  from what will happen.

**GUI** (`src/bin/mirrorpilot-gui/agents_page.rs`): the prompt is an `egui::Area` at the top
centre, above every page, for the oldest request ("2 more waiting" when there are more), with
a countdown. Its buttons stay disabled for 0.7 s after it appears, so a click meant for
something else can't answer it. When the window isn't focused, a new request sends
`ViewportCommand::RequestUserAttention(Critical)`, which flashes the taskbar button until the
window comes to the front (no focus stealing). The AI Agents page has the setting (switch,
**Before every action** / **Only for** boxes, **Wait for an answer** 15 s–5 min), the same
requests as a list, and the 5-minute allowances with **Ask again now**. Recent activity shows
"you allowed", "allowed for 5 min", "you said no", "no answer in time" and
"not asked, MirrorPilot was closed".

**New refusal codes** (text starts with the code, like the others):
`DENIED_BY_HUMAN`, `APPROVAL_TIMEOUT`, `APPROVAL_UNAVAILABLE`. Tool names, tool lists and
replies are unchanged with the setting off. The activity log gains `approval`
(`allowed` / `allowed_for_a_while`), written only when someone was asked.

**Default wait 45 s**, not 60: the MCP TypeScript SDK (used by many AI apps) gives up on a
request after 60 s by default, and an agent that gets `APPROVAL_TIMEOUT` can explain; one
whose client timed out can't.

## Verified

**Unit tests** (`cargo test`: 176 library tests pass, 11 of them new):

- `agents::tests::ask_first_is_off_by_default_and_never_for_read_only_tools`: old files read as
  off; read-only tools never ask, even with Every; the group table; timeout clamped.
- `agents::approvals::tests` (real files in a temp folder, a thread playing the GUI):
  no GUI or a dead GUI pid → Unavailable at once; Allow and Deny reach the waiting call and
  both files are removed; Allow for 5 minutes covers the same pid and group only and expires;
  an unanswered request times out and leaves only `gui.json`; an answer file whose id doesn't
  match is ignored; stale requests (dead MCP, over time, name/id mismatch) and orphan answers
  are cleaned up; agent text is cleaned; ids are random and validated; the watcher announces
  the GUI, wakes on a change and removes `gui.json` when dropped.
- `mcp::tests`: with the setting off `ask_first` passes everything through; a bad APK path is
  refused before asking; the three new codes are logged by code.

**In the running app** (release build, `scripts/demo` fake phones, a scratch profile; an MCP
client script sending newline-delimited JSON-RPC to `mirrorpilot mcp` as `claude-code`;
clicks posted to the demo window, since computer use was busy in another session; screenshots
in the shared notes folder `agent-approvals/`):

| Call | What happened | Reply |
|---|---|---|
| Setting off: `list_devices`, `press_key`, `type_text` | same replies as the 0.8 base build, byte for byte in the text | ok |
| Setting on, GUI closed: `press_key`, `type_text` | no file left behind; `list_devices` still works | `APPROVAL_UNAVAILABLE` in 1–2 ms |
| `press_key HOME`, no answer | prompt "Claude Code wants to press a key · HOME · On every phone it may use", countdown | `APPROVAL_TIMEOUT` after 45.2–46.6 s |
| `type_text "my secret password"` on Bench phone | prompt shows "18 characters", "On Bench phone"; never the text | (timed out) |
| `launch_app` on 2 phones → **Allow for 5 minutes** | grant written for that MCP pid and `open_or_launch` | ok, `approval: allowed_for_a_while` |
| `launch_app` again, all phones | no prompt | ok in 145 ms |
| `tap_text "OK"` → **Deny** | | `DENIED_BY_HUMAN` |
| `press_key BACK` on Test phone B, prompt over the AI Agents page → **Allow** | | ok, `approval: allowed` |
| `open_url` with a right-to-left mark and a line break in the URL → **Deny** | shown as `https://example.com/ evil line` | `DENIED_BY_HUMAN` |

Also checked: the prompt appears over the Devices and AI Agents pages while the window isn't in
front; a click in the first 0.7 s after a prompt appears is ignored (one test click landed
there and did nothing); **Only for** saves `every: false, control: true` and the last ticked
box can't be unticked; turning the switch off saves all four flags off, removes `gui.json` and
stops the watcher, and calls go straight through again; Recent activity lists every outcome.
Taskbar flash, checked with computer use on Windows 11: with the demo window minimised and
not in front, an agent request turned its taskbar button to the highlighted "needs attention"
look with an orange-red bar under it within 2 s. It stayed that way until the button was
clicked; with the window in front the button showed the normal active look again. Closing the
window while the agent waited answered the call with `APPROVAL_UNAVAILABLE` within a second.

## Performance

Local release builds (`opt-level = "s"`, fat LTO), base = `claude/maturity-integration` at
`9459517`, same PC; the PC was busy (six other sessions building, an emulator running), so
compare the columns rather than the absolute values. Only one baseline idle run finished: the
shared single-instance GUI lock kept going to other sessions' test GUIs.

| | Base | With Ask me first | Change |
|---|---:|---:|---:|
| `mirrorpilot-gui.exe` | 4,103,168 B | 4,167,168 B | +62.5 KiB (+1.6%) |
| `mirrorpilot.exe` | 2,129,408 B | 2,157,056 B | +27 KiB (+1.3%) |
| `adb-mirror*.exe` launchers | unchanged | unchanged | 0 |
| GUI idle, 3 fake phones, minimized: CPU (`Measure-Idle.ps1`) | 1.15% | off: 0.99 / 0.99%, on: 0.94 / 1.25% | none measurable (run-to-run spread is larger) |
| GUI idle private memory, same runs | 56.0 MiB | off: 53.4 / 52.8 MiB, on: 58.4 / 52.8 MiB | within run-to-run noise |
| GUI threads | 12 | off: 12–13, on: 12–13 | +1 thread only while the setting is on, asleep in `WaitForMultipleObjects` |
| MCP `tap_position` on named phones, median of 9 (`Measure-Cli.ps1`, 2 runs) | 36.3 / 31.1 ms | 29.7 / 31.3 ms | none |
| MCP `tap_position` on all 3 phones | 70.4 / 70.3 ms | 70.3 / 70.9 ms | none |
| MCP `list_devices` / `get_status` | 32.2 / 30.3, 31.9 / 35.1 ms | 30.2 / 32.2, 31.8 / 35.0 ms | none |

Cost when unused: no thread, no timer, no file reads (the permissions file was already read by
the 2 s refresh and by every MCP call). When on: one sleeping thread in the GUI and one read of
the small `agent_approvals` folder per 2 s refresh. Mirroring, Group Control and start-up don't
run any of this code. During a request the MCP server wakes on folder changes and once a
second.

The GUI's +62.5 KiB is the approvals module (shared with the CLI), the prompt and settings UI,
and serde code for the new types.

## Left over

- An agent's `notifications/cancelled` while it waits isn't read (the stdio loop handles one
  request at a time); the request then ends by itself at its timeout.
- No progress notifications while waiting: an AI app with a client timeout shorter than the
  wait gives up first. Keep **Wait for an answer** short for such apps.
- Turning the setting off while a request waits answers that request with
  `APPROVAL_UNAVAILABLE`, whose wording says the window isn't open.
- A Windows toast notification was left out: it needs WinRT or a registered app id, which is
  heavier than this feature is worth. The taskbar flash and the in-app prompt cover it.
- Old versions (0.8) ignore `ask`, and save `agent_permissions.json` without it if a switch is
  changed there (noted in the CHANGELOG).

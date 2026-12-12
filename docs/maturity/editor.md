# Automation editor upgrades (X10)

Branch `claude/feature-editor-upgrades-08e525`, cut from `claude/maturity-integration`.

## What it adds

- **Undo / Redo** for every change to an automation: buttons next to the automation list,
  and **Ctrl+Z**, **Ctrl+Y** / **Ctrl+Shift+Z** while no text box has the keyboard (inside a
  box, egui's own text undo works on that box).
- **Turn a step off** without deleting it: a tick box in front of each step.
- **Run this step** and **Run from here** in a **▶** menu on each step.
- **Drag to reorder** by a dotted handle on each step, into and out of If blocks.

## Design

### The `enabled` field

`Automation.steps` is now `Vec<Step>`, where `Step` is the old `AutomationStep` plus
`enabled: bool`:

```rust
pub struct Step {
    #[serde(flatten)]
    pub action: AutomationStep,
    #[serde(default = "step_on", skip_serializing_if = "is_step_on")]
    pub enabled: bool,
}
```

- In the JSON a step that is off is the same object plus `"enabled": false`. Steps that are
  on are written exactly as before (tested), so `automations.json`, exports, backups and the
  agents' `list_automations` don't change for anyone who never turns a step off.
- `Step` derefs to `AutomationStep`, so method calls (`summary()`, `picture_mut()`, …) work
  unchanged. Pattern matches and code that builds steps need `.action` / `.into()` /
  `Step::list(vec![…])`. `block_problems` and `block_depths` take any `AsRef<AutomationStep>`
  slice, so both old and new callers work.
- Why a wrapper and not an `enabled` field in every enum variant or a separate list of
  indices: per-variant fields would change every constructor and turn the unit variants
  (`Screenshot`, `Else`, `EndIf`) into structs; a separate index list goes wrong silently when
  something else inserts or removes a step. With the wrapper the flag moves with its step
  through drag, duplicate, undo and import, and code that forgets about it fails to compile
  instead of misbehaving.
- **Else** and **End if** can't be turned off (they follow their If; `Step::is_off` ignores
  the flag on them, also in a hand-edited file). Turning off an **If** leaves out its whole
  block. `steps_off()` works out, for each step, whether a run skips it.

### Runner

`run_automation_with` now calls `run_part_with(…, part, rounds, …)`, which walks the steps
with an index instead of an iterator:

- A step that is off is logged with `ok: true` and *Turned off: skipped* (or *…, with the
  steps up to its End if* for an If, after which the run jumps past its End if). It isn't
  counted in `steps_executed`. The GUI, `mirrorpilot run` and MCP `run_automation` all use
  this runner, so they behave the same.
- `problems()` (what stops **Run**) ignores the step problems of steps that are off; unmatched
  If / Else / End if still count, since the block structure must hold.
- `run_automation_part(automation, serials, part, cancel, progress)` runs a range once.
  `part_to_run(steps, i)` is "Run this step": the step, or an If with its block. "Run from
  here" is `i..len`. Starting inside an If block treats each enclosing If as having held on
  every phone (its Else part then runs on none); starting after an Else runs that part on
  every phone. Step numbers in the log are the automation's own, so the editor highlights
  the right card. `part_problems` checks only the steps in the range.
- `automations.for-0.7.json` is now also written when a step is off, and leaves those steps
  out (0.7 doesn't know the field and would run them).

### Undo / Redo (`edit_history.rs`, GUI only)

Snapshot based. Once at the start and once at the end of the editor's frame,
`EditHistory::observe` compares the selected automation with the copy it saw last; when it
differs, the old copy becomes an undo step. Every way of changing an automation is covered
without each one knowing about the history: step fields, arrows, drag, the tick box,
recording, "Use Open App", cutting out a picture, the name, Repeat, Run every and Run on.

- Typing is coalesced: a change made while the same widget has the keyboard (or the same
  drag value is being dragged) joins the previous undo step. Clicking into a box and then
  typing still makes a new step. A whole recording is one step.
- 50 steps per automation, kept per automation id until the app closes; deleting an
  automation drops its history. Not saved to disk.
- Shortcuts are read only while the Automations page is shown, no text box has the keyboard,
  no run or recording is going and the picture cut-out window is closed.

### Drag to reorder

Each card has a 10 × 20 point dotted handle (`Sense::drag`). Starting a drag puts a
`StepDrag(index)` in egui's drag-and-drop payload. While it is there, the editor draws an
accent line at the gap nearest the pointer (indented to the depth the step would land at),
a small label with the step's number and kind next to the pointer, fades the card being
moved, and scrolls the list when the pointer is within 36 points of its top or bottom.
Letting go moves the step into that gap; **Esc** cancels (egui). Because If blocks are flat
markers (If … Else … End if) in one list, dragging a step between them puts it inside or
outside a block. An If, Else or End if dragged alone moves alone, like with the arrows; a
mismatch shows in red as before, and Undo puts it back. The ↑ ↓ buttons stay for keyboard
users.

## Verified

- `cargo test`: all pass (new tests below). `cargo clippy --all-targets`: clean.
- New library tests (`src/automation.rs`): a step turned off is skipped and logged and not
  counted; an If turned off leaves out its block and isn't checked; steps turned off inside an
  If and in its Else part; Else/End if ignore the flag; `steps_off` for nested blocks;
  Run this step / Run from here inside an If, in its Else part and on the If itself; problems
  ignore steps turned off; the JSON round-trips, omits `enabled` when on, and the old step type
  (what 0.8 has) reads a step with `"enabled": false` and ignores the field; the 0.7 copy
  leaves steps turned off out.
- New GUI tests (`edit_history.rs`): one undo step per change, typing in one field is one
  step, focus then typing still makes a step, redo cleared by a new change, the 50-step bound,
  separate histories per automation.
- `mirrorpilot run` (debug build, fake adb, scratch `LOCALAPPDATA`) on an automation with a
  step turned off: the log line reads `Wait 400ms -> Turned off: skipped`, and the fake adb's
  call log has no command for it.

### In the app

Release build, `scripts/demo` fake phones (2), `LOCALAPPDATA` in a scratch folder, 150 %
display scaling, driven with mouse and keyboard:

- Unticking a step greys it out with an **Off** label; **Ctrl+Z** turned it back on, and
  **Redo** became available.
- Typing three letters into a step's box, then **Esc** and **Ctrl+Z**, took all three back
  in one step; the new typing had cleared Redo.
- Dragging step 1 by its handle showed the drop line (indented inside the If) and a
  "1. Press Button" label at the pointer, faded the card, and dropped it inside the If
  block (renumbered, indented). **Ctrl+Z** put it back.
- **▶ › Run this step on 2 phones** on a Type step: Last run showed only that step,
  "OK on 2/2 device(s)", and the toast "Completed … (1 step(s))".
- **▶ › Run from here** on a 1.5 s Wait: the editor showed "Running: round 1 of 1 · step 9";
  **Stop** ended it ("Stopped … after 0 step(s)"). Undo and Redo were greyed during the run.
- A full run logged the step that is off as *Turned off: skipped*. Unticking the If greyed
  its whole block (steps inside show **Off** with their own tick still set); the next run
  logged *Turned off: skipped, with the steps up to its End if* and "Completed (4 step(s))".
- The saved `automations.json` had `"enabled": false` on those two steps only, and
  `automations.for-0.7.json` left the If block out.
- The unchanged build opened the same file and showed the steps that are off as normal steps
  (it ignores the field), as 0.8 will.

## Performance

Release builds (`cargo build --release`, fat LTO), same PC, measured back to back. The PC
was busy (six other sessions building and running apps), so CPU numbers are noisy.

| | Before (`9459517`) | After | Change |
| :-- | --: | --: | --: |
| `mirrorpilot-gui.exe` | 4,103,168 B | 4,090,880 B | −12,288 B |
| `mirrorpilot.exe` | 2,129,408 B | 2,088,960 B | −40,448 B |
| `adb-mirror.exe` + `adb-mirror-gui.exe` | 760,320 B | 760,320 B | 0 |
| **Programs, total** | **6,992,896 B (6.67 MiB)** | **6,926,848 B (6.61 MiB)** | **−66,048 B (−0.9 %)** |
| GUI idle private memory, 1 fake phone (`Measure-Idle.ps1`, 2 runs) | 44.98 / 44.77 MiB | 44.85 / 46.01 MiB | within noise |
| GUI idle CPU, 1 fake phone, visible (2 runs) | 1.09 / 1.33 % | 1.41 / 1.02 % | within noise |
| GUI idle threads | 11 / 12 | 13 / 11 | within noise |
| adb calls while idle | 0.45 /s | 0.45–0.50 /s | unchanged |

The programs got slightly smaller although code was added; I didn't dig into why (fat LTO
inlines and lays out code differently when the runner changed shape). The size didn't go
up, which is what matters here.

Nothing runs while the editor is idle: no thread, timer or repaint
was added. The only per-frame work, while the Automations page is drawn, is two comparisons
of the selected automation with its last copy (a few small structs), and a copy of it after
each change. The runner adds one `steps_off` pass (a `Vec<bool>`) per run. Mirroring and
Group Control input are not touched (`sync.rs`, `lib.rs` unchanged), and start-up adds
nothing but reading `"enabled"` while parsing `automations.json`. The undo history holds at
most 50 copies of one automation each (a few KB per copy for a typical automation), only
for automations edited since the app started.

## Left over

- Dragging an If doesn't take its block with it (same as the arrows).
- Undo history isn't kept across restarts.
- "Run from here" runs one round, ignoring **Repeat**.
- MCP `run_automation` with a step turned off was checked through the shared runner's tests,
  not by calling the MCP server.
- Ctrl+Z / Ctrl+Y aren't blocked while the **Settings › Backup** window is open over the
  Automations page (they are while the picture cut-out window is open).
- Letting go of a dragged step anywhere (even above the list) moves it to the nearest gap;
  **Esc** cancels.
- The If-text check in the demo fails with the fake adb (it has no screen text to read);
  that is the fake's limit, not this change.

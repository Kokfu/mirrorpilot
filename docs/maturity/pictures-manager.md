# Pictures manager (X6)

Branch `claude/feature-pictures-manager-9350b7`, cut from `claude/maturity-integration`.

## What it does

- **Automations › Pictures** (button next to **Import**): one row per saved picture with a
  96 × 64 pt preview, its name, its size in pixels and on disk, whether it has colour, and
  "Used by Claim (3 steps), Daily (1 step)". Pictures no automation uses get an amber
  **Not used** pill. **Find a picture** filters by name, **Only unused** shows just the
  unused ones, **Delete N unused…** deletes them after one question, **Open folder** opens
  the `pictures` folder. Steps that name a picture that isn't saved are listed under
  **Missing pictures**.
- **Rename**: type the new name in the row. When steps use the picture it asks "Rename 'A'
  to 'B'? 3 step(s) will use the new name: …" first. The `.png` and its `.json` (where it
  was cut out) are renamed, every step that uses it (Tap picture, Watch picture, If picture
  shown, Wait until picture gone) gets the new name, and automations are saved. A name
  already taken, an empty name or a Windows device name (`CON`, `COM1`…) is refused with a
  plain message. A change of case only is allowed.
- **Delete**: asks first, and when automations use the picture the question is red and
  names them. The files go to the **Recycle Bin** (`SHFileOperationW` with
  `FOF_ALLOWUNDO`), so a mistake can be undone there.
- Renaming and deleting are off while an automation runs.
- **CLI**: `mirrorpilot pictures [list] [--json]`, `mirrorpilot pictures rename <name>
  <new name>`, `mirrorpilot pictures delete <name> [--force]`. Names are matched in any
  case. Delete refuses a picture that automations use unless `--force`. Rename puts the
  picture back if saving automations fails, and tells you to reopen the app if it's open
  (the app keeps automations in memory and would save the old names back, the same as
  `mirrorpilot restore`).
- **MCP**: `list_pictures` (read-only, `ToolClass::Read`, so it works while agents are
  paused, like `list_automations`). It returns `pictures` (name, width, height,
  file_bytes, colour, has_cut, used_by) and `missing`. Renaming and deleting are not
  offered to agents: no existing permission fits changing the person's saved data, and a
  deleted picture silently breaks automations.
- **Export / Import**: Export adds `"pictures": { "<clean name>": { "png_base64": "…",
  "cut": {…} } }` at the end of the automation JSON, for the pictures its steps use (custom
  Unlock PINs stay hidden as before). Pictures not saved on this PC are left out and the
  toast says so. Import (paste or **From file…**) reads one automation, a list or a whole
  `automations.json`, each optionally with `pictures`. A picture already saved with the
  same bytes is left alone; one saved with different bytes opens **Pictures with the same
  name**: **Replace** (the old one goes to the Recycle Bin), **Keep both** (saved as
  `name 2`, the imported steps are changed to use it), **Keep mine**, or **Cancel import**.

## Design

- Library code is in a new module, `src/pictures.rs`, so the busy `src/automation.rs` is
  untouched. It uses the existing `AutomationStep::picture()` / `picture_mut()`.
- A step uses a picture when `clean_picture_name(step)` and the file name are equal
  ignoring case: that is how the step finds its file on Windows.
- Listing reads only the first 26 bytes of each PNG (the IHDR header) for the size and
  colour type; nothing is decoded.
- GUI (`src/bin/mirrorpilot-gui/pictures_manager.rs`): the window state lives in
  `Option<PicturesManager>` and is dropped on close, with its textures. Previews are
  decoded only when their row is visible (`ui.is_rect_visible`), at most 3 per frame,
  shrunk to fit `96 × 64 pt × pixels-per-point` (144 × 96 px at 150%) with the existing
  `imagematch::shrink_rgba`, and cached by picture with the file's change time, so a
  replaced picture gets a new preview. "Used by" is worked out from the in-memory
  automations each frame the window is open (a few hundred steps at most), so edits made
  while it is open show at once.
- Export/Import reuse the backup's base64 and free-name helpers (`backup.rs`, now
  `pub(crate)`). The exported JSON is the automation struct flattened with the pictures
  map, so the readable part keeps its order and comes first. Older builds ignore the
  unknown `pictures` key (no `deny_unknown_fields`), so 0.8 imports new exports without
  the pictures.
- Import checks every picture before writing anything: the name must be one MirrorPilot
  saves (`is_clean_picture_stem`, no device names, so no path tricks), base64 must decode,
  the bytes must be a PNG that decodes, at most 8 MB each and 500 per import. Bad ones
  are left out and named in the toast.
- New Windows API use: `Win32_UI_Shell` feature of the existing `windows-sys` crate for
  `SHFileOperationW`. No new crate.

Also fixed on the way: a backup restored with **Add to mine** now points **If picture
shown** and **Wait until picture gone** steps at a picture kept as `name 2` (it only did
Tap picture and Watch picture).

## Verified

- **Tests** (`cargo test`, all pass): 8 new in `src/pictures.rs` (list with sizes and users
  in any case, missing pictures, rename with files and steps following and every refusal,
  delete with its cut-out file, export carries pictures and PINs stay hidden, import on a
  PC without them, same import twice, Replace / Keep mine / Keep both, old exports, lists
  and whole `automations.json` with a BOM, bad pictures left out), a CLI parse test, the
  MCP tool count and `tool_class("list_pictures")`, and the backup Add-to-mine test now
  covers an If picture shown step. `cargo clippy --all-targets` is clean. The two new
  files are `rustfmt`-formatted; the repo as a whole isn't `cargo fmt`-clean (22 files
  differ before this change), so I didn't reformat files other branches are editing.
- **CLI**, release build, scratch `LOCALAPPDATA`: `pictures` lists 5 pictures with sizes,
  users, "2 of 5 not used" and the missing `Loading circle`; `delete` of a used picture is
  refused with the users named (exit 1); `rename "reward chest" "Chest"` renamed the file
  and 2 steps in `automations.json`; renaming onto `close x` was refused; `delete "Old
  banner"` sent it to the Recycle Bin; `--json` gives `folder`, `pictures`, `missing`.
- **MCP**: `initialize` + `tools/call list_pictures` over stdio returned the same lists;
  the call was logged in the activity log like other read tools.
- **GUI**, at 150% scaling with the scratch profile and a fake phone. Computer use was held
  by another session and the single GUI slot was busy with the sibling sessions' test
  apps, so I ran a temporary build (never committed) with its own single-instance lock
  that drove the Pictures window through its states from inside the app and saved egui
  screenshots: the list with previews and "Not used" pills, the red delete question that
  names the automations, **Only unused** with **Delete 2 unused…**, the rename question,
  a real rename (2 steps followed), Import of an export carrying a different `Close X`
  (the **Pictures with the same name** question appeared), **Keep both** (saved `Close X
  2` and `Gold star`, toast "Imported 'Shared by a friend' (2 pictures saved, 'Close X'
  kept as 'Close X 2')"), and Export of the imported automation carrying both pictures.
  With 5 pictures, only the 4 rows on screen had previews decoded. Screenshots are in the
  group's notes folder (`pictures-manager-shots`). Not clicked by hand: the buttons
  themselves, **Open folder**, the Windows file picker and the clipboard.

### Performance

Release builds, same PC, before = `claude/maturity-integration` at `9459517`.

| | Before | After | Change |
|---|---|---|---|
| Programs on disk (4 files) | 6,992,896 bytes | 7,124,480 bytes | +131,584 (+1.9%) |
| `mirrorpilot-gui.exe` | 4,103,168 | 4,180,480 | +77,312 |
| `mirrorpilot.exe` | 2,129,408 | 2,183,680 | +54,272 |
| GUI idle private memory, 1 / 3 fake phones (`Measure-Idle.ps1`) | 44.96–45.36 / 45.72–45.86 MiB | 45.39–45.65 / 45.71–45.72 MiB | none |
| GUI idle CPU, 1 phone, back-to-back pairs | 0.78%, 2.71% | 0.42%, 3.28% | noise (the PC was busy with other builds) |
| `mirrorpilot --json pictures`, 200 pictures, incl. process start | | 36–49 ms (vs 16–19 ms for `automations`) | |

A first version was +146 KB; most of it was serde code for `#[serde(flatten)]` and for
reading automations out of a `serde_json::Value`. Export now writes the automation as
before and adds the pictures after it, and Import reads automations with the same reader
as `automations.json`, which saved 14 KB in the GUI. The rest is the window, the CLI
subcommands (clap) and the listing and import code.

Costs nothing while unused: no thread, timer or file watch. With the window closed, a
frame does two `Option` checks. With it open, "used by" is worked out from memory each
frame (a few hundred steps at most) and previews are decoded at most 3 per frame, only
for visible rows, at 144 × 96 px (about 55 KB of texture each at 150%), and freed when
the window closes. Mirroring, Group Control input and start-up don't touch any of it
(the picture list at start-up is the same `list_pictures` as before).

## Left over

- The app doesn't notice automations changed by the CLI while it's open (true before this
  change for `restore` too). `mirrorpilot pictures rename` says to reopen the app.
- Export still goes to the clipboard only. A picture-heavy export is fine there (a 100×100
  colour cut-out is about 10–30 KB of base64), but a "Save to file…" next to it would be
  nicer. Import from file keeps its 5 MB limit.
- No preview in the step editor's picture menu; the manager is the place to see them.

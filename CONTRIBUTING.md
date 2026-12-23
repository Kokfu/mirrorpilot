# Contributing to MirrorPilot

Thank you for helping make **MirrorPilot** (formerly ADB Mirror) faster, cleaner, and more reliable!

## Design Philosophy

MirrorPilot is built around three non-negotiable principles:

1. **Ultra-lightweight native binaries** — Keep the combined Windows release around ~6 MB with zero Electron, JVM, Python, or external DLL runtimes. Avoid heavy crate dependencies when standard Rust or Win32 APIs suffice.
2. **Zero-friction UX for both humans and AI agents** — Everything should work smoothly with one click in the GUI *and* cleanly via `--json` CLI or `mirrorpilot mcp` stdio without console popups or hanging pipes.
3. **Privacy by default** — Device PINs/notes stay strictly local under `%LOCALAPPDATA%\adb-mirror\` (encrypted via Windows DPAPI). Never commit personal configs, serials, PINs, or screenshots to the repository.

## Development Setup (Windows)

### Prerequisites
- [Rust (stable)](https://rustup.rs/) with `clippy`
- `scrcpy` and `adb` (`winget install Genymobile.scrcpy Google.PlatformTools`)
- At least one Android device (USB or Wi-Fi ADB) for live testing

### Build, Test, and Lint

```powershell
# Run unit tests
cargo test

# Enforce zero Clippy warnings across all targets
cargo clippy --all-targets -- -D warnings

# Build optimized release binaries
cargo build --release

# Check that the release programs need no Visual C++ Redistributable
powershell -ExecutionPolicy Bypass -File scripts\Test-ExeImports.ps1

# Test install.ps1 and uninstall.ps1 (doesn't touch your PATH or your MirrorPilot install)
powershell -ExecutionPolicy Bypass -File scripts\Test-InstallScripts.ps1

# Check that the window opens (close MirrorPilot first; uses its own empty profile)
powershell -ExecutionPolicy Bypass -File scripts\Test-GuiStart.ps1

# Install to %LOCALAPPDATA%\Programs\MirrorPilot\ + Start menu/Desktop shortcuts (data stays in %LOCALAPPDATA%\adb-mirror\)
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

## Architecture Overview

| File | Responsibility |
| :--- | :--- |
| `src/lib.rs` | Core ADB/scrcpy discovery, process & port lifecycle, DPAPI note encryption, window tiling, UI tree parsing, and concurrent broadcast actions |
| `src/sync.rs` | Windows `WH_MOUSE_LL` / `WH_KEYBOARD_LL` Sync Control hooks, `monkey --port` TCP fast-path, serial `adb shell` fallback, and live macro recorder |
| `src/automation.rs` | No-code visual automation schema, starter templates, foreground app detection, and cancellable multi-device runner |
| `src/mcp.rs` | Pure-Rust JSON-RPC 2.0 MCP stdio server (20 tools, optional base64 vision blocks, `PAUSED_BY_HUMAN` guard) |
| `src/agents.rs` | AI agent permissions (control / install & automations / allowed phones), activity log and connected-client registry |
| `src/brand.rs` | Product names, data-folder and mutex names, legacy (`adb-mirror`) identity |
| `src/bin/mirrorpilot.rs` | Structured CLI (`--json` on every subcommand) |
| `src/bin/mirrorpilot-gui/` | Native `eframe`/`egui` desktop GUI (one module per page; `theme.rs`, `widgets.rs`, `icons.rs` for the look; `startup.rs` opens the window with OpenGL or Direct3D 12) |
| `src/bin/legacy_alias/` | `adb-mirror.exe` / `adb-mirror-gui.exe`: tiny launchers that forward to the MirrorPilot programs. **Their output must stay identical to ADB Mirror's**: don't print from them, and keep the `adb-mirror` branch in `parse_cli` / `brand::legacy_invocation()` |
| `build.rs` | Embeds the app icon (from `mark_raster.rs`) as a Windows resource |
| `.cargo/config.toml` | Builds the C runtime into the programs, so they need no Visual C++ Redistributable (a `RUSTFLAGS` environment variable replaces it) |
| `install.ps1`, `uninstall.ps1` | Per-user installer and an uninstaller that keeps user data unless asked |

## Submitting a Pull Request

1. Fork the repository and create a descriptive branch (`git checkout -b fix/my-improvement`).
2. Add or update unit tests for any parsing, protocol, or validation logic you touch.
3. Ensure `cargo test`, `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` all pass with zero warnings.
4. Keep PRs focused and include a short summary of what changed and how you tested it (including Android version/OEM if applicable).
5. Update `README.md`, `GUIDE.md`, and `CHANGELOG.md` when adding user-facing features or CLI flags.

## Reporting Issues

Please use the GitHub Issue templates and attach the output of `mirrorpilot doctor --json` (redacting any private IPs if desired) along with any relevant log lines from `%LOCALAPPDATA%\adb-mirror\logs\`.

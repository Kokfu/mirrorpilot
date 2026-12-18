<!--
Release-notes template. Copy into the GitHub release body and fill in every {{…}}.
Screenshots: use files from docs/assets/screens (demo data only, never real phones).
Get the checksum with:  (Get-FileHash .\mirrorpilot-v{{VERSION}}-windows-x64.zip -Algorithm SHA256).Hash
-->

![MirrorPilot {{VERSION}}](https://raw.githubusercontent.com/Kokfu/mirrorpilot/v{{VERSION}}/docs/assets/screens/devices-dark.png)

**MirrorPilot {{VERSION}}** · Windows 10/11 x64 · {{ZIP_SIZE}} MiB download · free (MIT)

{{ONE_SENTENCE_SUMMARY: what's the single most useful change for a normal user?}}

## Install

1. Install the phone tools once: `winget install Genymobile.scrcpy Google.PlatformTools` (or click **Install** in the app's setup guide).
2. Download **`mirrorpilot-v{{VERSION}}-windows-x64.zip`** below, unzip it, and run **`install.ps1`** (right-click → Run with PowerShell). Or just double-click `mirrorpilot-gui.exe` to run it without installing.
3. Follow the setup guide in the app to connect your first phone.

Already installed? Click **Update now** in Settings › Updates (MirrorPilot can stay open). On 0.9.0 or older, paste this into PowerShell once: `irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex`. Your phones, names, PINs and automations are kept.

## What's new

### {{HEADLINE_FEATURE}}

{{Two or three plain sentences. What can people do now that they couldn't before?}}

<img src="https://raw.githubusercontent.com/Kokfu/mirrorpilot/v{{VERSION}}/docs/assets/screens/{{SCREEN}}.png" width="720" alt="{{ALT_TEXT}}">

### Also in this release

- {{Change, in user words}}
- {{Change}}

### Fixed

- {{Bug, as the user saw it}} ({{#issue}})

## Before you update

- {{Breaking changes, renamed commands, new defaults. Write "Nothing to do." if none.}}

## Known issues

- {{Issue and workaround, or "None known."}}

## Checksums (SHA-256)

| File | SHA-256 |
| :-- | :-- |
| `mirrorpilot-v{{VERSION}}-windows-x64.zip` | `{{SHA256}}` |

Measured for this release (`scripts/Measure-Desktop.ps1`, {{MACHINE}}): app {{APP_MIB}} MiB on disk, {{IDLE_MIB}} MiB memory when idle, window ready in {{STARTUP_MS}} ms.

Full list of changes: [CHANGELOG.md](https://github.com/Kokfu/mirrorpilot/blob/v{{VERSION}}/CHANGELOG.md) · Compare: [`v{{PREVIOUS}}...v{{VERSION}}`](https://github.com/Kokfu/mirrorpilot/compare/v{{PREVIOUS}}...v{{VERSION}})

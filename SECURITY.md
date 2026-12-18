# Security policy

MirrorPilot (formerly ADB Mirror) controls real phones, and it can let AI agents control them. Please report security problems privately so they can be fixed before anyone else learns about them.

## Report a vulnerability

1. Open the repository's **Security** tab and click **Report a vulnerability** (GitHub private vulnerability reporting).
2. Describe what an attacker could do, the steps to reproduce, and the MirrorPilot version (`mirrorpilot --version`).
3. Leave out anything personal: phone serials, IP addresses, PINs, screenshots of real notifications.

Please don't open a public issue for a security problem. You'll get a reply within 7 days. Once a fix is released, the advisory is published with credit to you, unless you'd rather stay anonymous.

## Supported versions

| Version | Security fixes |
| :-- | :-: |
| Latest release | Yes |
| Older releases | No. Please update. |

## What counts as a security problem

Examples worth reporting:

- An AI agent (through `mirrorpilot mcp`) can tap, type, install or run an automation while agents are **paused**, or on a phone or action that the **What agents may do** switches block.
- A saved phone PIN or note can be read by another Windows user, or leaves the machine.
- A crafted file (automation JSON, APK name, device name, MCP request) makes MirrorPilot run commands it shouldn't.
- The installer or uninstaller deletes or overwrites files outside its own folders.

These are expected behaviour, not vulnerabilities:

- Anyone who can run programs as your Windows user can control your phones. MirrorPilot is a local tool and trusts the logged-in user.
- With agents **allowed**, an AI app you connected can do whatever the switches permit. That is the feature. Take over (pause) whenever you need to.
- USB debugging lets a computer you've approved control the phone. That's how Android works.
- **Ask me first** protects only against agents limited to MCP. An AI app with its own file or shell tools (Claude Code, Cursor) runs as your Windows user, so it could write the approval files in the data folder itself. If you need a human in the loop for such an app, pause agents or turn off its file and shell tools.
- AI agents read what's on the phone's screen, and an app or web page there can show text written to mislead them (prompt injection). Pause and the switches on the AI Agents page are the control, so allow agents only what the task needs.

## How MirrorPilot protects you

- **Local only.** No account and no telemetry. The app only talks to your phones through `adb`, plus a local `127.0.0.1` connection for fast group control.
- **One optional internet request: the update check.** It's off unless you turn it on (Settings › Updates, at most once a day) or run `mirrorpilot update-check`. It asks GitHub's public releases API (`api.github.com`) for the latest MirrorPilot and scrcpy version numbers, using Windows' own `curl.exe` over HTTPS with a fixed User-Agent (`MirrorPilot-update-check`). GitHub sees your IP address, as with any web request, but nothing else about you or your phones is sent. The check itself never downloads anything.
- **Update now only installs a checked release.** Settings › Updates › **Update now** and `mirrorpilot update` download only from `https://github.com/Kokfu/mirrorpilot/releases/download/`, install nothing unless the zip matches the SHA-256 published with the release and its `mirrorpilot.exe` reports the expected version, and run the `install.ps1` inside as you (no admin rights). The SHA-256 shows the download is complete and unchanged on the way; because it comes from the same release, it can't prove who published the release. The programs aren't code-signed yet.
- **Agents start paused** on new installs. While paused, AI apps can look but every action is refused with `PAUSED_BY_HUMAN`, and an automation an agent already started stops within a moment. If the pause file is unreadable, MirrorPilot treats agents as paused. If the switches file (`agent_permissions.json`) is unreadable, agents may only look. If it's missing, all switches count as on (as before they existed).
- **Deny by default.** Only a fixed list of read-only MCP tools is allowed without the "Control phones" permission. Any new tool is blocked until it's added to that list.
- **Encrypted PINs and notes.** Saved with Windows DPAPI, so only your Windows account on this PC can read them.
- **Activity log.** The last ~100 agent actions are kept in `agent_activity.jsonl` in the data folder and shown on the AI Agents page.

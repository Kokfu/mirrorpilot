# scrcpy log samples

Samples of what scrcpy writes when a mirror fails, for the tests in `src/mirrorlog.rs`. Each
starts with the line MirrorPilot writes (`MirrorPilot started scrcpy with: ...`).

- Captured from scrcpy 4.1 and the Android 11 test emulator (2026-12-12), with phone serials
  and paths replaced: `h265_no_encoder`, `camera_android11`, `unknown_option_frobnicate`,
  `encoder_not_found`, `not_found`, `port_in_use`, `device_disconnected`.
- Captured from scrcpy 4.1 and redroid 12 in Docker (2026-12-13), with `--keyboard=uhid` while
  `/dev/uhid` was root-only (`uhid_permission_denied`) and then without the host's `uhid`
  module (`uhid_no_device`; its stack trace is shortened).
- Put together from scrcpy's own message texts (its source on GitHub) for failures the
  emulator can't produce: `h265_codec_exception`, `hyperos_unlock_drop`, `camera_in_use`,
  `camera_disabled`, `camera_not_found`, `new_display_android9`, `new_display_refused`,
  `unknown_option_windows`, `unrecognized_option`, `server_mismatch`, `unauthorized`,
  `offline`, `inject_events`, `closed_by_user`. The `INJECT_EVENTS` line is Android's own text.

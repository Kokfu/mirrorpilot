//! Single source of truth for product identity (MirrorPilot, formerly ADB Mirror), plus the one-time, non-destructive
//! migration of user data from the legacy `ADB Mirror` product.
//!
//! Every user-visible name, executable name, data-directory name and MCP identity is
//! defined here so that a rename is a change to this file only. The legacy values are
//! kept so that existing installs keep working (see `docs/design/rebrand-plan.md`, decision D5).
//!
//! **Compatibility rule for the first MirrorPilot release:** the data folder
//! (`%LOCALAPPDATA%\adb-mirror`), the screenshots folder and the GUI single-instance mutex
//! deliberately keep their legacy values, so `adb-mirror` and `mirrorpilot` share one
//! config, one pause state and one running cockpit. `migrate_legacy_data` is kept, tested,
//! for a later release that moves the folder; nothing calls it yet.

use std::fs;
use std::path::{Path, PathBuf};

/// Human-facing product name (window titles, shortcuts, docs).
pub const PRODUCT_NAME: &str = "MirrorPilot";
/// One-line positioning used in `--help`, About and the README.
pub const TAGLINE: &str = "Mirror. Control. Automate.";
/// CLI binary / command name.
pub const CLI_NAME: &str = "mirrorpilot";
/// GUI binary name (without `.exe`).
pub const GUI_NAME: &str = "mirrorpilot-gui";
/// Identity reported in the MCP `initialize` handshake and used as the suggested
/// `mcpServers` key in client configs.
pub const MCP_SERVER_NAME: &str = "mirrorpilot";
/// Folder under `%LOCALAPPDATA%` that holds config, sessions, automations and logs.
/// Unchanged from ADB Mirror for the first release (no move, no copy).
pub const DATA_DIR_NAME: &str = legacy::DATA_DIR_NAME;
/// Folder name a future release may move data into (via `migrate_legacy_data`).
pub const FUTURE_DATA_DIR_NAME: &str = "MirrorPilot";
/// Folder under `Pictures` for screenshots. Unchanged so existing shots stay in one place.
pub const SCREENSHOTS_DIR_NAME: &str = legacy::SCREENSHOTS_DIR_NAME;
/// Named mutex guarding the single GUI instance, shared by `mirrorpilot-gui` and
/// `adb-mirror-gui` so the two launchers never run two cockpits at once.
pub const GUI_MUTEX_NAME: &str = legacy::GUI_MUTEX_NAME;
/// Repository slug (docs, `--version`, About).
pub const REPO_URL: &str = "https://github.com/Kokfu/mirrorpilot";

/// Set by the deprecated `adb-mirror` launcher on the `mirrorpilot` it starts, holding the
/// name the launcher was invoked as. Its presence means "behave exactly like `adb-mirror`".
pub const INVOKED_AS_VAR: &str = "MIRRORPILOT_INVOKED_AS";

static LEGACY_INVOCATION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Records that this process was started as `adb-mirror` (called once, at CLI startup).
pub fn set_legacy_invocation(on: bool) {
    LEGACY_INVOCATION.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// True when the CLI runs as the deprecated `adb-mirror` command, whose output must not change.
pub fn legacy_invocation() -> bool {
    LEGACY_INVOCATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Command name to show in CLI messages (`adb-mirror` when started under that name).
pub fn cli_name() -> &'static str {
    if legacy_invocation() {
        legacy::CLI_NAME
    } else {
        CLI_NAME
    }
}

/// Product name for CLI output (`ADB Mirror` when started as `adb-mirror`).
pub fn cli_product_name() -> &'static str {
    if legacy_invocation() {
        legacy::PRODUCT_NAME
    } else {
        PRODUCT_NAME
    }
}

/// Name in the MCP `initialize` reply: unchanged (`adb-mirror`) for clients that start the
/// old command, `mirrorpilot` for the new one.
pub fn mcp_server_name() -> &'static str {
    if legacy_invocation() {
        legacy::MCP_SERVER_NAME
    } else {
        MCP_SERVER_NAME
    }
}

/// Pre-rebrand identity. Kept for migration and the deprecated `adb-mirror` alias.
pub mod legacy {
    pub const PRODUCT_NAME: &str = "ADB Mirror";
    pub const CLI_NAME: &str = "adb-mirror";
    pub const GUI_NAME: &str = "adb-mirror-gui";
    pub const MCP_SERVER_NAME: &str = "adb-mirror";
    pub const DATA_DIR_NAME: &str = "adb-mirror";
    pub const GUI_MUTEX_NAME: &str = "Local\\ADB_Mirror_GUI_SingleInstance";
    pub const SCREENSHOTS_DIR_NAME: &str = "ADB Mirror";
}

/// User state files that are copied from the legacy data directory.
///
/// Binaries (`adb-mirror*.exe`, `.ico`) that `install.ps1` historically placed in the same
/// folder are deliberately *not* copied: the new installer lays down its own.
pub const MIGRATED_FILES: &[&str] = &[
    "config.json",      // options, aliases, saved Wi-Fi hosts, DPAPI-encrypted notes/PINs
    "automations.json", // user routines
    "agent_pause.json", // Human Takeover state — carried over so a pause is never silently lifted
];

/// Marker written into the new data directory after a migration attempt.
pub const MIGRATION_MARKER: &str = "MIGRATED_FROM_ADB_MIRROR.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationOutcome {
    /// No legacy directory exists: fresh install.
    NothingToMigrate,
    /// The new directory already holds user state (or a marker): never overwrite it.
    AlreadyMigrated,
    /// Files were copied. The legacy directory is left untouched.
    Migrated { copied: Vec<String> },
}

/// Copies user state from `legacy_dir` into `new_dir` exactly once.
///
/// Guarantees (covered by unit tests):
/// * never deletes, moves or modifies anything in `legacy_dir`;
/// * never overwrites a file that already exists in `new_dir`;
/// * runs at most once (a marker file records the attempt);
/// * DPAPI-encrypted notes stay valid: DPAPI blobs are bound to the Windows user, not
///   to a path, and no extra entropy is used, so a byte-for-byte copy decrypts as before.
pub fn migrate_legacy_data(legacy_dir: &Path, new_dir: &Path) -> Result<MigrationOutcome, String> {
    if !legacy_dir.is_dir() {
        return Ok(MigrationOutcome::NothingToMigrate);
    }
    if new_dir.join(MIGRATION_MARKER).exists() || new_dir.join("config.json").exists() {
        return Ok(MigrationOutcome::AlreadyMigrated);
    }
    fs::create_dir_all(new_dir).map_err(|e| format!("create {}: {e}", new_dir.display()))?;

    let mut copied = Vec::new();
    for name in MIGRATED_FILES {
        let src = legacy_dir.join(name);
        let dst = new_dir.join(name);
        if src.is_file() && !dst.exists() {
            fs::copy(&src, &dst).map_err(|e| format!("copy {name}: {e}"))?;
            copied.push((*name).to_string());
        }
    }

    let marker = format!(
        "{PRODUCT_NAME} copied your {} data on first launch.\n\
         Source (left untouched): {}\n\
         Files copied: {}\n\
         You can delete the old folder once you no longer use {}.\n",
        legacy::PRODUCT_NAME,
        legacy_dir.display(),
        if copied.is_empty() { "none".to_string() } else { copied.join(", ") },
        legacy::PRODUCT_NAME,
    );
    fs::write(new_dir.join(MIGRATION_MARKER), marker)
        .map_err(|e| format!("write migration marker: {e}"))?;
    Ok(MigrationOutcome::Migrated { copied })
}

/// `%LOCALAPPDATA%`. Off Windows `$XDG_DATA_HOME` or `~/.local/share`; the temp dir only
/// when none of these is usable. See [`data_root_from`].
pub fn local_app_data_root() -> PathBuf {
    data_root_from(
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("XDG_DATA_HOME"),
        std::env::var_os("HOME"),
        cfg!(windows),
        std::env::temp_dir(),
    )
}

/// Picks the data root from the environment values. A value that is empty or not an
/// absolute path is ignored, so data never lands relative to the current folder.
pub(crate) fn data_root_from(
    local_app_data: Option<std::ffi::OsString>,
    xdg_data_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    windows: bool,
    temp: PathBuf,
) -> PathBuf {
    let absolute = |v: Option<std::ffi::OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(local) = absolute(local_app_data) {
        return local;
    }
    if !windows {
        if let Some(xdg) = absolute(xdg_data_home) {
            return xdg;
        }
        if let Some(home) = absolute(home) {
            return home.join(".local").join("share");
        }
    }
    temp
}

/// Legacy `%LOCALAPPDATA%\adb-mirror` folder (may not exist).
pub fn legacy_data_dir() -> PathBuf {
    local_app_data_root().join(legacy::DATA_DIR_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_release_shares_state_with_legacy_install() {
        assert_eq!(DATA_DIR_NAME, "adb-mirror");
        assert_eq!(SCREENSHOTS_DIR_NAME, "ADB Mirror");
        assert_eq!(GUI_MUTEX_NAME, "Local\\ADB_Mirror_GUI_SingleInstance");
        assert_eq!(legacy::CLI_NAME, "adb-mirror");
    }

    #[test]
    fn data_root_ignores_empty_and_relative_values() {
        use std::ffi::OsString;
        let tmp = std::env::temp_dir();
        let abs = |name: &str| tmp.join(name);
        let os = |p: &Path| Some(OsString::from(p));
        let temp = || PathBuf::from("TEMP");
        // A valid LOCALAPPDATA is used exactly as given, on Windows and elsewhere.
        let local = abs("Local");
        assert_eq!(data_root_from(os(&local), None, None, true, temp()), local);
        assert_eq!(data_root_from(os(&local), os(&abs("xdg")), None, false, temp()), local);
        // Empty or relative values are skipped.
        for bad in ["", ".", "rel\\dir", "rel/dir"] {
            let bad = Some(OsString::from(bad));
            assert_eq!(data_root_from(bad.clone(), None, None, true, temp()), temp());
            assert_eq!(data_root_from(bad.clone(), bad.clone(), bad, false, temp()), temp());
        }
        // Off Windows: XDG_DATA_HOME, then ~/.local/share, then temp.
        let xdg = abs("xdg");
        let home = abs("home");
        assert_eq!(data_root_from(None, os(&xdg), os(&home), false, temp()), xdg);
        assert_eq!(
            data_root_from(Some("".into()), Some("x".into()), os(&home), false, temp()),
            home.join(".local").join("share")
        );
        assert_eq!(data_root_from(None, None, None, false, temp()), temp());
        // On Windows XDG/HOME aren't used.
        assert_eq!(data_root_from(None, os(&xdg), os(&home), true, temp()), temp());
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dp-migrate-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_install_has_nothing_to_migrate() {
        let root = scratch("fresh");
        let out = migrate_legacy_data(&root.join("adb-mirror"), &root.join("MirrorPilot")).unwrap();
        assert_eq!(out, MigrationOutcome::NothingToMigrate);
        assert!(!root.join("MirrorPilot").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn copies_state_once_and_leaves_legacy_untouched() {
        let root = scratch("copy");
        let old = root.join("adb-mirror");
        let new = root.join("MirrorPilot");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.json"), br#"{"device_notes":{"x":"dpapi:00ff"}}"#).unwrap();
        fs::write(old.join("automations.json"), b"[]").unwrap();
        fs::write(old.join("adb-mirror.exe"), b"MZ").unwrap();

        let out = migrate_legacy_data(&old, &new).unwrap();
        assert_eq!(
            out,
            MigrationOutcome::Migrated {
                copied: vec!["config.json".into(), "automations.json".into()]
            }
        );
        // byte-identical copy (DPAPI blobs must survive verbatim)
        assert_eq!(
            fs::read(new.join("config.json")).unwrap(),
            fs::read(old.join("config.json")).unwrap()
        );
        // legacy untouched, binaries not copied
        assert!(old.join("config.json").exists());
        assert!(old.join("adb-mirror.exe").exists());
        assert!(!new.join("adb-mirror.exe").exists());
        assert!(new.join(MIGRATION_MARKER).exists());

        // second run is a no-op even if the legacy config changes later
        fs::write(old.join("config.json"), b"{}").unwrap();
        assert_eq!(migrate_legacy_data(&old, &new).unwrap(), MigrationOutcome::AlreadyMigrated);
        assert_ne!(fs::read(new.join("config.json")).unwrap(), b"{}".to_vec());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn never_overwrites_existing_new_state() {
        let root = scratch("keep");
        let old = root.join("adb-mirror");
        let new = root.join("MirrorPilot");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("config.json"), b"old").unwrap();
        fs::write(new.join("config.json"), b"new").unwrap();
        assert_eq!(migrate_legacy_data(&old, &new).unwrap(), MigrationOutcome::AlreadyMigrated);
        assert_eq!(fs::read(new.join("config.json")).unwrap(), b"new");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn carries_over_human_takeover_pause() {
        let root = scratch("pause");
        let old = root.join("adb-mirror");
        let new = root.join("MirrorPilot");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("agent_pause.json"), br#"{"paused":true,"reason":"GUI"}"#).unwrap();
        migrate_legacy_data(&old, &new).unwrap();
        assert!(fs::read_to_string(new.join("agent_pause.json")).unwrap().contains("true"));
        let _ = fs::remove_dir_all(root);
    }
}

//! Game keys: PC keys that tap (or hold) a spot on the phone screen while a mirror window is
//! in front. Profiles are saved in `keymaps.json` in the data folder; the hooks that use them
//! live in `sync.rs`.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// One PC key bound to a spot on the phone screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyBind {
    /// Windows virtual-key code.
    pub vk: u16,
    /// Key name as Windows shows it ("W", "Space", "Left").
    pub label: String,
    /// Spot, as a fraction of the mirror window's width and height (0.0..=1.0).
    pub nx: f32,
    pub ny: f32,
    /// Hold the finger down for as long as the key is held (movement pads, charge buttons)
    /// instead of one tap per key press.
    #[serde(default)]
    pub hold: bool,
    /// The window was wider than tall when the spot was picked (only used to draw the preview).
    #[serde(default)]
    pub landscape: bool,
}

/// A named set of keys, usually one per game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyProfile {
    pub name: String,
    #[serde(default)]
    pub binds: Vec<KeyBind>,
}

/// Everything saved in `keymaps.json`. Whether game keys are switched on is not saved:
/// they start off each time, so a key is never swallowed by surprise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyMaps {
    #[serde(default)]
    pub active: usize,
    #[serde(default)]
    pub profiles: Vec<KeyProfile>,
}

impl Default for KeyMaps {
    fn default() -> Self {
        Self {
            active: 0,
            profiles: vec![KeyProfile {
                name: "Game 1".to_string(),
                binds: Vec::new(),
            }],
        }
    }
}

impl KeyMaps {
    /// The keys of the selected profile.
    pub fn active_binds(&self) -> &[KeyBind] {
        self.profiles
            .get(self.active)
            .map(|p| p.binds.as_slice())
            .unwrap_or(&[])
    }

    /// Adds or replaces the binding for `bind.vk` in the selected profile.
    pub fn set_bind(&mut self, bind: KeyBind) {
        self.ensure_profile();
        let binds = &mut self.profiles[self.active].binds;
        match binds.iter_mut().find(|b| b.vk == bind.vk) {
            Some(existing) => *existing = bind,
            None => binds.push(bind),
        }
    }

    /// Keeps `active` pointing at a real profile, creating one if the list is empty.
    pub fn ensure_profile(&mut self) {
        if self.profiles.is_empty() {
            *self = Self::default();
        }
        if self.active >= self.profiles.len() {
            self.active = self.profiles.len() - 1;
        }
    }
}

const FILE_NAME: &str = "keymaps.json";

/// Loads key profiles; a missing file gives one empty profile. A file that can't be read
/// is moved aside (see [`crate::read_data_file`]) so the next save can't overwrite the
/// key sets in it, and one empty profile is used, with a warning.
pub fn load_keymaps() -> KeyMaps {
    load_keymaps_in(&crate::app_data_dir())
}

pub fn load_keymaps_in(dir: &Path) -> KeyMaps {
    let mut maps = match crate::read_data_file::<KeyMaps>(
        &dir.join(FILE_NAME),
        "Game keys",
        "an empty key set is in use",
    ) {
        crate::DataFile::Loaded(maps) => maps,
        crate::DataFile::Missing | crate::DataFile::SetAside { .. } => KeyMaps::default(),
    };
    maps.ensure_profile();
    maps
}

pub fn save_keymaps(maps: &KeyMaps) -> Result<(), String> {
    save_keymaps_in(&crate::app_data_dir(), maps)
}

pub fn save_keymaps_in(dir: &Path, maps: &KeyMaps) -> Result<(), String> {
    let json = serde_json::to_string_pretty(maps).map_err(|e| e.to_string())?;
    let path = dir.join(FILE_NAME);
    crate::check_before_overwrite::<KeyMaps>(&path, "Game keys")?;
    crate::atomic_write(&path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data_warnings_snapshot, set_aside_data_files_in_for_tests as set_aside_in};
    use std::fs;

    fn bind(vk: u16, nx: f32) -> KeyBind {
        KeyBind {
            vk,
            label: format!("K{vk}"),
            nx,
            ny: 0.5,
            hold: false,
            landscape: false,
        }
    }

    #[test]
    fn a_key_has_one_spot_per_profile() {
        let mut m = KeyMaps::default();
        m.set_bind(bind(0x57, 0.2));
        m.set_bind(bind(0x41, 0.3));
        m.set_bind(bind(0x57, 0.9));
        assert_eq!(m.active_binds().len(), 2);
        assert_eq!(m.active_binds()[0].nx, 0.9);
    }

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mirrorpilot-keymap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saves_and_loads() {
        let dir = test_dir("io");
        assert_eq!(load_keymaps_in(&dir), KeyMaps::default());
        let mut m = KeyMaps::default();
        m.set_bind(KeyBind { hold: true, ..bind(0x20, 0.1) });
        m.profiles.push(KeyProfile { name: "Racing".into(), binds: vec![] });
        m.active = 1;
        save_keymaps_in(&dir, &m).unwrap();
        assert_eq!(load_keymaps_in(&dir), m);
        // An out-of-range selection is pulled back to the last profile.
        fs::write(dir.join(FILE_NAME), r#"{"active":7,"profiles":[{"name":"A"}]}"#).unwrap();
        assert_eq!(load_keymaps_in(&dir).active, 0);
        assert!(set_aside_in(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_keymaps_are_set_aside_not_overwritten() {
        let dir = test_dir("bad");
        let bad = r#"{"active":0,"profiles":[{"name":"Mine","binds":[{"vk":"oops"}]}]}"#;
        fs::write(dir.join(FILE_NAME), bad).unwrap();
        assert_eq!(load_keymaps_in(&dir), KeyMaps::default());
        let kept = set_aside_in(&dir);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(kept[0].starts_with("keymaps.json.unreadable-"), "{kept:?}");
        assert_eq!(fs::read_to_string(dir.join(&kept[0])).unwrap(), bad);
        assert!(
            data_warnings_snapshot().iter().any(|w| w.kept_as.as_deref() == Some(kept[0].as_str())
                && w.message.contains("Game keys file keymaps.json")),
            "a warning names the kept file"
        );
        // Saving now writes a fresh file and leaves the kept one alone.
        save_keymaps_in(&dir, &KeyMaps::default()).unwrap();
        assert_eq!(set_aside_in(&dir), kept);
        assert_eq!(fs::read_to_string(dir.join(&kept[0])).unwrap(), bad);

        // A file that turns bad after loading is moved aside before a save replaces it.
        fs::write(dir.join(FILE_NAME), "{not json").unwrap();
        save_keymaps_in(&dir, &KeyMaps::default()).unwrap();
        assert_eq!(set_aside_in(&dir).len(), 2);
        assert_eq!(load_keymaps_in(&dir), KeyMaps::default());
        let _ = fs::remove_dir_all(&dir);
    }
}

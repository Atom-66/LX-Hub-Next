//! Persistent software macro bindings keyed by device model, profile slot,
//! layer and physical button.
//!
//! Onboard profile memory cannot store a software macro id. The device holds a
//! reserved keyboard trigger marker for each macro-bound slot while this file
//! records which macro is bound and which hardware binding to restore on
//! unbind. Keeping it separate preserves existing profile data and survives
//! reconnects and application restarts.

use std::fs;
use std::path::{Path, PathBuf};

use lxhub_core::{ButtonAction, ButtonAssignment, Profile};
use serde::{Deserialize, Serialize};

/// One persisted macro-to-button binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroBindingEntry {
    pub model_id: String,
    pub profile_slot: u8,
    pub button: u8,
    pub layer: u8,
    pub macro_id: String,
    /// Binding that was active before the macro was assigned, restored when
    /// the user unbinds the macro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<ButtonAction>,
}

impl MacroBindingEntry {
    fn matches(&self, model_id: &str, profile_slot: u8, button: u8, layer: u8) -> bool {
        self.model_id == model_id
            && self.profile_slot == profile_slot
            && self.button == button
            && self.layer == layer
    }
}

/// On-disk wrapper for the macro binding table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroBindingFile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub bindings: Vec<MacroBindingEntry>,
}

fn default_version() -> u32 {
    1
}

impl Default for MacroBindingFile {
    fn default() -> Self {
        Self {
            version: default_version(),
            bindings: Vec::new(),
        }
    }
}

pub const STORE_VERSION: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct MacroBindingStore {
    entries: Vec<MacroBindingEntry>,
}

impl MacroBindingStore {
    pub fn path(config_home: &Path) -> PathBuf {
        config_home.join("lx-hub").join("macro-bindings.json")
    }

    pub fn default_path() -> Result<PathBuf, String> {
        let base = if let Some(value) = std::env::var_os("XDG_CONFIG_HOME")
            && !value.is_empty()
        {
            PathBuf::from(value)
        } else if let Some(value) = std::env::var_os("HOME")
            && !value.is_empty()
        {
            PathBuf::from(value).join(".config")
        } else {
            return Err("Cannot locate the XDG config directory (HOME is unset)".into());
        };
        Ok(Self::path(&base))
    }

    /// Loads the store. A missing file is empty; a malformed or unknown-version
    /// file is an error so it is never overwritten silently.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(format!("Failed to read {}: {err}", path.display())),
        };
        let file: MacroBindingFile = serde_json::from_slice(&bytes)
            .map_err(|err| format!("Invalid macro bindings {}: {err}", path.display()))?;
        if file.version != STORE_VERSION {
            return Err(format!(
                "Unsupported macro bindings version {} in {}",
                file.version,
                path.display()
            ));
        }
        Ok(Self {
            entries: file.bindings,
        })
    }

    pub fn load_default() -> Self {
        match Self::default_path() {
            Ok(path) => Self::load(&path).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
        }
        let file = MacroBindingFile {
            version: STORE_VERSION,
            bindings: self.entries.clone(),
        };
        let body = serde_json::to_string_pretty(&file)
            .map_err(|err| format!("Failed to serialize macro bindings: {err}"))?;
        let temp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        if let Err(err) = fs::write(&temp, body) {
            let _ = fs::remove_file(&temp);
            return Err(format!("Failed to write {}: {err}", temp.display()));
        }
        if let Err(err) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(format!("Failed to replace {}: {err}", path.display()));
        }
        Ok(())
    }

    pub fn save_default(&self) -> Result<(), String> {
        let path = Self::default_path()?;
        self.save(&path)
    }

    #[cfg(test)]
    pub fn entries(&self) -> &[MacroBindingEntry] {
        &self.entries
    }

    pub fn get(
        &self,
        model_id: &str,
        profile_slot: u8,
        button: u8,
        layer: u8,
    ) -> Option<&MacroBindingEntry> {
        self.entries
            .iter()
            .find(|entry| entry.matches(model_id, profile_slot, button, layer))
    }

    pub fn for_profile(&self, model_id: &str, profile_slot: u8) -> Vec<MacroBindingEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.model_id == model_id && entry.profile_slot == profile_slot)
            .cloned()
            .collect()
    }

    /// Inserts or updates one binding. Existing `previous` is preserved unless
    /// `previous` is explicitly provided by a fresh macro assignment.
    pub fn set(&mut self, entry: MacroBindingEntry) {
        if let Some(existing) = self.entries.iter_mut().find(|existing| {
            existing.matches(
                &entry.model_id,
                entry.profile_slot,
                entry.button,
                entry.layer,
            )
        }) {
            let previous = if entry.previous.is_some() {
                entry.previous
            } else {
                existing.previous.clone()
            };
            *existing = MacroBindingEntry {
                previous,
                ..entry
            };
        } else {
            self.entries.push(entry);
        }
    }

    pub fn remove(&mut self, model_id: &str, profile_slot: u8, button: u8, layer: u8) -> Option<MacroBindingEntry> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.matches(model_id, profile_slot, button, layer))?;
        Some(self.entries.remove(index))
    }
}

/// Overlays persisted software macro bindings onto a profile read from the
/// device (whose onboard slot holds only a reserved trigger marker).
pub fn apply_macro_bindings(
    profile: &mut Profile,
    store: &MacroBindingStore,
    model_id: &str,
    profile_slot: u8,
) {
    for entry in store.for_profile(model_id, profile_slot) {
        let list = if entry.layer == 1 {
            &mut profile.gshift_buttons
        } else {
            &mut profile.buttons
        };
        list.retain(|assignment| assignment.button != entry.button);
        list.push(ButtonAssignment::new(
            entry.button,
            ButtonAction::Macro(entry.macro_id),
        ));
        list.sort_by_key(|assignment| assignment.button);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{Key, KeyModifiers, KeyboardBinding, MouseAction};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lxhub-bindings-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn store_round_trips_previous_bindings_and_overwrites_same_slot() {
        let dir = temp_dir("roundtrip");
        let path = MacroBindingStore::path(&dir);
        let mut store = MacroBindingStore::default();
        store.set(MacroBindingEntry {
            model_id: "g502x-plus".into(),
            profile_slot: 0,
            button: 5,
            layer: 1,
            macro_id: "macro-1".into(),
            previous: Some(ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::NONE,
                Key::K,
            ))),
        });
        store.save(&path).unwrap();
        let loaded = MacroBindingStore::load(&path).unwrap();
        assert_eq!(loaded.entries().len(), 1);
        assert_eq!(loaded.get("g502x-plus", 0, 5, 1).unwrap().macro_id, "macro-1");
        assert!(loaded.get("g502x-plus", 0, 5, 0).is_none());

        let mut store = loaded;
        store.set(MacroBindingEntry {
            model_id: "g502x-plus".into(),
            profile_slot: 0,
            button: 5,
            layer: 1,
            macro_id: "macro-2".into(),
            previous: None,
        });
        let entry = store.get("g502x-plus", 0, 5, 1).unwrap();
        assert_eq!(entry.macro_id, "macro-2");
        assert!(entry.previous.is_some(), "previous hardware binding is preserved");

        assert!(store.remove("g502x-plus", 0, 5, 1).is_some());
        assert!(store.get("g502x-plus", 0, 5, 1).is_none());

        store.set(MacroBindingEntry {
            model_id: "g502x-plus".into(),
            profile_slot: 0,
            button: 4,
            layer: 0,
            macro_id: "copy".into(),
            previous: Some(ButtonAction::Mouse(MouseAction::Back)),
        });
        store.save(&path).unwrap();
        let again = MacroBindingStore::load(&path).unwrap();
        assert_eq!(again.get("g502x-plus", 0, 4, 0).unwrap().macro_id, "copy");
    }

    #[test]
    fn overlay_replaces_markers_with_macro_actions_per_layer_and_profile() {
        let mut store = MacroBindingStore::default();
        store.set(MacroBindingEntry {
            model_id: "g502x".into(),
            profile_slot: 0,
            button: 5,
            layer: 0,
            macro_id: "copy".into(),
            previous: None,
        });
        store.set(MacroBindingEntry {
            model_id: "g502x".into(),
            profile_slot: 0,
            button: 5,
            layer: 1,
            macro_id: "paste".into(),
            previous: None,
        });
        store.set(MacroBindingEntry {
            model_id: "g502x".into(),
            profile_slot: 1,
            button: 5,
            layer: 0,
            macro_id: "other-profile".into(),
            previous: None,
        });
        let mut profile = Profile {
            index: 0,
            ..Default::default()
        };
        profile.buttons.push(ButtonAssignment::new(
            5,
            ButtonAction::Keyboard(KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x68))),
        ));
        profile.gshift_buttons.push(ButtonAssignment::new(
            5,
            ButtonAction::Keyboard(KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x78))),
        ));
        apply_macro_bindings(&mut profile, &store, "g502x", 0);
        assert_eq!(
            profile.buttons.iter().find(|b| b.button == 5).unwrap().action,
            ButtonAction::Macro("copy".into())
        );
        assert_eq!(
            profile
                .gshift_buttons
                .iter()
                .find(|b| b.button == 5)
                .unwrap()
                .action,
            ButtonAction::Macro("paste".into())
        );

        let mut other_model = Profile::default();
        other_model.buttons.push(ButtonAssignment::new(
            5,
            ButtonAction::Mouse(MouseAction::Forward),
        ));
        apply_macro_bindings(&mut other_model, &store, "other-model", 0);
        assert_eq!(
            other_model.buttons[0].action,
            ButtonAction::Mouse(MouseAction::Forward)
        );
    }

    #[test]
    fn missing_is_empty_and_corrupt_is_not_overwritten() {
        let dir = temp_dir("corrupt");
        let path = MacroBindingStore::path(&dir);
        assert!(MacroBindingStore::load(&path).unwrap().entries().is_empty());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{ not json").unwrap();
        assert!(MacroBindingStore::load(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
    }
}

//! Persistent per-device RGB lighting settings (`$XDG_CONFIG_HOME/lx-hub/lighting.json`).
//!
//! The unscaled colour, brightness, effect kind and period of every zone are
//! saved whenever the user presses Save on a lighting page, and reloaded (and
//! re-applied to the hardware) when the app opens the device again.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use lxhub_core::{RgbColor, ZoneLightingSetting};
use serde::{Deserialize, Serialize};

const STORE_VERSION: u32 = 2;
const FILE_NAME: &str = "lighting.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LightingFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    devices: BTreeMap<String, Vec<ZoneLightingSetting>>,
    /// Per-key colours per device key: zone ID (as decimal string, `0` for a
    /// legacy 0x8080 whole-keyboard colour) -> RGB.
    #[serde(default)]
    per_key: BTreeMap<String, BTreeMap<String, [u8; 3]>>,
}

/// Stable per-device key: model id when known, otherwise the device name.
pub fn lighting_key(model_id: &str, device_name: &str) -> String {
    let model = model_id.trim();
    if !model.is_empty() {
        return model.to_string();
    }
    let name = device_name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    "unknown".to_string()
}

fn default_store_path() -> Option<PathBuf> {
    crate::audio::config_dir().map(|dir| dir.join(FILE_NAME))
}

fn read_file(path: &Path) -> LightingFile {
    let Ok(bytes) = fs::read(path) else {
        return LightingFile::default();
    };
    let mut file: LightingFile = serde_json::from_slice(&bytes).unwrap_or_default();
    if file.version == 0 {
        file.version = STORE_VERSION;
    }
    file
}

/// Loads saved zone settings for `key` (empty when none are stored).
pub fn load_for(key: &str) -> Vec<ZoneLightingSetting> {
    let Some(path) = default_store_path() else {
        return Vec::new();
    };
    load_for_path(&path, key)
}

pub fn load_for_path(path: &Path, key: &str) -> Vec<ZoneLightingSetting> {
    read_file(path)
        .devices
        .get(key)
        .map(|zones| zones.iter().map(|zone| zone.clamped()).collect())
        .unwrap_or_default()
}

/// Saves zone settings for `key`, preserving other devices in the file.
pub fn save_for(key: &str, zones: &[ZoneLightingSetting]) -> Result<(), String> {
    let Some(path) = default_store_path() else {
        return Err("no configuration directory available".into());
    };
    save_for_path(&path, key, zones)
}

pub fn save_for_path(path: &Path, key: &str, zones: &[ZoneLightingSetting]) -> Result<(), String> {
    let mut file = read_file(path);
    file.version = STORE_VERSION;
    file.devices.insert(
        key.to_string(),
        zones.iter().map(|zone| zone.clamped()).collect(),
    );
    write_file(path, &file)
}

fn write_file(path: &Path, file: &LightingFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(file)
        .map_err(|err| format!("failed to encode lighting settings: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &bytes).map_err(|err| format!("failed to write {}: {err}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|err| format!("failed to replace {}: {err}", path.display()))
}

/// Loads saved per-key colours for `key`, sorted by zone ID.
pub fn load_per_key_for(key: &str) -> Vec<(u8, RgbColor)> {
    let Some(path) = default_store_path() else {
        return Vec::new();
    };
    load_per_key_for_path(&path, key)
}

pub fn load_per_key_for_path(path: &Path, key: &str) -> Vec<(u8, RgbColor)> {
    let mut entries: Vec<(u8, RgbColor)> = read_file(path)
        .per_key
        .get(key)
        .map(|zones| {
            zones
                .iter()
                .filter_map(|(zone, rgb)| {
                    zone.parse::<u8>()
                        .ok()
                        .map(|zone| (zone, RgbColor::new(rgb[0], rgb[1], rgb[2])))
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by_key(|(zone, _)| *zone);
    entries
}

/// Saves one per-key colour for `key`, preserving all other entries and zones.
pub fn save_per_key_color(key: &str, zone: u8, color: RgbColor) -> Result<(), String> {
    let Some(path) = default_store_path() else {
        return Err("no configuration directory available".into());
    };
    save_per_key_color_path(&path, key, zone, color)
}

pub fn save_per_key_color_path(
    path: &Path,
    key: &str,
    zone: u8,
    color: RgbColor,
) -> Result<(), String> {
    let mut file = read_file(path);
    file.version = STORE_VERSION;
    file.per_key
        .entry(key.to_string())
        .or_default()
        .insert(zone.to_string(), [color.r, color.g, color.b]);
    write_file(path, &file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{RgbColor, ZoneLightingSetting};

    #[test]
    fn saves_reloads_and_preserves_other_devices() {
        let dir = std::env::temp_dir().join(format!("lxhub-lighting-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join(FILE_NAME);

        assert!(load_for_path(&path, "g502x-plus").is_empty());
        let zones = vec![
            ZoneLightingSetting::new(4, RgbColor::new(1, 2, 3), 40, 2500),
            ZoneLightingSetting::new(0, RgbColor::BLACK, 100, 4000),
        ];
        save_for_path(&path, "g502x-plus", &zones).unwrap();
        assert_eq!(load_for_path(&path, "g502x-plus"), zones);

        let other = vec![ZoneLightingSetting::new(
            2,
            RgbColor::new(9, 8, 7),
            75,
            1500,
        )];
        save_for_path(&path, "g915-lightspeed", &other).unwrap();
        assert_eq!(load_for_path(&path, "g502x-plus"), zones);
        assert_eq!(load_for_path(&path, "g915-lightspeed"), other);

        // Out-of-range values are clamped on load and save.
        let wild = vec![ZoneLightingSetting::new(9, RgbColor::WHITE, 250, 0)];
        save_for_path(&path, "wild", &wild).unwrap();
        let loaded = load_for_path(&path, "wild");
        assert_eq!(loaded[0].effect, 4);
        assert_eq!(loaded[0].brightness, 100);
        assert_eq!(loaded[0].period_ms, 100);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_key_colors_persist_per_device_and_zone_and_survive_restart() {
        let dir =
            std::env::temp_dir().join(format!("lxhub-lighting-perkey-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join(FILE_NAME);

        save_per_key_color_path(&path, "g512", 4, RgbColor::new(1, 2, 3)).unwrap();
        save_per_key_color_path(&path, "g512", 17, RgbColor::new(9, 8, 7)).unwrap();
        save_per_key_color_path(&path, "other", 0, RgbColor::new(4, 5, 6)).unwrap();
        // Zone lighting in the same file stays untouched.
        let zones = vec![ZoneLightingSetting::new(
            1,
            RgbColor::new(10, 20, 30),
            80,
            100,
        )];
        save_for_path(&path, "g512", &zones).unwrap();

        // Simulate an app restart by reading a fresh copy from disk.
        assert_eq!(
            load_per_key_for_path(&path, "g512"),
            vec![
                (4, RgbColor::new(1, 2, 3)),
                (17, RgbColor::new(9, 8, 7))
            ]
        );
        assert_eq!(
            load_per_key_for_path(&path, "other"),
            vec![(0, RgbColor::new(4, 5, 6))]
        );
        save_per_key_color_path(&path, "g512", 17, RgbColor::new(99, 0, 1)).unwrap();
        assert_eq!(
            load_per_key_for_path(&path, "g512"),
            vec![
                (4, RgbColor::new(1, 2, 3)),
                (17, RgbColor::new(99, 0, 1))
            ]
        );
        assert_eq!(load_for_path(&path, "g512"), zones);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_loads_as_empty_and_key_falls_back_to_name() {
        let dir =
            std::env::temp_dir().join(format!("lxhub-lighting-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        fs::write(&path, b"{not json").unwrap();
        assert!(load_for_path(&path, "g502x-plus").is_empty());
        save_for_path(
            &path,
            "g502x-plus",
            &[ZoneLightingSetting::default_static()],
        )
        .unwrap();
        assert_eq!(load_for_path(&path, "g502x-plus").len(), 1);
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(lighting_key("g502x-plus", "ignored"), "g502x-plus");
        assert_eq!(lighting_key("", "Logitech G502"), "Logitech G502");
        assert_eq!(lighting_key("  ", "  "), "unknown");
    }
}

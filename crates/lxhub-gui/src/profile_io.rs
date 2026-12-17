//! Single-profile file portability.
//!
//! Native files carry the full [`Profile`] inside a versioned envelope.
//! `.g502profile` files are accepted only through their readable `summary`
//! fields; raw sector bytes are never imported.

use std::fs;
use std::path::PathBuf;

use lxhub_core::{DpiLevel, PollingRate, Profile};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const NATIVE_FORMAT: &str = "lxhub-profile";
const NATIVE_VERSION: u32 = 1;
const G502_FORMAT: &str = "g502-hub-profile";
const G502_VERSION: u64 = 1;

#[derive(Debug, Serialize)]
struct NativeFile<'a> {
    format: &'static str,
    version: u32,
    profile: &'a Profile,
}

#[derive(Debug, Deserialize)]
struct NativeEnvelope {
    format: String,
    version: u32,
    profile: Option<Profile>,
}

/// A parsed profile plus notes about fields that could not be imported.
#[derive(Debug, Clone)]
pub struct ImportedProfile {
    pub profile: Profile,
    pub notes: Vec<String>,
}

/// Serializes a full profile as a native portability document.
pub fn export_native(profile: &Profile) -> Result<String, String> {
    let file = NativeFile {
        format: NATIVE_FORMAT,
        version: NATIVE_VERSION,
        profile,
    };
    let mut text = serde_json::to_string_pretty(&file).map_err(|err| err.to_string())?;
    text.push('\n');
    Ok(text)
}

/// Writes the native portability document atomically to `path`.
pub fn write_native_file(path: &str, profile: &Profile) -> Result<(), String> {
    let text = export_native(profile)?;
    let target = PathBuf::from(path);
    let temp = PathBuf::from(format!("{path}.tmp.{}", std::process::id()));
    fs::write(&temp, text).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("failed to write {path}: {err}")
    })?;
    if let Err(err) = fs::rename(&temp, &target) {
        let _ = fs::remove_file(&temp);
        return Err(format!("failed to write {path}: {err}"));
    }
    Ok(())
}

/// Parses a native profile document or a compatible `.g502profile`.
pub fn parse_profile_text(text: &str) -> Result<ImportedProfile, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("invalid profile file: {err}"))?;
    let format = value
        .get("format")
        .and_then(Value::as_str)
        .ok_or("profile file is missing a format identifier")?;
    match format {
        NATIVE_FORMAT => parse_native(text),
        G502_FORMAT => parse_g502(&value),
        other => Err(format!("unsupported profile file format: {other}")),
    }
}

fn parse_native(text: &str) -> Result<ImportedProfile, String> {
    let envelope: NativeEnvelope =
        serde_json::from_str(text).map_err(|err| format!("invalid profile file: {err}"))?;
    if envelope.format != NATIVE_FORMAT {
        return Err("not an LX-Hub profile file".into());
    }
    if envelope.version != NATIVE_VERSION {
        return Err(format!(
            "unsupported profile file version {}",
            envelope.version
        ));
    }
    let mut profile = envelope
        .profile
        .ok_or("profile file does not contain a profile")?;
    profile.index = 0;
    if profile.dpi_levels.is_empty() {
        profile.dpi_levels.push(DpiLevel::default());
    }
    Ok(ImportedProfile {
        profile,
        notes: Vec::new(),
    })
}

fn parse_g502(root: &Value) -> Result<ImportedProfile, String> {
    let version = root
        .get("version")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if version > G502_VERSION {
        return Err("profile file was created by a newer G502 Hub version".into());
    }
    let summary = root
        .get("summary")
        .and_then(Value::as_object)
        .ok_or("G502 profile does not contain a readable summary")?;

    let name = summary
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let polling_rate = match summary.get("report_rate_hz") {
        Some(Value::Number(value)) if value.as_u64().is_some() => {
            let hz = value.as_u64().unwrap();
            let hz = u16::try_from(hz).map_err(|_| "unsupported report rate in profile file")?;
            PollingRate::from_hz(hz)
                .ok_or_else(|| format!("unsupported report rate in profile file: {hz} Hz"))?
        }
        Some(Value::Null) | None => PollingRate::Hz1000,
        _ => return Err("invalid report rate in profile file".into()),
    };

    let raw_dpi = summary
        .get("dpi")
        .and_then(Value::as_array)
        .ok_or("G502 profile does not contain a DPI ladder")?;
    let mut dpi_levels = Vec::new();
    for value in raw_dpi {
        let number = value
            .as_u64()
            .ok_or("invalid DPI value in profile file")?;
        let dpi = u16::try_from(number)
            .map_err(|_| format!("DPI value {number} is outside the supported range"))?;
        if dpi == 0 || dpi == u16::MAX {
            continue;
        }
        dpi_levels.push(DpiLevel::uniform(dpi));
    }
    if dpi_levels.is_empty() {
        return Err("G502 profile does not contain any enabled DPI stages".into());
    }
    if dpi_levels.len() > lxhub_hidpp::profiles::levels::MAX_DPI_LEVELS {
        return Err("G502 profile contains too many DPI stages".into());
    }

    let default_index = match summary.get("default_dpi_level") {
        Some(Value::Null) | None => 0,
        Some(value) => {
            let ordinal = value
                .as_u64()
                .ok_or("invalid default DPI level in profile file")?;
            let zero_based = ordinal
                .checked_sub(1)
                .ok_or("default DPI level must be one-based")?;
            if zero_based >= dpi_levels.len() as u64 {
                return Err("default DPI level is outside the DPI ladder".into());
            }
            zero_based as usize
        }
    };
    for (index, level) in dpi_levels.iter_mut().enumerate() {
        level.is_default = index == default_index;
    }

    Ok(ImportedProfile {
        profile: Profile {
            index: 0,
            name,
            dpi_levels,
            active_dpi: default_index.min(u8::MAX as usize) as u8,
            polling_rate,
            buttons: Vec::new(),
            gshift_buttons: Vec::new(),
            lighting: Default::default(),
        },
        notes: vec![
            "Lighting and button bindings were not imported from the .g502profile file".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> Profile {
        Profile {
            index: 2,
            name: "Aim".into(),
            dpi_levels: vec![
                DpiLevel::uniform(400).with_default(),
                DpiLevel::uniform(1600).with_sniper(),
                DpiLevel::uniform(3200),
            ],
            active_dpi: 0,
            polling_rate: PollingRate::Hz500,
            ..Profile::default()
        }
    }

    #[test]
    fn native_export_import_round_trips_markers_and_fields() {
        let profile = sample_profile();
        let text = export_native(&profile).unwrap();
        let imported = parse_profile_text(&text).unwrap();
        assert!(imported.notes.is_empty());
        assert_eq!(imported.profile.name, profile.name);
        assert_eq!(imported.profile.polling_rate, profile.polling_rate);
        assert_eq!(imported.profile.active_dpi, profile.active_dpi);
        assert!(imported.profile.dpi_levels[0].is_default);
        assert!(imported.profile.dpi_levels[1].is_sniper);
        assert!(!imported.profile.dpi_levels[2].is_default);
        assert!(!imported.profile.dpi_levels[2].is_sniper);
        assert_eq!(imported.profile.dpi_levels[1].x, 1600);
    }

    #[test]
    fn g502_summary_maps_clean_fields_and_ignores_raw_sector() {
        let text = r#"{
            "format": "g502-hub-profile",
            "version": 1,
            "device": "046d:c08b",
            "summary": {
                "name": "Shared",
                "report_rate_hz": 500,
                "dpi": [800, 1600, 3200],
                "default_dpi_level": 2,
                "lighting": [{"effect": "cycle"}],
                "buttons": ["left", "right"]
            },
            "sector": "ff00deadbeef"
        }"#;
        let imported = parse_profile_text(text).unwrap();
        assert_eq!(imported.profile.name, "Shared");
        assert_eq!(imported.profile.polling_rate, PollingRate::Hz500);
        assert_eq!(imported.profile.active_dpi, 1);
        assert!(imported.profile.dpi_levels[1].is_default);
        assert_eq!(imported.profile.dpi_levels[1].x, 1600);
        assert!(imported.profile.buttons.is_empty());
        assert_eq!(imported.notes.len(), 1);
    }

    #[test]
    fn rejects_unknown_and_newer_files() {
        assert!(parse_profile_text(r#"{"format":"other"}"#).is_err());
        let newer = r#"{
            "format": "g502-hub-profile",
            "version": 9,
            "summary": {"name":"x","dpi":[800],"default_dpi_level":1}
        }"#;
        assert!(parse_profile_text(newer).is_err());
    }
}

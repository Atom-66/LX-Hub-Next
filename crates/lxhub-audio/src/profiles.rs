//! User-editable equalizer profiles: read-only factory presets plus a
//! persisted custom-profile store.
//!
//! Built-in presets (`flat`, `fps`, `bass`, `voice`) are always re-synthesized
//! from [`EqPreset`] so their factory curves can never be overwritten or lost.
//! Custom profiles live in a JSON file keyed by device + category/feature.
//! The store operations themselves are pure (no I/O); [`EqProfileStore::load_file`]
//! and [`EqProfileStore::save_file`] handle persistence explicitly.

use std::fs;
use std::path::Path;

use lxhub_core::{EqPreset, ProfileSummary, clamp_eq_db};
use serde::{Deserialize, Serialize};

use crate::AudioError;
use crate::eq::MAX_BANDS;

/// Version stored in the persisted profile file.
pub const PROFILE_STORE_VERSION: u32 = 1;

/// One selectable equalizer profile (factory preset or user custom profile).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EqProfile {
    /// Stable identifier (`flat`, `fps`, `bass`, `voice` for built-ins).
    pub id: String,
    pub name: String,
    /// Built-in factory presets are read-only and cannot be edited or deleted.
    #[serde(default)]
    pub is_builtin: bool,
    /// Per-band gains in dB, length-matched to the store's band count.
    #[serde(default)]
    pub bands: Vec<i8>,
    /// Optional captured mixer/headset metadata.
    #[serde(default)]
    pub sidetone: Option<u8>,
    #[serde(default)]
    pub mic_gain: Option<u8>,
    #[serde(default)]
    pub auto_sleep: Option<u8>,
}

/// In-memory profile collection for one device's equalizer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EqProfileStore {
    bands: u8,
    active_profile_id: String,
    profiles: Vec<EqProfile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredProfiles {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    active_profile_id: String,
    #[serde(default)]
    profiles: Vec<EqProfile>,
}

fn default_version() -> u32 {
    PROFILE_STORE_VERSION
}

impl EqProfileStore {
    /// Creates a store holding the four read-only factory presets with `flat` active.
    pub fn new(bands: u8) -> Self {
        let bands = bands.min(MAX_BANDS as u8);
        let profiles = builtin_profiles(bands);
        let active_profile_id = profiles
            .first()
            .map(|profile| profile.id.clone())
            .unwrap_or_default();
        Self {
            bands,
            active_profile_id,
            profiles,
        }
    }

    /// Number of equalizer bands every profile in this store is sized to.
    pub fn bands(&self) -> u8 {
        self.bands
    }

    /// Every profile, built-in presets first followed by custom profiles.
    pub fn profiles(&self) -> &[EqProfile] {
        &self.profiles
    }

    pub fn active_id(&self) -> &str {
        &self.active_profile_id
    }

    pub fn profile(&self, id: &str) -> Option<&EqProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub fn active_profile(&self) -> Option<&EqProfile> {
        self.profile(&self.active_profile_id)
    }

    /// Cross-category summaries used by the shared UI profile selector.
    pub fn summaries(&self) -> Vec<ProfileSummary> {
        let active = self.active_profile_id.as_str();
        self.profiles
            .iter()
            .map(|profile| ProfileSummary {
                id: profile.id.clone(),
                name: profile.name.clone(),
                is_builtin: profile.is_builtin,
                is_active: profile.id == active,
            })
            .collect()
    }

    /// Selects an existing profile as active.
    pub fn set_active(&mut self, id: &str) -> Result<&EqProfile, AudioError> {
        if !self.profiles.iter().any(|profile| profile.id == id) {
            return Err(unknown_profile(id));
        }
        self.active_profile_id = id.to_string();
        Ok(self.profile(id).expect("profile existence checked above"))
    }

    /// Creates a custom profile with a unique id and activates it.
    pub fn create_profile(&mut self, name: &str, gains: &[i8]) -> Result<EqProfile, AudioError> {
        let name = validated_name(name)?;
        let id = self.unique_custom_id(&name);
        let profile = EqProfile {
            id,
            name,
            is_builtin: false,
            bands: normalized_bands(gains, self.bands),
            sidetone: None,
            mic_gain: None,
            auto_sleep: None,
        };
        self.active_profile_id = profile.id.clone();
        self.profiles.push(profile.clone());
        Ok(profile)
    }

    /// Creates a custom profile, or overwrites an existing custom one by name.
    pub fn save_profile(&mut self, name: &str, gains: &[i8]) -> Result<EqProfile, AudioError> {
        let trimmed = name.trim();
        if let Some(existing) = self
            .profiles
            .iter()
            .find(|profile| !profile.is_builtin && profile.name.eq_ignore_ascii_case(trimmed))
        {
            let id = existing.id.clone();
            let updated = self.rename_or_update_profile(&id, trimmed, gains)?;
            self.active_profile_id = id;
            return Ok(updated);
        }
        self.create_profile(trimmed, gains)
    }

    /// Renames and/or updates the bands of an existing custom profile.
    pub fn rename_or_update_profile(
        &mut self,
        id: &str,
        name: &str,
        gains: &[i8],
    ) -> Result<EqProfile, AudioError> {
        let name = validated_name(name)?;
        let index = self
            .profiles
            .iter()
            .position(|profile| profile.id == id)
            .ok_or_else(|| unknown_profile(id))?;
        if self.profiles[index].is_builtin {
            return Err(AudioError::InvalidValue(format!(
                "built-in equalizer preset '{id}' is read-only"
            )));
        }
        self.profiles[index].name = name;
        self.profiles[index].bands = normalized_bands(gains, self.bands);
        Ok(self.profiles[index].clone())
    }

    /// Deletes a custom profile, rejecting built-ins and the last profile.
    pub fn delete_profile(&mut self, id: &str) -> Result<(), AudioError> {
        let index = self
            .profiles
            .iter()
            .position(|profile| profile.id == id)
            .ok_or_else(|| unknown_profile(id))?;
        if self.profiles[index].is_builtin {
            return Err(AudioError::InvalidValue(format!(
                "cannot delete built-in equalizer preset '{id}'"
            )));
        }
        if self.profiles.len() <= 1 {
            return Err(AudioError::InvalidValue(
                "cannot delete the last remaining profile".to_string(),
            ));
        }
        self.profiles.remove(index);
        if self.active_profile_id == id {
            self.active_profile_id = self.fallback_active_id();
        }
        Ok(())
    }

    /// Resets a profile: built-ins return their factory curve (read-only);
    /// custom profiles reset to a flat 0 dB curve. The profile becomes active.
    pub fn reset_profile(&mut self, id: &str) -> Result<EqProfile, AudioError> {
        let index = self
            .profiles
            .iter()
            .position(|profile| profile.id == id)
            .ok_or_else(|| unknown_profile(id))?;
        let bands = self.bands;
        if self.profiles[index].is_builtin {
            let preset = EqPreset::from_name(id).ok_or_else(|| unknown_profile(id))?;
            self.profiles[index].bands = normalized_bands(&preset.gains(bands), bands);
        } else {
            self.profiles[index].bands = flat_bands(bands);
        }
        self.active_profile_id = id.to_string();
        Ok(self.profiles[index].clone())
    }

    /// Removes every custom profile, re-synthesizes the factory presets and
    /// selects `flat` again.
    pub fn restore_defaults(&mut self) {
        let bands = self.bands;
        let mut retained: Vec<EqProfile> = self
            .profiles
            .iter()
            .filter(|profile| profile.is_builtin)
            .map(|profile| match EqPreset::from_name(&profile.id) {
                Some(preset) => builtin_profile(preset, bands),
                None => profile.clone(),
            })
            .collect();
        for builtin in builtin_profiles(bands) {
            if !retained.iter().any(|profile| profile.id == builtin.id) {
                retained.push(builtin);
            }
        }
        self.profiles = retained;
        self.active_profile_id = self.fallback_active_id();
    }

    /// Updates optional mixer metadata on a custom profile (built-ins are ignored).
    pub fn set_metadata(
        &mut self,
        id: &str,
        sidetone: Option<u8>,
        mic_gain: Option<u8>,
        auto_sleep: Option<u8>,
    ) {
        if let Some(profile) = self
            .profiles
            .iter_mut()
            .find(|profile| profile.id == id && !profile.is_builtin)
        {
            profile.sidetone = sidetone;
            profile.mic_gain = mic_gain;
            profile.auto_sleep = auto_sleep;
        }
    }

    /// Loads persisted custom profiles; a missing file yields factory defaults.
    pub fn load_file(path: &Path, bands: u8) -> Result<Self, AudioError> {
        let mut store = Self::new(bands);
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(err) => return Err(AudioError::Io(err.to_string())),
        };
        let stored: StoredProfiles = serde_json::from_str(&text).map_err(|err| {
            AudioError::InvalidValue(format!("invalid equalizer profile file: {err}"))
        })?;
        for mut custom in stored.profiles.into_iter().filter(|p| !p.is_builtin) {
            custom.is_builtin = false;
            if custom.id.trim().is_empty()
                || store.profiles.iter().any(|profile| profile.id == custom.id)
            {
                custom.id = store.unique_custom_id(&custom.name);
            }
            if custom.name.trim().is_empty() {
                custom.name = format!("Profile {}", store.profiles.len() + 1);
            }
            custom.bands = normalized_bands(&custom.bands, store.bands);
            store.profiles.push(custom);
        }
        store.active_profile_id = if store.profile(&stored.active_profile_id).is_some() {
            stored.active_profile_id
        } else {
            store.fallback_active_id()
        };
        Ok(store)
    }

    /// Writes only custom profiles plus the active id (built-ins stay implicit).
    pub fn save_file(&self, path: &Path) -> Result<(), AudioError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let stored = StoredProfiles {
            version: PROFILE_STORE_VERSION,
            active_profile_id: self.active_profile_id.clone(),
            profiles: self
                .profiles
                .iter()
                .filter(|profile| !profile.is_builtin)
                .cloned()
                .collect(),
        };
        let json = serde_json::to_string_pretty(&stored).map_err(|err| {
            AudioError::InvalidValue(format!("failed to encode equalizer profiles: {err}"))
        })?;
        fs::write(path, json)?;
        Ok(())
    }

    fn fallback_active_id(&self) -> String {
        self.profiles
            .iter()
            .find(|profile| profile.id == EqPreset::Flat.as_str())
            .or_else(|| self.profiles.first())
            .map(|profile| profile.id.clone())
            .unwrap_or_default()
    }

    fn unique_custom_id(&self, name: &str) -> String {
        let slug = slugify(name);
        let slug = if slug.is_empty() {
            "profile".to_string()
        } else {
            slug
        };
        let base = format!("custom-{slug}");
        if !self.profiles.iter().any(|profile| profile.id == base) {
            return base;
        }
        let mut suffix = 2u32;
        loop {
            let candidate = format!("{base}-{suffix}");
            if !self.profiles.iter().any(|profile| profile.id == candidate) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

/// Synthesizes one read-only factory preset profile.
pub fn builtin_profile(preset: EqPreset, bands: u8) -> EqProfile {
    EqProfile {
        id: preset.as_str().to_string(),
        name: match preset {
            EqPreset::Flat => "Flat".to_string(),
            EqPreset::Fps => "FPS".to_string(),
            EqPreset::Bass => "Bass".to_string(),
            EqPreset::Voice => "Voice".to_string(),
        },
        is_builtin: true,
        bands: normalized_bands(&preset.gains(bands), bands),
        sidetone: None,
        mic_gain: None,
        auto_sleep: None,
    }
}

/// Returns every built-in preset in display order.
pub fn builtin_profiles(bands: u8) -> Vec<EqProfile> {
    [
        EqPreset::Flat,
        EqPreset::Fps,
        EqPreset::Bass,
        EqPreset::Voice,
    ]
    .into_iter()
    .map(|preset| builtin_profile(preset, bands))
    .collect()
}

fn normalized_bands(gains: &[i8], bands: u8) -> Vec<i8> {
    (0..usize::from(bands))
        .map(|index| clamp_eq_db(gains.get(index).copied().unwrap_or(0)))
        .collect()
}

fn flat_bands(bands: u8) -> Vec<i8> {
    vec![0; usize::from(bands)]
}

fn validated_name(name: &str) -> Result<String, AudioError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AudioError::InvalidValue(
            "profile name cannot be empty".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn unknown_profile(id: &str) -> AudioError {
    AudioError::InvalidValue(format!("unknown equalizer profile '{id}'"))
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

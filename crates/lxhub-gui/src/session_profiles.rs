//! Dynamic DPI levels and onboard profile management on a live [`Session`].
//!
//! All methods block and run on the worker thread only. Pure validation happens
//! before any HID++ I/O so invariants (at least one DPI level, at least one
//! active profile) hold even when the device is unreachable.

use std::fs;

use lxhub_core::Profile;
use lxhub_hidpp::features::onboard::ProfileDirectoryEntry;
use lxhub_hidpp::profiles::levels;
use lxhub_hidpp::profiles::manage;

use crate::profile_io::{parse_profile_text, write_native_file};
use crate::session::Session;
use crate::session_ops::RuntimeDpi;

/// Picks the slot to activate after `removed` was disabled.
///
/// When the active slot was removed, prefer the next enabled slot after it and
/// fall back to the closest enabled slot below; `removed` is ignored even if
/// the directory snapshot still shows it enabled.
pub(crate) fn next_active_slot(
    directory: &[ProfileDirectoryEntry],
    removed: usize,
    current: u8,
) -> Option<u8> {
    if usize::from(current) != removed {
        return directory
            .get(usize::from(current))
            .filter(|entry| entry.enabled)
            .map(|_| current);
    }
    directory
        .iter()
        .enumerate()
        .skip(removed + 1)
        .find(|(slot, entry)| *slot != removed && entry.enabled)
        .or_else(|| {
            directory
                .iter()
                .enumerate()
                .rev()
                .find(|(slot, entry)| *slot != removed && entry.enabled)
        })
        .map(|(slot, _)| slot as u8)
}

impl Session {
    /// Replaces the cached directory and its sector-ID view together.
    fn apply_directory(&mut self, directory: Vec<ProfileDirectoryEntry>) {
        self.sectors = directory.iter().map(|entry| entry.sector_id).collect();
        self.directory = directory;
    }

    /// Persists `profile` to the active onboard sector and keeps the hardware
    /// DPI stage index and live sensor in sync with its (possibly shifted)
    /// active stage.
    fn commit_active_profile(&mut self, profile: &Profile) -> Result<(), String> {
        self.write_active_profile_and_reload(profile)?;
        let active = levels::default_index(profile)
            .min(profile.dpi_levels.len().saturating_sub(1))
            .min(u8::MAX as usize) as u8;
        self.active_profile = Some(profile.clone());
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        if profile.dpi_levels.is_empty() {
            self.snapshot.active_stage = active;
            self.snapshot.dpi_stages = profile.dpi_levels.clone();
        } else {
            let _ = self.sync_runtime_dpi(
                profile,
                RuntimeDpi {
                    sensor_dpi: None,
                    active_stage: Some(active),
                },
            )?;
        }
        Ok(())
    }

    /// Appends one DPI level based on the current ladder.
    pub fn add_dpi_level(&mut self) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("DPI level", runtime)?;
        let range = self.snapshot.capabilities.dpi;
        let updated = {
            let profile = self
                .active_profile
                .as_ref()
                .ok_or("no active profile is loaded")?;
            let mut next = profile.clone();
            let level = levels::next_level(range, &profile.dpi_levels);
            levels::add_level(&mut next, level).map_err(|err| err.to_string())?;
            next
        };
        self.commit_active_profile(&updated)
    }

    /// Removes the DPI level at `index`, shifting the active stage safely.
    pub fn remove_dpi_level(&mut self, index: u8) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("DPI level", runtime)?;
        let updated = {
            let profile = self
                .active_profile
                .as_ref()
                .ok_or("no active profile is loaded")?;
            let mut next = profile.clone();
            let old_active = usize::from(self.snapshot.active_stage);
            levels::remove_level(&mut next, usize::from(index)).map_err(|err| err.to_string())?;
            let new_active = if old_active > usize::from(index) {
                old_active - 1
            } else if old_active == usize::from(index) {
                usize::from(index).min(next.dpi_levels.len().saturating_sub(1))
            } else {
                old_active
            };
            self.snapshot.active_stage = new_active.min(u8::MAX as usize) as u8;
            next
        };
        self.commit_active_profile(&updated)
    }

    /// Restores the factory-style DPI ladder for the active profile.
    pub fn reset_dpi_levels(&mut self) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("DPI levels", runtime)?;
        let range = self.snapshot.capabilities.dpi;
        let updated = {
            let profile = self
                .active_profile
                .as_ref()
                .ok_or("no active profile is loaded")?;
            let mut next = profile.clone();
            levels::reset_levels(&mut next, range).map_err(|err| err.to_string())?;
            next
        };
        self.commit_active_profile(&updated)
    }

    /// Writes a newly created profile into the first free slot and activates it.
    pub fn create_profile(&mut self, name: &str) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("new profile", runtime)?;
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        let count = self.profile_count;
        let range = self.snapshot.capabilities.dpi;
        let directory = self.directory.clone();
        let template = self
            .active_profile
            .clone()
            .filter(|profile| !profile.dpi_levels.is_empty())
            .unwrap_or_else(|| manage::default_profile(0, range));
        let (next, slot) = manage::allocatable_directory(&directory, count)
            .map_err(|err| err.to_string())?;
        let sector = next[slot].sector_id;
        let mut profile = if template.dpi_levels.is_empty() {
            manage::default_profile(slot as u8, range)
        } else {
            template
        };
        profile.index = slot as u8;
        let trimmed = name.trim();
        profile.name = if trimmed.is_empty() {
            String::new()
        } else {
            trimmed.to_string()
        };
        self.write_profiles_and_directory_verified(
            &[(sector, profile)],
            &next,
            "profile creation",
        )?;
        self.apply_directory(next);
        self.activate_profile(slot as u8)
    }

    /// Disables the profile in `slot`, switching to a remaining slot if it was active.
    pub fn delete_profile(&mut self, slot: u8) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("profile deletion", runtime)?;
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        let index = usize::from(slot);
        let directory = self.directory.clone();
        let next = manage::disabled_directory(&directory, index).map_err(|err| err.to_string())?;
        self.write_directory_verified(&next, "profile deletion")?;
        self.apply_directory(next);
        if usize::from(self.snapshot.active_profile_slot) == index {
            let current = self.snapshot.active_profile_slot;
            let target = next_active_slot(&self.directory, index, current)
                .ok_or("no active profile remains")?;
            self.activate_profile(target)?;
        }
        Ok(())
    }

    /// Copies the enabled profile at `source` into the enabled `target` slot.
    pub fn copy_profile(&mut self, source: u8, target: u8) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("profile copy", runtime)?;
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        if source == target {
            return Err("source and target profile slots must be different".into());
        }
        let directory = self.directory.clone();
        let source_entry = directory
            .get(usize::from(source))
            .copied()
            .ok_or_else(|| format!("profile slot {source} does not exist"))?;
        if !source_entry.enabled {
            return Err(format!("profile slot {source} is disabled"));
        }
        let target_entry = directory
            .get(usize::from(target))
            .copied()
            .ok_or_else(|| format!("profile slot {target} does not exist"))?;
        if !target_entry.enabled {
            return Err(format!("profile slot {target} is disabled"));
        }
        let format = self.profile_format;
        let size = self.sector_size;
        let mut copied = self
            .hidpp()?
            .read_profile(format, source_entry.sector_id, size)
            .map_err(|err| {
                format!(
                    "failed to read source profile (format {format}, sector 0x{:04x}, profile slot {}): {err}",
                    source_entry.sector_id,
                    source.saturating_add(1)
                )
            })?;
        copied.index = target;
        self.write_profile_verified(target_entry.sector_id, &copied, target, "profile copy")?;
        if self.snapshot.active_profile_slot == target {
            self.activate_profile(target)?;
        } else {
            self.profiles
                .retain(|profile| profile.index != copied.index);
        }
        Ok(())
    }

    /// Exports one enabled profile as a native portability JSON document.
    pub fn export_profile(&mut self, slot: u8, path: &str) -> Result<(), String> {
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        let index = usize::from(slot);
        if self
            .directory
            .get(index)
            .is_some_and(|entry| !entry.enabled)
        {
            return Err("this profile slot is disabled".into());
        }
        let sector = self
            .sectors
            .get(index)
            .copied()
            .ok_or("unknown profile slot")?;
        let format = self.profile_format;
        let size = self.sector_size;
        let mut profile = self
            .hidpp()?
            .read_profile(format, sector, size)
            .map_err(|err| err.to_string())?;
        profile.index = slot;
        write_native_file(path.trim(), &profile)
    }

    /// Imports a native or compatible `.g502profile` file into an enabled slot.
    pub fn import_profile(&mut self, slot: u8, path: &str) -> Result<Vec<String>, String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("profile import", runtime)?;
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        let index = usize::from(slot);
        let entry = *self.directory.get(index).ok_or("unknown profile slot")?;
        if !entry.enabled {
            return Err("this profile slot is disabled".into());
        }
        let text = fs::read_to_string(path.trim())
            .map_err(|err| format!("failed to read {}: {err}", path.trim()))?;
        let imported = parse_profile_text(&text)?;
        let mut profile = imported.profile;
        if profile.dpi_levels.is_empty() {
            return Err("profile does not contain any DPI stages".into());
        }
        if profile.dpi_levels.len() > levels::MAX_DPI_LEVELS {
            return Err(format!(
                "profile has {} DPI stages, maximum is {}",
                profile.dpi_levels.len(),
                levels::MAX_DPI_LEVELS
            ));
        }
        for level in &profile.dpi_levels {
            if !self.snapshot.capabilities.dpi_in_range(level.x)
                || !self.snapshot.capabilities.dpi_in_range(level.y)
            {
                return Err(format!(
                    "DPI {}x{} is outside this device's supported range",
                    level.x, level.y
                ));
            }
        }
        if !self
            .snapshot
            .capabilities
            .supports_rate(profile.polling_rate)
        {
            return Err(format!(
                "{} Hz is not supported by this device",
                profile.polling_rate.as_hz()
            ));
        }
        levels::normalize_markers(&mut profile);
        profile.index = slot;
        let sector = entry.sector_id;
        self.write_profile_verified(sector, &profile, slot, "profile import")?;
        if usize::from(self.snapshot.active_profile_slot) == index {
            self.activate_profile(slot)?;
        } else {
            self.profiles.retain(|existing| existing.index != slot);
        }
        Ok(imported.notes)
    }

    /// Initializes a missing, disabled, or unreadable onboard slot with defaults.
    pub fn init_profile(&mut self, slot: u8) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("profile initialization", runtime)?;
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        if !self.snapshot.supports_profile_auto_init {
            return Err("automatic profile initialization is not supported by this device".into());
        }
        let index = usize::from(slot);
        let format = self.profile_format;
        let size = self.sector_size;
        let count = self.profile_count;
        let range = self.snapshot.capabilities.dpi;
        let directory = self.directory.clone();
        if let Some(entry) = directory.get(index)
            && entry.enabled
        {
            let sector = entry.sector_id;
            let readable = self
                .hidpp()
                .and_then(|device| {
                    device
                        .read_profile(format, sector, size)
                        .map(|_| ())
                        .map_err(|err| err.to_string())
                })
                .is_ok();
            if readable {
                return Err(format!(
                    "profile slot {} already contains a readable profile",
                    slot + 1
                ));
            }
        }
        let factory_sector = self
            .factory_directory
            .get(index)
            .filter(|entry| entry.enabled)
            .map(|entry| entry.sector_id);
        let mut template = factory_sector
            .and_then(|sector| {
                self.hidpp().ok().and_then(|device| {
                    device
                        .read_profile_checked(format, sector, size, false)
                        .ok()
                })
            })
            .unwrap_or_else(|| manage::default_profile(slot, range));
        let mut next = directory.clone();
        if index == next.len() {
            let capacity = usize::from(count.max(1));
            if next.len() >= capacity {
                return Err(format!(
                    "all {capacity} onboard profile slots are already in use"
                ));
            }
            let sector = manage::next_free_sector(&next, count).ok_or_else(|| {
                "no free onboard sector for a new profile".to_string()
            })?;
            next.push(ProfileDirectoryEntry {
                sector_id: sector,
                enabled: true,
            });
        } else {
            next[index].enabled = true;
        }
        template.index = slot;
        let sector = next[index].sector_id;
        self.write_profiles_and_directory_verified(
            &[(sector, template)],
            &next,
            "profile initialization",
        )?;
        self.apply_directory(next);
        if usize::from(self.snapshot.active_profile_slot) == index {
            self.activate_profile(slot)?;
        }
        Ok(())
    }

    /// Writes clean factory defaults back to every onboard slot. Factory RAM
    /// profiles are copied when readable so model-specific button bindings and
    /// side buttons are preserved instead of left blank.
    pub fn restore_default_profiles(&mut self) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("profile restore", runtime)?;
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        let format = self.profile_format;
        let size = self.sector_size;
        let count = self.profile_count;
        let range = self.snapshot.capabilities.dpi;
        let directory = self.directory.clone();
        let factory_directory = self.factory_directory.clone();
        let mut templates = Vec::with_capacity(usize::from(count));
        for slot in 0..usize::from(count.max(1)) {
            let mut template = factory_directory
                .get(slot)
                .filter(|entry| entry.enabled)
                .and_then(|entry| {
                    self.hidpp().ok().and_then(|device| {
                        device
                            .read_profile_checked(format, entry.sector_id, size, false)
                            .ok()
                    })
                })
                .unwrap_or_else(|| manage::default_profile(slot as u8, range));
            template.index = slot as u8;
            templates.push(template);
        }
        let next = manage::restored_directory(&directory, count).map_err(|err| err.to_string())?;
        let writes: Vec<(u16, Profile)> = next
            .iter()
            .enumerate()
            .map(|(slot, entry)| {
                let mut profile = templates
                    .get(slot)
                    .cloned()
                    .unwrap_or_else(|| manage::default_profile(slot as u8, range));
                profile.index = slot as u8;
                (entry.sector_id, profile)
            })
            .collect();
        self.write_profiles_and_directory_verified(&writes, &next, "profile restore")?;
        self.apply_directory(next);
        self.profiles.clear();
        self.activate_profile(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{DpiLevel, DpiRange};
    use lxhub_hidpp::profiles::levels;

    use crate::messages::DeviceSnapshot;

    fn directory(states: &[bool]) -> Vec<ProfileDirectoryEntry> {
        states
            .iter()
            .enumerate()
            .map(|(slot, enabled)| ProfileDirectoryEntry {
                sector_id: slot as u16 + 1,
                enabled: *enabled,
            })
            .collect()
    }

    fn test_session() -> Session {
        let snapshot = DeviceSnapshot {
            has_onboard_profiles: true,
            ..DeviceSnapshot::default()
        };
        Session {
            device: None,
            battery_caps: None,
            snapshot,
            profile_format: 4,
            sector_size: 255,
            profile_count: 5,
            sectors: vec![1, 2, 3, 4, 5],
            directory: directory(&[true, true, true, true, true]),
            factory_directory: Vec::new(),
            user_directory_present: true,
            active_sector: Some(1),
            active_profile: Some(profile_with(&[800], 0)),
            active_read_only: false,
            profiles: Vec::new(),
            audio: None,
            reprog_controls: Vec::new(),
            reprog_button_sources: std::collections::HashMap::new(),
            lighting_info: None,
            lighting_lease: None,
            supported_dpi: Vec::new(),
            per_key_mode: crate::session::PerKeyMode::None,
        }
    }

    fn profile_with(stages: &[u16], active: u8) -> Profile {
        Profile {
            dpi_levels: stages
                .iter()
                .map(|value| DpiLevel::uniform(*value))
                .collect(),
            active_dpi: active,
            ..Profile::default()
        }
    }

    #[test]
    fn cannot_remove_the_last_remaining_dpi_level() {
        let mut session = test_session();
        session.active_profile = Some(profile_with(&[800], 0));
        let err = session.remove_dpi_level(0).unwrap_err();
        assert!(err.contains("last remaining DPI level"), "{err}");
        assert_eq!(session.active_profile.as_ref().unwrap().dpi_levels.len(), 1);
    }

    #[test]
    fn removing_a_dpi_level_shifts_the_active_stage_safely() {
        let mut profile = profile_with(&[400, 800, 1600], 2);
        levels::remove_level(&mut profile, 2).unwrap();
        assert_eq!(profile.dpi_levels.len(), 2);
        assert_eq!(profile.active_dpi, 1);
        assert_eq!(profile.active_dpi_level(), Some(&DpiLevel::uniform(800)));

        let mut profile = profile_with(&[400, 800, 1600], 2);
        levels::remove_level(&mut profile, 0).unwrap();
        assert_eq!(profile.active_dpi, 1);
        assert_eq!(profile.active_dpi_level(), Some(&DpiLevel::uniform(1600)));
    }

    #[test]
    fn cannot_delete_the_last_active_profile() {
        let mut session = test_session();
        session.directory = directory(&[true, false, false, false, false]);
        session.sectors = session
            .directory
            .iter()
            .map(|entry| entry.sector_id)
            .collect();
        let err = session.delete_profile(0).unwrap_err();
        assert!(err.contains("last active profile"), "{err}");
        assert!(session.directory[0].enabled);
    }

    #[test]
    fn deleting_the_active_profile_switches_to_a_remaining_slot() {
        let entries = directory(&[true, false, false, false, false]);
        // Active slot 2 removed: falls back to the closest enabled slot below.
        assert_eq!(next_active_slot(&entries, 2, 2), Some(0));
        let entries = directory(&[false, false, true, false, true]);
        // Active slot 1 removed: prefers the next enabled slot above it.
        assert_eq!(next_active_slot(&entries, 1, 1), Some(2));
        // Removing a non-active slot keeps the current slot when it is enabled.
        assert_eq!(next_active_slot(&entries, 3, 2), Some(2));
        assert_eq!(
            next_active_slot(&directory(&[true, false, true, false, false]), 1, 0),
            Some(0)
        );
        assert_eq!(next_active_slot(&directory(&[false]), 0, 0), None);
    }

    #[test]
    fn restoring_defaults_repopulates_levels_and_profiles() {
        let range = DpiRange::default();
        assert_eq!(
            levels::default_levels(range)
                .iter()
                .map(|level| level.x)
                .collect::<Vec<_>>(),
            vec![400, 800, 1600, 3200, 6400]
        );
        let disabled = directory(&[true, false, true, false, false]);
        let restored = manage::restored_directory(&disabled, 5).unwrap();
        assert_eq!(restored, directory(&[true, true, true, true, true]));
        assert_eq!(manage::enabled_count(&restored), 5);
    }
}

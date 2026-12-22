//! Onboard profile management: create, delete and restore profiles in a
//! sector-based onboard memory model.
//!
//! Physical flash sectors are fixed in count, so profiles are managed through
//! the profile directory in sector `0x0000`. Disabled entries stay in the
//! directory so slot numbers (and the `number - 1` profile index mapping) never
//! shift when a profile is deleted; creating a profile re-enables the first
//! disabled entry, or appends one while the directory is below `profile_count`.

use lxhub_core::{DpiRange, Profile};

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::onboard::{
    OnboardProfiles, PROFILE_DIRECTORY_END, PROFILE_DIRECTORY_SECTOR, ProfileDirectoryEntry,
    parse_profile_directory,
};
use crate::profiles::{encode_profile, levels};
use crate::transport::Transport;

/// Directory used when onboard memory is erased: sectors `0x0001..`.
pub fn fallback_directory(profile_count: u8) -> Vec<ProfileDirectoryEntry> {
    (1..=profile_count)
        .map(|sector| ProfileDirectoryEntry {
            sector_id: u16::from(sector),
            enabled: true,
        })
        .collect()
}

/// Reads the profile directory from sector `0x0000`, falling back to
/// [`fallback_directory`] when the memory is erased.
pub fn read_directory<T: Transport>(
    client: &mut HidppClient<T>,
    sector_size: u16,
    profile_count: u8,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let raw = OnboardProfiles::read_sector(client, PROFILE_DIRECTORY_SECTOR, sector_size)?;
    let entries: Vec<ProfileDirectoryEntry> = parse_profile_directory(&raw)
        .into_iter()
        .filter(|entry| {
            entry.sector_id != PROFILE_DIRECTORY_SECTOR && entry.sector_id != PROFILE_DIRECTORY_END
        })
        .collect();
    if entries.is_empty() {
        return Ok(fallback_directory(profile_count));
    }
    Ok(entries)
}

/// Serialises directory `entries` into a full sector image: 4-byte big-endian
/// entries followed by the `0xFFFF` terminator and erased `0xFF` padding.
pub fn encode_directory(
    entries: &[ProfileDirectoryEntry],
    sector_size: u16,
) -> Result<Vec<u8>, HidppError> {
    let size = usize::from(sector_size);
    let needed = entries.len() * 4 + 4;
    if needed > size {
        return Err(HidppError::InvalidData(format!(
            "{needed} directory bytes do not fit a {size}-byte sector"
        )));
    }
    let mut data = vec![0xFFu8; size];
    for (index, entry) in entries.iter().enumerate() {
        let offset = index * 4;
        data[offset..offset + 2].copy_from_slice(&entry.sector_id.to_be_bytes());
        data[offset + 2] = u8::from(entry.enabled);
        data[offset + 3] = 0x00;
    }
    Ok(data)
}

/// Writes `entries` back into the directory sector `0x0000`.
pub fn write_directory<T: Transport>(
    client: &mut HidppClient<T>,
    entries: &[ProfileDirectoryEntry],
    sector_size: u16,
) -> Result<(), HidppError> {
    let raw = encode_directory(entries, sector_size)?;
    OnboardProfiles::write_sector(client, PROFILE_DIRECTORY_SECTOR, &raw)
}

/// Number of enabled directory entries (profiles the device cycles through).
pub fn enabled_count(entries: &[ProfileDirectoryEntry]) -> usize {
    entries.iter().filter(|entry| entry.enabled).count()
}

/// Returns a copy of `entries` with `slot` disabled, enforcing the invariant
/// that at least one profile always stays active.
pub fn disabled_directory(
    entries: &[ProfileDirectoryEntry],
    slot: usize,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let mut next = entries.to_vec();
    let entry = next
        .get(slot)
        .ok_or_else(|| HidppError::InvalidData(format!("profile slot {slot} does not exist")))?;
    if !entry.enabled {
        return Err(HidppError::InvalidData(format!(
            "profile slot {slot} is already disabled"
        )));
    }
    if enabled_count(&next) <= 1 {
        return Err(HidppError::InvalidData(
            "cannot delete the last active profile".into(),
        ));
    }
    next[slot].enabled = false;
    Ok(next)
}

/// Marks directory entry `slot` as disabled and writes the directory back.
pub fn disable_slot<T: Transport>(
    client: &mut HidppClient<T>,
    entries: &[ProfileDirectoryEntry],
    slot: usize,
    sector_size: u16,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let next = disabled_directory(entries, slot)?;
    write_directory(client, &next, sector_size)?;
    Ok(next)
}

/// Lowest sector ID in `1..=profile_count` that no directory entry uses.
pub fn next_free_sector(entries: &[ProfileDirectoryEntry], profile_count: u8) -> Option<u16> {
    (1..=u16::from(profile_count.max(1)))
        .find(|sector| !entries.iter().any(|entry| entry.sector_id == *sector))
}

/// A clean factory-style profile for `slot`.
pub fn default_profile(slot: u8, range: DpiRange) -> Profile {
    Profile {
        index: slot,
        dpi_levels: levels::default_levels(range),
        ..Profile::default()
    }
}

/// Chooses the slot a new profile occupies: the first disabled entry, or a
/// freshly appended entry while the directory is below `profile_count`.
pub fn allocatable_directory(
    entries: &[ProfileDirectoryEntry],
    profile_count: u8,
) -> Result<(Vec<ProfileDirectoryEntry>, usize), HidppError> {
    let mut next = entries.to_vec();
    if let Some(slot) = next.iter().position(|entry| !entry.enabled) {
        next[slot].enabled = true;
        return Ok((next, slot));
    }
    let capacity = usize::from(profile_count.max(1));
    if next.len() >= capacity {
        return Err(HidppError::InvalidData(format!(
            "all {capacity} onboard profile slots are already in use"
        )));
    }
    let sector = next_free_sector(&next, profile_count).ok_or_else(|| {
        HidppError::InvalidData("no free onboard sector for a new profile".into())
    })?;
    next.push(ProfileDirectoryEntry {
        sector_id: sector,
        enabled: true,
    });
    let slot = next.len() - 1;
    Ok((next, slot))
}

/// Creates a profile with `name` in the first available slot, writing the
/// payload before the directory entry that enables it.
pub fn create_profile<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    profile_count: u8,
    entries: &[ProfileDirectoryEntry],
    range: DpiRange,
    name: &str,
) -> Result<(Vec<ProfileDirectoryEntry>, u8), HidppError> {
    let (next, slot) = allocatable_directory(entries, profile_count)?;
    let mut profile = default_profile(slot as u8, range);
    let trimmed = name.trim();
    if !trimmed.is_empty() {
        profile.name = trimmed.to_string();
    }
    let payload = encode_profile(format, &profile, sector_size)?;
    OnboardProfiles::write_sector(client, next[slot].sector_id, &payload)?;
    write_directory(client, &next, sector_size)?;
    Ok((next, slot as u8))
}

/// Copies the enabled profile at `source` into another enabled slot.
///
/// Both directory entries must already exist and be enabled; the target's
/// sector ID is preserved and its payload is replaced with the source profile
/// re-indexed for the target slot.
pub fn copy_profile<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    entries: &[ProfileDirectoryEntry],
    source: usize,
    target: usize,
) -> Result<Profile, HidppError> {
    if source == target {
        return Err(HidppError::InvalidData(
            "source and target profile slots must be different".into(),
        ));
    }
    let source_entry = entries
        .get(source)
        .ok_or_else(|| HidppError::InvalidData(format!("profile slot {source} does not exist")))?;
    if !source_entry.enabled {
        return Err(HidppError::InvalidData(format!(
            "profile slot {source} is disabled"
        )));
    }
    let target_entry = entries
        .get(target)
        .ok_or_else(|| HidppError::InvalidData(format!("profile slot {target} does not exist")))?;
    if !target_entry.enabled {
        return Err(HidppError::InvalidData(format!(
            "profile slot {target} is disabled"
        )));
    }
    let raw = OnboardProfiles::read_sector(client, source_entry.sector_id, sector_size)?;
    let mut profile = crate::profiles::decode_profile(format, &raw)?;
    profile.index = target as u8;
    let payload = encode_profile(format, &profile, sector_size)?;
    OnboardProfiles::write_sector(client, target_entry.sector_id, &payload)?;
    Ok(profile)
}

/// Writes a clean factory-style profile into an empty, disabled, or
/// uninitialized slot and enables its directory entry.
///
/// `slot` must be an existing directory entry or the next appendable entry.
/// Callers are responsible for refusing to overwrite a readable profile.
pub fn initialize_slot<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    profile_count: u8,
    entries: &[ProfileDirectoryEntry],
    range: DpiRange,
    slot: usize,
) -> Result<(Vec<ProfileDirectoryEntry>, Profile), HidppError> {
    if !matches!(format, 2..=4) {
        return Err(HidppError::InvalidData(format!(
            "automatic profile initialization is not supported for profile format {format}"
        )));
    }
    if slot > entries.len() {
        return Err(HidppError::InvalidData(format!(
            "profile slot {slot} cannot be initialized without earlier slots"
        )));
    }
    let mut next = entries.to_vec();
    if slot == next.len() {
        let capacity = usize::from(profile_count.max(1));
        if next.len() >= capacity {
            return Err(HidppError::InvalidData(format!(
                "all {capacity} onboard profile slots are already in use"
            )));
        }
        let sector = next_free_sector(&next, profile_count).ok_or_else(|| {
            HidppError::InvalidData("no free onboard sector for a new profile".into())
        })?;
        next.push(ProfileDirectoryEntry {
            sector_id: sector,
            enabled: true,
        });
    } else {
        next[slot].enabled = true;
    }
    let profile = default_profile(slot as u8, range);
    let payload = encode_profile(format, &profile, sector_size)?;
    OnboardProfiles::write_sector(client, next[slot].sector_id, &payload)?;
    write_directory(client, &next, sector_size)?;
    Ok((next, profile))
}

/// Enables every entry and appends missing slots up to `profile_count`.
pub fn restored_directory(
    entries: &[ProfileDirectoryEntry],
    profile_count: u8,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let target = usize::from(profile_count.max(1));
    let mut next = entries.to_vec();
    for entry in &mut next {
        entry.enabled = true;
    }
    while next.len() < target {
        let sector = next_free_sector(&next, profile_count).ok_or_else(|| {
            HidppError::InvalidData("no free onboard sector to restore profiles".into())
        })?;
        next.push(ProfileDirectoryEntry {
            sector_id: sector,
            enabled: true,
        });
    }
    Ok(next)
}

/// Writes clean factory-style defaults into every profile slot and re-enables
/// the whole directory.
pub fn restore_defaults<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    profile_count: u8,
    entries: &[ProfileDirectoryEntry],
    range: DpiRange,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let next = restored_directory(entries, profile_count)?;
    for (slot, entry) in next.iter().enumerate() {
        let payload = encode_profile(format, &default_profile(slot as u8, range), sector_size)?;
        OnboardProfiles::write_sector(client, entry.sector_id, &payload)?;
    }
    write_directory(client, &next, sector_size)?;
    Ok(next)
}

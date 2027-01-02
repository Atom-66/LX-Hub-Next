//! Onboard profile management: create, delete and restore profiles in a
//! sector-based onboard memory model.
//!
//! Physical flash sectors are fixed in count, so profiles are managed through
//! the profile directory in sector `0x0000`. Disabled entries stay in the
//! directory so slot numbers (and the `number - 1` profile index mapping) never
//! shift when a profile is deleted; creating a profile re-enables the first
//! disabled entry, or appends one while the directory is below `profile_count`.

use lxhub_core::{ButtonAction, ButtonAssignment, DpiRange, MouseAction, Profile};

use crate::client::HidppClient;
use crate::crc16::{crc16_ccitt_false, verify_crc16};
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

/// Validates a user profile directory before it is encoded or written.
///
/// A sealed directory must reference only profile sectors inside
/// `1..=profile_count`, list each sector at most once, contain at least one
/// enabled profile and never exceed `profile_count` entries. Rejecting bad
/// directories before a flash write prevents firmware from silently falling
/// back to the factory profiles and losing the user catalog.
pub fn validate_directory(
    entries: &[ProfileDirectoryEntry],
    profile_count: u8,
) -> Result<(), HidppError> {
    let capacity = usize::from(profile_count);
    if capacity == 0 {
        return Err(HidppError::InvalidData(
            "profile directory cannot be validated without profile slots".into(),
        ));
    }
    if entries.is_empty() {
        return Err(HidppError::InvalidData(
            "profile directory has no entries".into(),
        ));
    }
    if entries.len() > capacity {
        return Err(HidppError::InvalidData(format!(
            "profile directory has {} entries but the device has {capacity} profile slots",
            entries.len()
        )));
    }
    validate_directory_structure(entries)?;
    let mut enabled = 0usize;
    for (index, entry) in entries.iter().enumerate() {
        if entry.sector_id > u16::from(profile_count) {
            return Err(HidppError::InvalidData(format!(
                "profile directory entry {index} uses sector 0x{:04x}, allowed sectors are 0x0001..=0x{:04x}",
                entry.sector_id, profile_count
            )));
        }
        if entry.enabled {
            enabled += 1;
        }
    }
    if enabled == 0 {
        return Err(HidppError::InvalidData(
            "profile directory must keep at least one enabled profile".into(),
        ));
    }
    Ok(())
}

/// Structural checks that do not need the device's profile count.
fn validate_directory_structure(entries: &[ProfileDirectoryEntry]) -> Result<(), HidppError> {
    if entries.is_empty() {
        return Err(HidppError::InvalidData(
            "profile directory has no entries".into(),
        ));
    }
    let mut seen: Vec<u16> = Vec::with_capacity(entries.len());
    let mut any_enabled = false;
    for (index, entry) in entries.iter().enumerate() {
        if entry.sector_id == PROFILE_DIRECTORY_SECTOR
            || entry.sector_id == PROFILE_DIRECTORY_END
        {
            return Err(HidppError::InvalidData(format!(
                "profile directory entry {index} uses reserved sector 0x{:04x}",
                entry.sector_id
            )));
        }
        if seen.contains(&entry.sector_id) {
            return Err(HidppError::InvalidData(format!(
                "profile directory entry {index} duplicates sector 0x{:04x}",
                entry.sector_id
            )));
        }
        seen.push(entry.sector_id);
        any_enabled |= entry.enabled;
    }
    if !any_enabled {
        return Err(HidppError::InvalidData(
            "profile directory must keep at least one enabled profile".into(),
        ));
    }
    Ok(())
}

/// Parses and fully validates a directory sector: CRC-16, the `ffff 0000`
/// terminator and every entry against `profile_count`.
pub fn parse_valid_directory(
    raw: &[u8],
    profile_count: u8,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    verify_crc16(raw)?;
    let entries = parse_profile_directory(raw);
    let terminator = entries.len() * 4;
    let terminator_bytes = raw.get(terminator..terminator + 4);
    if terminator_bytes != Some(&[0xFF, 0xFF, 0x00, 0x00]) {
        return Err(HidppError::InvalidData(format!(
            "profile directory terminator is missing at offset {terminator} (expected ff ff 00 00, got {})",
            terminator_bytes
                .map(|bytes| bytes
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<Vec<_>>()
                    .join(" "))
                .unwrap_or_else(|| "end of sector".into())
        )));
    }
    validate_directory(&entries, profile_count)?;
    Ok(entries)
}

/// Reads the profile directory from sector `0x0000`, falling back to
/// [`fallback_directory`] when the memory is erased or the sealed directory
/// fails CRC, terminator or entry validation.
pub fn read_directory<T: Transport>(
    client: &mut HidppClient<T>,
    sector_size: u16,
    profile_count: u8,
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let raw = OnboardProfiles::read_sector(client, PROFILE_DIRECTORY_SECTOR, sector_size)?;
    if let Ok(entries) = parse_valid_directory(&raw, profile_count) {
        return Ok(entries);
    }
    Ok(fallback_directory(profile_count))
}

/// Serialises directory `entries` into a full sealed sector image: 4-byte
/// big-endian entries, the `ffff 0000` terminator, `0xFF` padding and the
/// trailing CRC-16/CCITT-FALSE (big-endian). Firmware rejects a user directory
/// without a valid CRC and falls back to the read-only factory profiles.
pub fn encode_directory(
    entries: &[ProfileDirectoryEntry],
    sector_size: u16,
) -> Result<Vec<u8>, HidppError> {
    validate_directory_structure(entries)?;
    let size = usize::from(sector_size);
    let needed = entries.len() * 4 + 4 + 2;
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
    let terminator = entries.len() * 4;
    data[terminator] = 0xFF;
    data[terminator + 1] = 0xFF;
    data[terminator + 2] = 0x00;
    data[terminator + 3] = 0x00;
    let crc = crc16_ccitt_false(&data[..size - 2]);
    data[size - 2..].copy_from_slice(&crc.to_be_bytes());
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
///
/// The first three buttons always receive the standard left/right/middle
/// mouse bindings so a freshly created or reset profile can never leave the
/// pointer buttons dead; model-specific defaults come from the device's
/// factory profile where it exists.
pub fn default_profile(slot: u8, range: DpiRange) -> Profile {
    Profile {
        index: slot,
        dpi_levels: levels::default_levels(range),
        buttons: vec![
            ButtonAssignment::new(1, ButtonAction::Mouse(MouseAction::Left)),
            ButtonAssignment::new(2, ButtonAction::Mouse(MouseAction::Right)),
            ButtonAssignment::new(3, ButtonAction::Mouse(MouseAction::Middle)),
        ],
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
    let template = default_profile(0, range);
    create_profile_from(
        client,
        format,
        sector_size,
        profile_count,
        entries,
        range,
        name,
        &template,
    )
}

/// Creates a profile in the first available slot using `template` for its
/// bindings, DPI ladder and lighting (index/name are replaced).
#[allow(clippy::too_many_arguments)]
pub fn create_profile_from<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    profile_count: u8,
    entries: &[ProfileDirectoryEntry],
    range: DpiRange,
    name: &str,
    template: &Profile,
) -> Result<(Vec<ProfileDirectoryEntry>, u8), HidppError> {
    let (next, slot) = allocatable_directory(entries, profile_count)?;
    let mut profile = if template.dpi_levels.is_empty() {
        default_profile(slot as u8, range)
    } else {
        template.clone()
    };
    profile.index = slot as u8;
    let trimmed = name.trim();
    if !trimmed.is_empty() {
        profile.name = trimmed.to_string();
    } else {
        profile.name = String::new();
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
    let profile = default_profile(slot as u8, range);
    initialize_slot_with_profile(
        client,
        format,
        sector_size,
        profile_count,
        entries,
        slot,
        profile,
    )
}

/// Like [`initialize_slot`] but seeds the slot from `template` (for example the
/// matching factory profile) instead of generic defaults.
pub fn initialize_slot_with_profile<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    profile_count: u8,
    entries: &[ProfileDirectoryEntry],
    slot: usize,
    mut profile: Profile,
) -> Result<(Vec<ProfileDirectoryEntry>, Profile), HidppError> {
    if !matches!(format, 2..=5) {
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
    profile.index = slot as u8;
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
    let templates: Vec<Profile> = (0..usize::from(profile_count.max(1)))
        .map(|slot| default_profile(slot as u8, range))
        .collect();
    restore_profile_set(
        client,
        format,
        sector_size,
        profile_count,
        entries,
        &templates,
    )
}

/// Writes `profiles` (one per slot, in slot order) into a fully enabled
/// directory, filling missing entries with factory-style defaults.
pub fn restore_profile_set<T: Transport>(
    client: &mut HidppClient<T>,
    format: u8,
    sector_size: u16,
    profile_count: u8,
    entries: &[ProfileDirectoryEntry],
    profiles: &[Profile],
) -> Result<Vec<ProfileDirectoryEntry>, HidppError> {
    let next = restored_directory(entries, profile_count)?;
    for (slot, entry) in next.iter().enumerate() {
        let profile = profiles
            .get(slot)
            .cloned()
            .unwrap_or_else(|| default_profile(slot as u8, DpiRange::default()));
        let payload = encode_profile(format, &profile, sector_size)?;
        OnboardProfiles::write_sector(client, entry.sector_id, &payload)?;
    }
    write_directory(client, &next, sector_size)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc16::verify_crc16;
    use crate::framing::Report;
    use crate::transport::MockTransport;

    #[test]
    fn directory_sector_is_sealed_with_crc_and_terminator() {
        let entries = vec![
            ProfileDirectoryEntry {
                sector_id: 1,
                enabled: true,
            },
            ProfileDirectoryEntry {
                sector_id: 2,
                enabled: false,
            },
        ];
        let sector = encode_directory(&entries, 255).unwrap();
        assert_eq!(sector.len(), 255);
        assert_eq!(&sector[0..4], &[0x00, 0x01, 0x01, 0x00]);
        assert_eq!(&sector[4..8], &[0x00, 0x02, 0x00, 0x00]);
        assert_eq!(&sector[8..12], &[0xFF, 0xFF, 0x00, 0x00]);
        assert!(verify_crc16(&sector).is_ok());
        assert_eq!(parse_profile_directory(&sector), entries);
    }

    #[test]
    fn read_directory_falls_back_when_crc_is_missing() {
        let mut client = HidppClient::new(
            MockTransport::new(|req: &Report| {
                // Erased/unsealed directory: all 0xFF (no valid CRC).
                assert_eq!(req.function_id(), 0x05);
                req.reply(&[0xFF; 16])
            }),
            0xFF,
        );
        client.features_mut().insert(0x8100, 7);
        let entries = read_directory(&mut client, 255, 3).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().all(|entry| entry.enabled));
        assert_eq!(entries[0].sector_id, 1);
        assert_eq!(entries[2].sector_id, 3);
    }

    #[test]
    fn initialize_slot_supports_format_five() {
        let requested = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let sink = requested.clone();
        let mut client = HidppClient::new(
            MockTransport::new(move |req: &Report| {
                if req.id == crate::framing::ReportId::Long {
                    sink.lock().unwrap().push(req.params().to_vec());
                }
                req.reply(&[0; 16])
            }),
            0xFF,
        );
        client.features_mut().insert(0x8100, 7);
        let entries = fallback_directory(2);
        let (next, profile) = initialize_slot(
            &mut client,
            5,
            255,
            5,
            &entries,
            DpiRange::new(100, 25600, 50),
            0,
        )
        .expect("format 5 initializes");
        assert_eq!(next[0].sector_id, 1);
        assert!(next[0].enabled);
        assert_eq!(profile.buttons.len(), 3);
        let written = requested.lock().unwrap();
        // Profile payload first, then the sealed directory sector.
        assert!(written.len() >= 2);
        let directory = written.last().unwrap();
        assert_eq!(directory.len(), 16);
    }

    #[test]
    fn directory_validation_rejects_duplicates_out_of_range_and_disabled_only() {
        let duplicate = vec![
            ProfileDirectoryEntry {
                sector_id: 1,
                enabled: true,
            },
            ProfileDirectoryEntry {
                sector_id: 1,
                enabled: false,
            },
        ];
        assert!(validate_directory(&duplicate, 5).is_err());

        let out_of_range = vec![ProfileDirectoryEntry {
            sector_id: 6,
            enabled: true,
        }];
        let err = validate_directory(&out_of_range, 5).unwrap_err().to_string();
        assert!(err.contains("allowed sectors"), "{err}");

        let reserved = vec![ProfileDirectoryEntry {
            sector_id: 0,
            enabled: true,
        }];
        assert!(encode_directory(&reserved, 255).is_err());

        let disabled = vec![ProfileDirectoryEntry {
            sector_id: 1,
            enabled: false,
        }];
        let err = validate_directory(&disabled, 5).unwrap_err().to_string();
        assert!(err.contains("at least one enabled"), "{err}");
        assert!(encode_directory(&disabled, 255).is_err());

        let too_many: Vec<_> = (1..=6)
            .map(|sector_id| ProfileDirectoryEntry {
                sector_id,
                enabled: true,
            })
            .collect();
        assert!(validate_directory(&too_many, 5).is_err());
    }

    #[test]
    fn parse_valid_directory_checks_crc_terminator_and_entries() {
        let entries = vec![
            ProfileDirectoryEntry {
                sector_id: 1,
                enabled: true,
            },
            ProfileDirectoryEntry {
                sector_id: 3,
                enabled: false,
            },
        ];
        let encoded = encode_directory(&entries, 255).unwrap();
        assert_eq!(parse_valid_directory(&encoded, 5).unwrap(), entries);

        // Flipping a payload byte must fail the CRC check.
        let mut bad_crc = encoded.clone();
        bad_crc[0] ^= 0xFF;
        let err = parse_valid_directory(&bad_crc, 5).unwrap_err().to_string();
        assert!(err.contains("CRC"), "{err}");

        // Correct CRC but a malformed terminator must be rejected.
        let mut bad_terminator = encoded[..253].to_vec();
        bad_terminator[8..12].copy_from_slice(&[0xFF, 0xFF, 0x12, 0x34]);
        let crc = crate::crc16::crc16_ccitt_false(&bad_terminator);
        bad_terminator.extend_from_slice(&crc.to_be_bytes());
        let err = parse_valid_directory(&bad_terminator, 5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("terminator"), "{err}");

        // A directory entry outside 1..=profile_count is refused.
        let encoded = encode_directory(&entries, 255).unwrap();
        let err = parse_valid_directory(&encoded, 2).unwrap_err().to_string();
        assert!(err.contains("allowed sectors"), "{err}");
    }
}

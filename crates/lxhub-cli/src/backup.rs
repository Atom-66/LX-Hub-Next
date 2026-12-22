//! Onboard profile backup/restore using the real sector IDs from the device
//! profile directory (sector `0x0000` is the directory, never a profile).

use std::fs;
use std::path::Path;

use lxhub_core::Profile;
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::profiles;
use serde::{Deserialize, Serialize};

use crate::device::{open_device, profile_params, profile_sectors};

/// Backup format version written to and expected from JSON files.
pub const BACKUP_VERSION: u8 = 1;

/// A complete onboard-profile backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupFile {
    pub version: u8,
    pub format: u8,
    pub sector_size: u16,
    pub profiles: Vec<BackupProfile>,
}

/// One profile together with the onboard sector it lives in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupProfile {
    pub sector_id: u16,
    pub profile: Profile,
}

/// Reads every profile sector referenced by the directory into a JSON backup.
pub fn backup(device_path: Option<&Path>, path: &Path) -> Result<(), String> {
    let mut opened = open_device(device_path)?;
    let (format, sector_size, profile_count) = profile_params(&mut opened)?;
    let sectors = profile_sectors(&mut opened, sector_size, profile_count)?;

    let mut entries = Vec::new();
    for sector in sectors {
        let raw = OnboardProfiles::read_sector(opened.device.client_mut(), sector, sector_size)
            .map_err(|err| format!("failed to read sector 0x{sector:04x}: {err}"))?;
        match profiles::decode_profile(format, &raw) {
            Ok(profile) => entries.push(BackupProfile {
                sector_id: sector,
                profile,
            }),
            Err(err) => eprintln!("warning: skipping sector 0x{sector:04x}: {err}"),
        }
    }

    let file = BackupFile {
        version: BACKUP_VERSION,
        format,
        sector_size,
        profiles: entries,
    };
    let json = serde_json::to_string_pretty(&file).map_err(|err| err.to_string())?;
    fs::write(path, json).map_err(|err| format!("failed to write {}: {err}", path.display()))?;
    println!(
        "Backed up {} profile(s) to {}",
        file.profiles.len(),
        path.display()
    );
    Ok(())
}

/// Writes profiles from a JSON backup back into their original sectors.
pub fn restore(device_path: Option<&Path>, path: &Path) -> Result<(), String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let file: BackupFile =
        serde_json::from_str(&raw).map_err(|err| format!("invalid backup file: {err}"))?;
    if file.version != BACKUP_VERSION {
        return Err(format!("unsupported backup version {}", file.version));
    }

    let mut opened = open_device(device_path)?;
    let (format, sector_size, _profile_count) = profile_params(&mut opened)?;
    if file.format != format {
        return Err(format!(
            "backup profile format {} does not match device format {format}",
            file.format
        ));
    }
    if file.sector_size != sector_size {
        return Err(format!(
            "backup sector size {} does not match device sector size {sector_size}",
            file.sector_size
        ));
    }

    let mut written = 0usize;
    for entry in &file.profiles {
        if entry.sector_id == 0 {
            eprintln!("warning: skipping profile entry with invalid sector 0x0000");
            continue;
        }
        let encoded = profiles::encode_profile(format, &entry.profile, sector_size)
            .map_err(|err| format!("failed to encode profile {}: {err}", entry.profile.index))?;
        OnboardProfiles::write_sector(opened.device.client_mut(), entry.sector_id, &encoded)
            .map_err(|err| format!("failed to write sector 0x{:04x}: {err}", entry.sector_id))?;
        written += 1;
    }
    println!("Restored {written} profile(s) from {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_file_round_trips_preserving_sector_ids() {
        let file = BackupFile {
            version: BACKUP_VERSION,
            format: 4,
            sector_size: 255,
            profiles: vec![
                BackupProfile {
                    sector_id: 1,
                    profile: Profile {
                        index: 0,
                        ..Profile::default()
                    },
                },
                BackupProfile {
                    sector_id: 4,
                    profile: Profile {
                        index: 1,
                        ..Profile::default()
                    },
                },
            ],
        };
        let json = serde_json::to_string(&file).unwrap();
        let back: BackupFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, file);
        assert_eq!(back.profiles[0].sector_id, 1);
        assert_eq!(back.profiles[1].sector_id, 4);
    }
}

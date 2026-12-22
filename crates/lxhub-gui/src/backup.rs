//! Onboard profile backup/restore as JSON, keyed by real sector IDs.

use std::fs;

use lxhub_core::Profile;
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::profiles;
use serde::{Deserialize, Serialize};

use crate::session::Session;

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

/// Reads every profile sector into a JSON backup file.
pub fn write_backup(session: &mut Session, path: &str) -> Result<String, String> {
    let format = session.profile_format;
    let sector_size = session.sector_size;
    let mut entries = Vec::new();
    for sector in session.sectors.clone() {
        let raw = OnboardProfiles::read_sector(session.hidpp()?.client_mut(), sector, sector_size)
            .map_err(|err| format!("failed to read sector 0x{sector:04x}: {err}"))?;
        if let Ok(profile) = profiles::decode_profile(format, &raw) {
            entries.push(BackupProfile {
                sector_id: sector,
                profile,
            });
        }
    }
    let file = BackupFile {
        version: BACKUP_VERSION,
        format,
        sector_size,
        profiles: entries,
    };
    let json = serde_json::to_string_pretty(&file).map_err(|err| err.to_string())?;
    fs::write(path, json).map_err(|err| format!("failed to write {path}: {err}"))?;
    Ok(format!(
        "Backed up {} profile(s) to {path}",
        file.profiles.len()
    ))
}

/// Writes profiles from a JSON backup back into their original sectors.
pub fn restore_backup(session: &mut Session, path: &str) -> Result<String, String> {
    session.ensure_writable("backup restore")?;
    let raw = fs::read_to_string(path).map_err(|err| format!("failed to read {path}: {err}"))?;
    let file: BackupFile =
        serde_json::from_str(&raw).map_err(|err| format!("invalid backup file: {err}"))?;
    if file.version != BACKUP_VERSION {
        return Err(format!("unsupported backup version {}", file.version));
    }
    if file.format != session.profile_format {
        return Err(format!(
            "backup profile format {} does not match device format {}",
            file.format, session.profile_format
        ));
    }
    if file.sector_size != session.sector_size {
        return Err(format!(
            "backup sector size {} does not match device sector size {}",
            file.sector_size, session.sector_size
        ));
    }

    let mut written = 0usize;
    for entry in &file.profiles {
        if entry.sector_id == 0 {
            continue;
        }
        let encoded =
            profiles::encode_profile(session.profile_format, &entry.profile, session.sector_size)
                .map_err(|err| format!("failed to encode profile {}: {err}", entry.profile.index))?;
        OnboardProfiles::write_sector(session.hidpp()?.client_mut(), entry.sector_id, &encoded)
            .map_err(|err| format!("failed to write sector 0x{:04x}: {err}", entry.sector_id))?;
        written += 1;
    }
    Ok(format!("Restored {written} profile(s) from {path}"))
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

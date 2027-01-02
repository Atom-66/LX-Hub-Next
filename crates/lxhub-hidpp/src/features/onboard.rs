//! HID++ 2.0 feature 0x8100 – OnboardProfiles.
//!
//! Functions: 0 `getDesc()`, 1 `setMode(mode)` (1 = onboard, 2 = host),
//! 2 `getMode()`, 3 `setCurrentProfile(...)`, 4 `getCurrentProfile()`,
//! 5 `memoryRead(sector, offset)` → 16 bytes, 6 `memoryAddrWrite(sector,
//! offset, len)`, 7 `memoryWrite(16 bytes)`, 8 `memoryWriteEnd()`,
//! 11 `getCurrentDpiIndex()`, 12 `setCurrentDpiIndex(index)`.
//! Sector numbers, offsets, and descriptor multi-byte fields are big-endian.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8100;

const FN_GET_DESC: u8 = 0;
const FN_SET_MODE: u8 = 1;
const FN_GET_MODE: u8 = 2;
const FN_SET_CURRENT_PROFILE: u8 = 3;
const FN_GET_CURRENT_PROFILE: u8 = 4;
const FN_MEMORY_READ: u8 = 5;
const FN_MEMORY_ADDR_WRITE: u8 = 6;
const FN_MEMORY_WRITE: u8 = 7;
const FN_MEMORY_WRITE_END: u8 = 8;
const FN_GET_CURRENT_DPI_INDEX: u8 = 11;
const FN_SET_CURRENT_DPI_INDEX: u8 = 12;

const MEMORY_CHUNK_LEN: usize = 16;

/// Onboard storage mode (`getMode`/`setMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardMode {
    Onboard,
    Host,
    Unknown(u8),
}

impl OnboardMode {
    pub fn from_byte(value: u8) -> Self {
        match value {
            0x01 => OnboardMode::Onboard,
            0x02 => OnboardMode::Host,
            other => OnboardMode::Unknown(other),
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            OnboardMode::Onboard => 0x01,
            OnboardMode::Host => 0x02,
            OnboardMode::Unknown(other) => other,
        }
    }
}

/// Decoded `getDesc()` reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfilesDesc {
    pub memory_model: u8,
    pub profile_format: u8,
    pub macro_format: u8,
    pub profile_count: u8,
    pub profile_count_oob: u8,
    /// Number of button slots stored in an onboard profile; can include non-physical bindings.
    pub button_count: u8,
    pub sector_count: u8,
    pub sector_size: u16,
    pub mechanical_layout: u8,
    pub various_info: u8,
}

impl ProfilesDesc {
    /// G-Shift hardware is advertised by `mechanical_layout` bits 0..2 == 2.
    pub fn has_g_shift(&self) -> bool {
        self.mechanical_layout & 0x03 == 0x02
    }

    /// DPI-shift hardware is advertised by `mechanical_layout` bits 2..4 == 2.
    pub fn has_dpi_shift(&self) -> bool {
        (self.mechanical_layout >> 2) & 0x03 == 0x02
    }

    /// `various_info` bits 0..3: 1 = corded, 2 = wireless, 4 = both.
    pub fn is_wireless(&self) -> bool {
        matches!(self.various_info & 0x07, 2 | 4)
    }

    /// `various_info` bits 0..3: 1 = corded, 2 = wireless, 4 = both.
    pub fn is_corded(&self) -> bool {
        matches!(self.various_info & 0x07, 1 | 4)
    }
}

/// Raw two-byte profile identifier returned by `getCurrentProfile()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentProfile {
    /// First byte: profile bank (0 = user profiles, 1 = read-only/ROM profiles).
    pub bank: u8,
    /// Second byte: profile number as reported by the device (1-based on tested hardware).
    pub number: u8,
}

/// Sector number of the onboard profile directory (never a profile payload).
pub const PROFILE_DIRECTORY_SECTOR: u16 = 0x0000;
/// Sector holding the read-only factory (ROM) profile directory.
pub const FACTORY_DIRECTORY_SECTOR: u16 = 0x0100;
/// `sector_id` value that terminates the profile directory.
pub const PROFILE_DIRECTORY_END: u16 = 0xFFFF;

/// One 4-byte directory entry from sector `0x0000`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileDirectoryEntry {
    pub sector_id: u16,
    pub enabled: bool,
}

/// Parses the directory in sector `0x0000`: 4-byte entries
/// `(sector_id: BE u16, enabled: u8, reserved: u8)` ending at `sector_id == 0xFFFF`
/// (which also covers an erased all-`0xFF` directory).
pub fn parse_profile_directory(data: &[u8]) -> Vec<ProfileDirectoryEntry> {
    let mut entries = Vec::new();
    for chunk in data.chunks_exact(4) {
        let sector_id = u16::from_be_bytes([chunk[0], chunk[1]]);
        if sector_id == PROFILE_DIRECTORY_END {
            break;
        }
        entries.push(ProfileDirectoryEntry {
            sector_id,
            enabled: chunk[2] != 0,
        });
    }
    entries
}

/// Handler namespace for feature 0x8100.
pub struct OnboardProfiles;

impl OnboardProfiles {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getDesc()`.
    pub fn get_desc<T: Transport>(client: &mut HidppClient<T>) -> Result<ProfilesDesc, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_DESC, &[0, 0, 0])?;
        let params = reply.params();
        require_params(params, 10, "OnboardProfiles.getDesc")?;
        Ok(ProfilesDesc {
            memory_model: params[0],
            profile_format: params[1],
            macro_format: params[2],
            profile_count: params[3],
            profile_count_oob: params[4],
            button_count: params[5],
            sector_count: params[6],
            sector_size: be_u16(params, 7)?,
            mechanical_layout: params[9],
            various_info: params.get(10).copied().unwrap_or(0),
        })
    }

    /// `getMode()`.
    pub fn get_mode<T: Transport>(client: &mut HidppClient<T>) -> Result<OnboardMode, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_MODE, &[0, 0, 0])?;
        let value = *reply.params().first().ok_or_else(|| {
            HidppError::InvalidData("OnboardProfiles.getMode reply is empty".into())
        })?;
        Ok(OnboardMode::from_byte(value))
    }

    /// `setMode(mode)`.
    pub fn set_mode<T: Transport>(
        client: &mut HidppClient<T>,
        mode: OnboardMode,
    ) -> Result<(), HidppError> {
        client.request_feature_short(FEATURE_ID, FN_SET_MODE, &[mode.as_byte(), 0, 0])?;
        Ok(())
    }

    /// `getCurrentProfile()`.
    pub fn get_current_profile<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<CurrentProfile, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_CURRENT_PROFILE, &[0, 0, 0])?;
        let params = reply.params();
        require_params(params, 2, "OnboardProfiles.getCurrentProfile")?;
        Ok(CurrentProfile {
            bank: params[0],
            number: params[1],
        })
    }

    /// `setCurrentProfile(bank, number)` – echoes the two bytes from `getCurrentProfile()`.
    pub fn set_current_profile<T: Transport>(
        client: &mut HidppClient<T>,
        profile: CurrentProfile,
    ) -> Result<(), HidppError> {
        client.request_feature_short(
            FEATURE_ID,
            FN_SET_CURRENT_PROFILE,
            &[profile.bank, profile.number],
        )?;
        Ok(())
    }

    /// `getCurrentDpiIndex()`.
    pub fn get_current_dpi_index<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<u8, HidppError> {
        let reply =
            client.request_feature_short(FEATURE_ID, FN_GET_CURRENT_DPI_INDEX, &[0, 0, 0])?;
        reply.params().first().copied().ok_or_else(|| {
            HidppError::InvalidData("OnboardProfiles.getCurrentDpiIndex reply is empty".into())
        })
    }

    /// `setCurrentDpiIndex(index)`; valid stages are 0..=4 (five onboard DPI stages, 0-based).
    pub fn set_current_dpi_index<T: Transport>(
        client: &mut HidppClient<T>,
        index: u8,
    ) -> Result<(), HidppError> {
        if index > 4 {
            return Err(HidppError::InvalidData(format!(
                "DPI stage index {index} is out of range"
            )));
        }
        client.request_feature_short(FEATURE_ID, FN_SET_CURRENT_DPI_INDEX, &[index, 0, 0])?;
        Ok(())
    }

    /// Reads the profile directory (sector `0x0000`) and returns the profile
    /// sector IDs it references. Sector `0x0000` is the directory itself and is
    /// never returned as a profile payload sector.
    ///
    /// An erased directory yields an empty vector; callers can fall back to
    /// sectors `0x0001..`.
    pub fn profile_sectors<T: Transport>(
        client: &mut HidppClient<T>,
        sector_size: u16,
    ) -> Result<Vec<u16>, HidppError> {
        let directory = Self::read_sector(client, PROFILE_DIRECTORY_SECTOR, sector_size)?;
        Ok(parse_profile_directory(&directory)
            .into_iter()
            .map(|entry| entry.sector_id)
            .filter(|sector| {
                *sector != PROFILE_DIRECTORY_SECTOR && *sector != PROFILE_DIRECTORY_END
            })
            .collect())
    }

    /// `memoryRead(sector, offset)` – reads one 16-byte block.
    ///
    /// Reading past `sector_size - 16` is rejected by the firmware, so the last
    /// block is re-read from `sector_size - 16` and the overlapping tail is kept.
    pub fn read_sector<T: Transport>(
        client: &mut HidppClient<T>,
        sector: u16,
        sector_size: u16,
    ) -> Result<Vec<u8>, HidppError> {
        let size = usize::from(sector_size);
        if size < MEMORY_CHUNK_LEN {
            return Err(HidppError::InvalidData(format!(
                "sector size {size} is smaller than one {MEMORY_CHUNK_LEN}-byte block"
            )));
        }
        let mut data = vec![0u8; size];
        let mut offset: u16 = 0;
        while offset < sector_size {
            let read_offset = if sector_size - offset < MEMORY_CHUNK_LEN as u16 {
                sector_size - MEMORY_CHUNK_LEN as u16
            } else {
                offset
            };
            let params = [
                (sector >> 8) as u8,
                sector as u8,
                (read_offset >> 8) as u8,
                read_offset as u8,
            ];
            let reply = client.request_feature_long(FEATURE_ID, FN_MEMORY_READ, &params)?;
            let block = reply.params();
            require_params(block, MEMORY_CHUNK_LEN, "OnboardProfiles.memoryRead")?;
            let start = usize::from(read_offset);
            data[start..start + MEMORY_CHUNK_LEN].copy_from_slice(&block[..MEMORY_CHUNK_LEN]);
            offset += MEMORY_CHUNK_LEN as u16;
        }
        Ok(data)
    }

    /// Writes a full sector: `memoryAddrWrite` → `memoryWrite` chunks → `memoryWriteEnd`.
    pub fn write_sector<T: Transport>(
        client: &mut HidppClient<T>,
        sector: u16,
        data: &[u8],
    ) -> Result<(), HidppError> {
        if data.is_empty() {
            return Err(HidppError::InvalidData(
                "cannot write an empty sector".into(),
            ));
        }
        let len = u16::try_from(data.len())
            .map_err(|_| HidppError::InvalidData("sector data exceeds 65535 bytes".into()))?;
        crate::diag::debug_line(
            "0x8100",
            &format!(
                "memoryWrite sector=0x{sector:04x} len={} first32={}",
                data.len(),
                crate::diag::hex(&data[..data.len().min(32)])
            ),
        );
        let start = [
            (sector >> 8) as u8,
            sector as u8,
            0x00,
            0x00,
            (len >> 8) as u8,
            len as u8,
        ];
        client.request_feature_long(FEATURE_ID, FN_MEMORY_ADDR_WRITE, &start)?;
        // The declared length must be the exact sector size; a 16-byte chunk
        // that starts inside the final partial block is padded with erased
        // flash (`0xFF`), never zeros, so bytes past the payload stay unset.
        for chunk in data.chunks(MEMORY_CHUNK_LEN) {
            let mut block = [0xFFu8; MEMORY_CHUNK_LEN];
            block[..chunk.len()].copy_from_slice(chunk);
            client.request_feature_long(FEATURE_ID, FN_MEMORY_WRITE, &block)?;
        }
        client.request_feature_short(FEATURE_ID, FN_MEMORY_WRITE_END, &[0, 0, 0])?;
        Ok(())
    }
}

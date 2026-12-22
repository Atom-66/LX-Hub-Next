//! Onboard profile sector codecs for formats 1 to 7.
//!
//! Formats 1-5 wrap the shared [`layout`] codec (lighting-slot count and
//! custom-animation handling differ). Formats 6 and 7 (newer LIGHTSPEED mice)
//! use the wide layout and are decoded read-only. [`encode_profile`] and
//! [`decode_profile`] dispatch on the format byte stored in the device
//! descriptor / `getDesc` reply.

pub mod buttons;
pub mod format1;
pub mod format2;
pub mod format3;
pub mod format4;
pub mod format5;
pub mod format6;
mod keys;
pub mod layout;
pub mod levels;
pub mod manage;

pub use layout::FormatSpec;

use lxhub_core::Profile;

use crate::error::HidppError;

/// `true` when LX-Hub can encode profiles for `format`.
pub fn supports_write(format: u8) -> bool {
    matches!(format, 1..=5)
}

/// Encodes `profile` using the codec for `format` (1 to 5).
pub fn encode_profile(
    format: u8,
    profile: &Profile,
    sector_size: u16,
) -> Result<Vec<u8>, HidppError> {
    match format {
        format1::FORMAT => format1::encode(profile, sector_size),
        format2::FORMAT => format2::encode(profile, sector_size),
        format3::FORMAT => format3::encode(profile, sector_size),
        format4::FORMAT => format4::encode(profile, sector_size),
        format5::FORMAT => format5::encode(profile, sector_size),
        format6::FORMAT_V6 | format6::FORMAT_V7 => format6::encode(profile, sector_size),
        other => Err(HidppError::InvalidData(format!(
            "unknown onboard profile format {other}"
        ))),
    }
}

/// Decodes and CRC-checks a profile sector using the codec for `format`.
pub fn decode_profile(format: u8, sector: &[u8]) -> Result<Profile, HidppError> {
    decode_profile_checked(format, sector, true)
}

/// Decodes a profile sector, optionally skipping the CRC check. Factory (ROM)
/// sectors on some models carry no CRC, so read-only fallbacks use
/// `require_crc = false`.
pub fn decode_profile_checked(
    format: u8,
    sector: &[u8],
    require_crc: bool,
) -> Result<Profile, HidppError> {
    match format {
        format1::FORMAT => format1::decode_checked(sector, require_crc),
        format2::FORMAT => layout::decode_sector_checked(sector, &format2::SPEC, require_crc),
        format3::FORMAT => layout::decode_sector_checked(sector, &format3::SPEC, require_crc),
        format4::FORMAT => layout::decode_sector_checked(sector, &format4::SPEC, require_crc),
        format5::FORMAT => format5::decode_checked(sector, require_crc),
        format6::FORMAT_V6 | format6::FORMAT_V7 => format6::decode_checked(sector, require_crc),
        other => Err(HidppError::InvalidData(format!(
            "unknown onboard profile format {other}"
        ))),
    }
}

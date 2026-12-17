//! Onboard profile sector codecs for formats 2, 3, and 4.
//!
//! Each format module wraps the shared [`layout`] codec with its lighting-slot
//! count and custom-animation handling. [`encode_profile`] and
//! [`decode_profile`] dispatch on the format byte stored in the device
//! descriptor / `getDesc` reply.

pub mod buttons;
pub mod format2;
pub mod format3;
pub mod format4;
mod keys;
pub mod layout;
pub mod levels;
pub mod manage;

pub use layout::FormatSpec;

use lxhub_core::Profile;

use crate::error::HidppError;

/// Encodes `profile` using the codec for `format` (2, 3, or 4).
pub fn encode_profile(
    format: u8,
    profile: &Profile,
    sector_size: u16,
) -> Result<Vec<u8>, HidppError> {
    match format {
        format2::FORMAT => format2::encode(profile, sector_size),
        format3::FORMAT => format3::encode(profile, sector_size),
        format4::FORMAT => format4::encode(profile, sector_size),
        other => Err(HidppError::InvalidData(format!(
            "unknown onboard profile format {other}"
        ))),
    }
}

/// Decodes and CRC-checks a profile sector using the codec for `format`.
pub fn decode_profile(format: u8, sector: &[u8]) -> Result<Profile, HidppError> {
    match format {
        format2::FORMAT => format2::decode(sector),
        format3::FORMAT => format3::decode(sector),
        format4::FORMAT => format4::decode(sector),
        other => Err(HidppError::InvalidData(format!(
            "unknown onboard profile format {other}"
        ))),
    }
}

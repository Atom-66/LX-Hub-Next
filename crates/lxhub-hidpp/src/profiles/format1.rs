//! Onboard profile format 1 (G502 Proteus Core family).
//!
//! Shares the layout of formats 2-5 with two 11-byte lighting slots and
//! 256-byte sectors.

use lxhub_core::Profile;

use crate::error::HidppError;
use crate::profiles::layout::{self, FormatSpec};

pub const FORMAT: u8 = 1;

/// Format 1 parameters: two lighting slots, no custom animation index.
pub const SPEC: FormatSpec = FormatSpec {
    format: FORMAT,
    led_slots: 2,
    disable_custom_animation_offset: None,
};

/// Encodes `profile` into a `sector_size`-byte sector with trailing CRC-16.
pub fn encode(profile: &Profile, sector_size: u16) -> Result<Vec<u8>, HidppError> {
    layout::encode_sector(profile, &SPEC, sector_size)
}

/// Decodes and CRC-checks a format 1 profile sector.
pub fn decode(sector: &[u8]) -> Result<Profile, HidppError> {
    layout::decode_sector(sector, &SPEC)
}

/// Decodes a format 1 profile sector, optionally skipping the CRC check.
pub fn decode_checked(sector: &[u8], require_crc: bool) -> Result<Profile, HidppError> {
    layout::decode_sector_checked(sector, &SPEC, require_crc)
}

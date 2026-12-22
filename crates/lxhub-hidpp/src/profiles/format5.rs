//! Onboard profile format 5 (G502 X PLUS family).
//!
//! Shares the format 4 sector layout: four 11-byte lighting slots (two RGB
//! zones with primary/alternate blocks) and the custom animation index at
//! offset 252, which is cleared so stored lighting effects are not overridden.

use lxhub_core::Profile;

use crate::error::HidppError;
use crate::profiles::layout::{self, FormatSpec};

pub const FORMAT: u8 = 5;

/// Format 5 parameters: four lighting slots, custom animation index cleared.
pub const SPEC: FormatSpec = FormatSpec {
    format: FORMAT,
    led_slots: 4,
    disable_custom_animation_offset: Some(252),
};

/// Encodes `profile` into a `sector_size`-byte sector with trailing CRC-16.
pub fn encode(profile: &Profile, sector_size: u16) -> Result<Vec<u8>, HidppError> {
    layout::encode_sector(profile, &SPEC, sector_size)
}

/// Decodes and CRC-checks a format 5 profile sector.
pub fn decode(sector: &[u8]) -> Result<Profile, HidppError> {
    layout::decode_sector(sector, &SPEC)
}

/// Decodes a format 5 profile sector, optionally skipping the CRC check.
pub fn decode_checked(sector: &[u8], require_crc: bool) -> Result<Profile, HidppError> {
    layout::decode_sector_checked(sector, &SPEC, require_crc)
}

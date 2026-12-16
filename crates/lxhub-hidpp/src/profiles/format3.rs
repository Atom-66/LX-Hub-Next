//! Onboard profile format 3 (G502 X LIGHTSPEED family).
//!
//! Four 11-byte lighting slots (primary + alternate for two zones) with the
//! custom animation byte left erased (`0xFF`). See [`crate::profiles::layout`].

use lxhub_core::Profile;

use crate::error::HidppError;
use crate::profiles::layout::{self, FormatSpec};

pub const FORMAT: u8 = 3;

/// Format 3 parameters: four lighting slots, UTF-16LE name, custom animation
/// index left untouched.
pub const SPEC: FormatSpec = FormatSpec {
    format: FORMAT,
    led_slots: 4,
    disable_custom_animation_offset: None,
};

/// Encodes `profile` into a `sector_size`-byte sector with trailing CRC-16.
pub fn encode(profile: &Profile, sector_size: u16) -> Result<Vec<u8>, HidppError> {
    layout::encode_sector(profile, &SPEC, sector_size)
}

/// Decodes and CRC-checks a format 3 profile sector.
pub fn decode(sector: &[u8]) -> Result<Profile, HidppError> {
    layout::decode_sector(sector, &SPEC)
}

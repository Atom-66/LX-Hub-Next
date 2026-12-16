//! Onboard profile format 4 (G502 X / G502 X PLUS family).
//!
//! Same sector layout as format 3 with four lighting slots, and the custom
//! animation index at offset 252 is explicitly cleared so onboard custom
//! animations cannot override the stored lighting effect.

use lxhub_core::Profile;

use crate::error::HidppError;
use crate::profiles::layout::{self, FormatSpec};

pub const FORMAT: u8 = 4;

/// Format 4 parameters: four lighting slots, UTF-16LE name, custom animation
/// index cleared at byte 252.
pub const SPEC: FormatSpec = FormatSpec {
    format: FORMAT,
    led_slots: 4,
    disable_custom_animation_offset: Some(252),
};

/// Encodes `profile` into a `sector_size`-byte sector with trailing CRC-16.
pub fn encode(profile: &Profile, sector_size: u16) -> Result<Vec<u8>, HidppError> {
    layout::encode_sector(profile, &SPEC, sector_size)
}

/// Decodes and CRC-checks a format 4 profile sector.
pub fn decode(sector: &[u8]) -> Result<Profile, HidppError> {
    layout::decode_sector(sector, &SPEC)
}

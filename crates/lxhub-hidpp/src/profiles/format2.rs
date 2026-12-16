//! Onboard profile format 2 (G502 HERO / LIGHTSPEED / Proteus Spectrum family).
//!
//! Two 11-byte lighting slots (primary + alternate) and no custom animation
//! index. See [`crate::profiles::layout`] for the shared sector layout.

use lxhub_core::Profile;

use crate::error::HidppError;
use crate::profiles::layout::{self, FormatSpec};

pub const FORMAT: u8 = 2;

/// Format 2 parameters: two lighting slots, ASCII-compatible UTF-16LE name,
/// no custom animation index.
pub const SPEC: FormatSpec = FormatSpec {
    format: FORMAT,
    led_slots: 2,
    disable_custom_animation_offset: None,
};

/// Encodes `profile` into a `sector_size`-byte sector with trailing CRC-16.
pub fn encode(profile: &Profile, sector_size: u16) -> Result<Vec<u8>, HidppError> {
    layout::encode_sector(profile, &SPEC, sector_size)
}

/// Decodes and CRC-checks a format 2 profile sector.
pub fn decode(sector: &[u8]) -> Result<Profile, HidppError> {
    layout::decode_sector(sector, &SPEC)
}

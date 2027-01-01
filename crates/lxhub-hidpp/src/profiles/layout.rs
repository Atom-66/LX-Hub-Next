//! Shared onboard-profile sector layout for formats 2, 3, and 4.
//!
//! Offsets within a profile sector:
//! - 0: polling interval in ms (1/2/4/8)
//! - 1: active DPI stage index; 2: DPI shift index
//! - 3..13: five DPI stages, 16-bit little-endian each
//! - 13..16: profile indicator RGB color
//! - 16: power mode; 17: angle snapping
//! - 18..20: write count (little-endian)
//! - 20..28: reserved
//! - 28..30: power-save timeout; 30..32: power-off timeout (little-endian)
//! - 32..96: 16 button bindings (4 bytes each)
//! - 96..160: 16 alternate (G-Shift) button bindings
//! - 160..208: profile name, UTF-16LE, up to 24 code units
//! - 208..252: four 11-byte lighting effect slots (formats 3/4 use all four)
//! - 252: custom animation index (format 4 clears it)
//! - last two bytes of the sector: CRC-16/CCITT-FALSE, big-endian
//!
//! Bytes not written are left as `0xFF` (erased flash), matching how the
//! device stores unused slots.

use lxhub_core::{ButtonAssignment, DpiLevel, LightingConfig, LightingEffect, Profile, RgbColor};

use crate::crc16::{crc16_ccitt_false, verify_crc16};
use crate::error::HidppError;
use crate::features::report_rate::{interval_ms_to_rate, rate_to_interval_ms};
use crate::led::{LED_ENCODED_LEN, decode_effect, encode_effect};
use crate::profiles::buttons::{action_from_bytes, action_to_bytes_at};

pub const MAX_DPI_STAGES: usize = 5;
pub const BUTTON_SLOTS: usize = 16;
pub const NAME_BYTES: usize = 48;
pub const MAX_LED_SLOTS: usize = 4;
pub const MIN_SECTOR_SIZE: u16 = 254;

const REPORT_RATE_OFFSET: usize = 0;
const ACTIVE_DPI_OFFSET: usize = 1;
const SHIFT_DPI_OFFSET: usize = 2;
const DPI_OFFSET: usize = 3;
const COLOR_OFFSET: usize = 13;
const POWER_MODE_OFFSET: usize = 16;
const ANGLE_SNAP_OFFSET: usize = 17;
const WRITE_COUNT_OFFSET: usize = 18;
const BUTTONS_OFFSET: usize = 32;
const GSHIFT_BUTTONS_OFFSET: usize = 96;
const NAME_OFFSET: usize = 160;
const LED_OFFSET: usize = 208;

/// Format-specific knobs for the shared sector layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatSpec {
    pub format: u8,
    /// Number of 11-byte lighting slots used (2 for format 2, 4 for formats 3/4).
    pub led_slots: usize,
    /// When set, this byte offset inside the sector is cleared to 0 so onboard
    /// custom animations cannot override the stored lighting effect.
    pub disable_custom_animation_offset: Option<usize>,
}

/// Encodes a domain profile into a full onboard sector including the trailing CRC-16.
pub fn encode_sector(
    profile: &Profile,
    spec: &FormatSpec,
    sector_size: u16,
) -> Result<Vec<u8>, HidppError> {
    let size = usize::from(sector_size);
    if sector_size < MIN_SECTOR_SIZE {
        return Err(HidppError::InvalidData(format!(
            "sector size {size} is too small (minimum {MIN_SECTOR_SIZE})"
        )));
    }
    if spec.led_slots == 0 || spec.led_slots > MAX_LED_SLOTS {
        return Err(HidppError::InvalidData(format!(
            "format {} declares {} lighting slots",
            spec.format, spec.led_slots
        )));
    }
    if LED_OFFSET + spec.led_slots * LED_ENCODED_LEN > size - 2 {
        return Err(HidppError::InvalidData(format!(
            "sector size {size} cannot hold {} lighting slots",
            spec.led_slots
        )));
    }
    if profile.dpi_levels.len() > MAX_DPI_STAGES {
        return Err(HidppError::InvalidData(format!(
            "profile has {} DPI stages, maximum is {MAX_DPI_STAGES}",
            profile.dpi_levels.len()
        )));
    }

    let mut sector = vec![0xFFu8; size];

    let interval = rate_to_interval_ms(profile.polling_rate).ok_or_else(|| {
        HidppError::InvalidData(format!(
            "polling rate {} Hz cannot be stored in an onboard profile",
            profile.polling_rate.as_hz()
        ))
    })?;
    sector[REPORT_RATE_OFFSET] = interval;

    let last = profile.dpi_levels.len().saturating_sub(1);
    let fallback = usize::from(profile.active_dpi).min(last);
    let active = if profile.dpi_levels.is_empty() {
        0
    } else {
        profile
            .dpi_levels
            .iter()
            .position(|level| level.is_default)
            .unwrap_or(fallback)
    };
    let sniper = if profile.dpi_levels.is_empty() {
        0
    } else {
        profile
            .dpi_levels
            .iter()
            .position(|level| level.is_sniper)
            .unwrap_or(active)
    };
    sector[ACTIVE_DPI_OFFSET] = active as u8;
    sector[SHIFT_DPI_OFFSET] = sniper as u8;
    sector[DPI_OFFSET..DPI_OFFSET + MAX_DPI_STAGES * 2].fill(0);
    for (i, level) in profile.dpi_levels.iter().enumerate() {
        let bytes = level.x.to_le_bytes();
        sector[DPI_OFFSET + i * 2] = bytes[0];
        sector[DPI_OFFSET + i * 2 + 1] = bytes[1];
    }

    let indicator = match &profile.lighting.effect {
        LightingEffect::Static(color) | LightingEffect::Breathing { color, .. } => *color,
        _ => RgbColor::BLACK,
    };
    sector[COLOR_OFFSET] = indicator.r;
    sector[COLOR_OFFSET + 1] = indicator.g;
    sector[COLOR_OFFSET + 2] = indicator.b;
    sector[POWER_MODE_OFFSET] = 0;
    sector[ANGLE_SNAP_OFFSET] = 0;
    sector[WRITE_COUNT_OFFSET..WRITE_COUNT_OFFSET + 2].copy_from_slice(&0u16.to_le_bytes());

    encode_buttons(&mut sector, BUTTONS_OFFSET, &profile.buttons, 0)?;
    encode_buttons(&mut sector, GSHIFT_BUTTONS_OFFSET, &profile.gshift_buttons, 1)?;

    let name = encode_name(&profile.name);
    sector[NAME_OFFSET..NAME_OFFSET + NAME_BYTES].copy_from_slice(&name);

    let led = encode_effect(&profile.lighting.effect);
    sector[LED_OFFSET..LED_OFFSET + LED_ENCODED_LEN].copy_from_slice(&led);

    if let Some(offset) = spec.disable_custom_animation_offset
        && offset < size - 2
    {
        sector[offset] = 0x00;
    }

    let crc = crc16_ccitt_false(&sector[..size - 2]);
    sector[size - 2..].copy_from_slice(&crc.to_be_bytes());
    Ok(sector)
}

/// Decodes and CRC-checks an onboard profile sector.
///
/// The returned [`Profile`] has `index` set to 0 because the onboard sector
/// itself does not store a slot index; callers know the sector they read.
pub fn decode_sector(sector: &[u8], spec: &FormatSpec) -> Result<Profile, HidppError> {
    decode_sector_checked(sector, spec, true)
}

/// Decodes an onboard profile sector, optionally skipping CRC verification.
///
/// Factory (ROM) profile sectors on some models (for example the G502 X family)
/// carry `0000` or `FFFF` instead of a CRC, so read-only factory profiles must be
/// decoded without the CRC check. User flash sectors always require it.
pub fn decode_sector_checked(
    sector: &[u8],
    spec: &FormatSpec,
    require_crc: bool,
) -> Result<Profile, HidppError> {
    if sector.len() < usize::from(MIN_SECTOR_SIZE) {
        return Err(HidppError::InvalidData(format!(
            "profile sector has {} bytes, minimum is {MIN_SECTOR_SIZE}",
            sector.len()
        )));
    }
    if spec.led_slots == 0 || spec.led_slots > MAX_LED_SLOTS {
        return Err(HidppError::InvalidData(format!(
            "format {} declares {} lighting slots",
            spec.format, spec.led_slots
        )));
    }
    if LED_OFFSET + spec.led_slots * LED_ENCODED_LEN > sector.len() - 2 {
        return Err(HidppError::InvalidData(format!(
            "format {} layout does not fit a {}-byte sector",
            spec.format,
            sector.len()
        )));
    }
    if require_crc {
        verify_crc16(sector)?;
    }

    let interval = sector[REPORT_RATE_OFFSET];
    let polling_rate = interval_ms_to_rate(interval).ok_or_else(|| {
        HidppError::InvalidData(format!(
            "unsupported polling interval {interval} ms in profile"
        ))
    })?;

    let mut dpi_levels = Vec::with_capacity(MAX_DPI_STAGES);
    for i in 0..MAX_DPI_STAGES {
        let lo = sector[DPI_OFFSET + i * 2];
        let hi = sector[DPI_OFFSET + i * 2 + 1];
        let value = u16::from_le_bytes([lo, hi]);
        if value != 0 {
            dpi_levels.push(DpiLevel::uniform(value));
        }
    }
    if dpi_levels.is_empty() {
        dpi_levels.push(DpiLevel::default());
    }

    let active_dpi = usize::from(sector[ACTIVE_DPI_OFFSET]).min(dpi_levels.len() - 1) as u8;
    let sniper_dpi = usize::from(sector[SHIFT_DPI_OFFSET]).min(dpi_levels.len() - 1);
    for (index, level) in dpi_levels.iter_mut().enumerate() {
        level.is_default = index == usize::from(active_dpi);
        level.is_sniper = index == sniper_dpi;
    }

    let buttons = decode_buttons(sector, BUTTONS_OFFSET);
    let gshift_buttons = decode_buttons(sector, GSHIFT_BUTTONS_OFFSET);

    let name = decode_name(&sector[NAME_OFFSET..NAME_OFFSET + NAME_BYTES]);
    let effect = decode_effect(&sector[LED_OFFSET..LED_OFFSET + LED_ENCODED_LEN])
        .unwrap_or(LightingEffect::Off);

    Ok(Profile {
        index: 0,
        name,
        dpi_levels,
        active_dpi,
        polling_rate,
        buttons,
        gshift_buttons,
        lighting: LightingConfig {
            brightness: 100,
            effect,
        },
    })
}

fn encode_buttons(
    sector: &mut [u8],
    base: usize,
    assignments: &[ButtonAssignment],
    layer: u8,
) -> Result<(), HidppError> {
    for assignment in assignments {
        let slot = usize::from(assignment.button);
        if slot == 0 || slot > BUTTON_SLOTS {
            return Err(HidppError::InvalidData(format!(
                "button {} is out of range 1..={BUTTON_SLOTS}",
                assignment.button
            )));
        }
        let offset = base + (slot - 1) * 4;
        sector[offset..offset + 4].copy_from_slice(&action_to_bytes_at(
            &assignment.action,
            assignment.button,
            layer,
        ));
    }
    Ok(())
}

fn decode_buttons(sector: &[u8], base: usize) -> Vec<ButtonAssignment> {
    let mut assignments = Vec::new();
    for slot in 0..BUTTON_SLOTS {
        let offset = base + slot * 4;
        let raw = [
            sector[offset],
            sector[offset + 1],
            sector[offset + 2],
            sector[offset + 3],
        ];
        if let Some(action) = action_from_bytes(raw) {
            assignments.push(ButtonAssignment::new(slot as u8 + 1, action));
        }
    }
    assignments
}

fn encode_name(name: &str) -> [u8; NAME_BYTES] {
    let mut out = [0xFFu8; NAME_BYTES];
    if name.is_empty() {
        return out;
    }
    out.fill(0);
    for (i, unit) in name.encode_utf16().take(NAME_BYTES / 2).enumerate() {
        let bytes = unit.to_le_bytes();
        out[i * 2] = bytes[0];
        out[i * 2 + 1] = bytes[1];
    }
    out
}

pub(crate) fn decode_name(raw: &[u8]) -> String {
    if raw.iter().all(|&byte| byte == 0xFF) {
        return String::new();
    }
    let mut units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    while matches!(units.last(), Some(0) | Some(0xFFFF)) {
        units.pop();
    }
    String::from_utf16_lossy(&units)
}

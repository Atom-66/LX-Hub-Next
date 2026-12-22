//! Read-only onboard profile decoding for the "wide" formats 6 and 7 used by
//! newer LIGHTSPEED mice (for example the G PRO X SUPERLIGHT 2).
//!
//! Format 7 layout (255-byte sectors, shared with format 6 where the bunny-hop
//! byte at offset 37 is unused):
//! - 0: polling rate number through the receiver, 1: with the cable
//! - 2: default DPI stage index, 3: DPI shift stage index
//! - 4..29: five DPI stages of 5 bytes (X u16le, Y u16le, lift-off byte)
//! - 48..112: 16 button bindings (4 bytes each)
//! - 112..160: 12 G-Shift (second layer) bindings
//! - 160..208: profile name, UTF-16LE
//! - last two bytes: CRC-16/CCITT-FALSE, big-endian
//!
//! These formats are only decoded. Writing them requires a device-verified
//! encoder, so LX-Hub-Next refuses to write them rather than risk corrupting the
//! device's onboard memory.

use lxhub_core::{
    ButtonAssignment, DpiLevel, LightingConfig, LightingEffect, PollingRate, Profile,
};

use crate::crc16::verify_crc16;
use crate::error::HidppError;
use crate::profiles::buttons::action_from_bytes;
use crate::profiles::layout::decode_name;

pub const FORMAT_V6: u8 = 6;
pub const FORMAT_V7: u8 = 7;

const RATE_OFFSET: usize = 0;
const ACTIVE_DPI_OFFSET: usize = 2;
const SHIFT_DPI_OFFSET: usize = 3;
const DPI_OFFSET: usize = 4;
const DPI_STAGE_LEN: usize = 5;
const MAX_DPI_STAGES: usize = 5;
const BUTTONS_OFFSET: usize = 48;
const BUTTON_SLOTS: usize = 16;
const GSHIFT_OFFSET: usize = 112;
const GSHIFT_SLOTS: usize = 12;
const NAME_OFFSET: usize = 160;
const NAME_BYTES: usize = 48;
const MIN_SECTOR_LEN: usize = NAME_OFFSET + NAME_BYTES + 2;

fn rate_from_number(number: u8) -> PollingRate {
    // Codes 0..=6 map to 125, 250, 500, 1000, 2000, 4000 and 8000 Hz; anything
    // above the modelled 2000 Hz reports as the fastest modelled rate.
    match number {
        0 => PollingRate::Hz125,
        1 => PollingRate::Hz250,
        2 => PollingRate::Hz500,
        3 => PollingRate::Hz1000,
        _ => PollingRate::Hz2000,
    }
}

fn decode_buttons(sector: &[u8], base: usize, slots: usize) -> Vec<ButtonAssignment> {
    let mut assignments = Vec::new();
    for slot in 0..slots {
        let offset = base + slot * 4;
        let Some(raw) = sector.get(offset..offset + 4) else {
            break;
        };
        if let Some(action) = action_from_bytes([raw[0], raw[1], raw[2], raw[3]]) {
            assignments.push(ButtonAssignment::new(slot as u8 + 1, action));
        }
    }
    assignments
}

/// Decodes a format 6/7 profile sector, optionally skipping the CRC check.
pub fn decode_checked(sector: &[u8], require_crc: bool) -> Result<Profile, HidppError> {
    if sector.len() < MIN_SECTOR_LEN {
        return Err(HidppError::InvalidData(format!(
            "wide profile sector has {} bytes, minimum is {MIN_SECTOR_LEN}",
            sector.len()
        )));
    }
    if require_crc {
        verify_crc16(sector)?;
    }

    let polling_rate = rate_from_number(sector[RATE_OFFSET]);
    let mut dpi_levels = Vec::with_capacity(MAX_DPI_STAGES);
    for stage in 0..MAX_DPI_STAGES {
        let at = DPI_OFFSET + stage * DPI_STAGE_LEN;
        let x = u16::from_le_bytes([sector[at], sector[at + 1]]);
        let y = u16::from_le_bytes([sector[at + 2], sector[at + 3]]);
        if x == 0 || x == 0xFFFF {
            break;
        }
        dpi_levels.push(DpiLevel {
            x,
            y: if y == 0 { x } else { y },
            is_default: false,
            is_sniper: false,
        });
    }
    if dpi_levels.is_empty() {
        dpi_levels.push(DpiLevel::default());
    }
    let active_dpi = usize::from(sector[ACTIVE_DPI_OFFSET]).min(dpi_levels.len() - 1) as u8;
    let sniper = usize::from(sector[SHIFT_DPI_OFFSET]).min(dpi_levels.len() - 1);
    for (index, level) in dpi_levels.iter_mut().enumerate() {
        level.is_default = index == usize::from(active_dpi);
        level.is_sniper = index == sniper;
    }

    let buttons = decode_buttons(sector, BUTTONS_OFFSET, BUTTON_SLOTS);
    let gshift_buttons = decode_buttons(sector, GSHIFT_OFFSET, GSHIFT_SLOTS);
    let name = decode_name(&sector[NAME_OFFSET..NAME_OFFSET + NAME_BYTES]);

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
            effect: LightingEffect::Off,
        },
    })
}

/// Decodes and CRC-checks a format 6/7 profile sector.
pub fn decode(sector: &[u8]) -> Result<Profile, HidppError> {
    decode_checked(sector, true)
}

/// Formats 6 and 7 are read-only in LX-Hub-Next.
pub fn encode(_profile: &Profile, _sector_size: u16) -> Result<Vec<u8>, HidppError> {
    Err(HidppError::InvalidData(
        "onboard profile format 6/7 is read-only in LX-Hub-Next".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc16::append_crc16;

    fn sector_with(stage_dpi: u16, buttons: [[u8; 4]; 16]) -> Vec<u8> {
        let mut sector = vec![0xFFu8; 255];
        sector[0] = 3;
        sector[1] = 3;
        sector[2] = 1;
        sector[3] = 0;
        for index in 0..5 {
            let at = DPI_OFFSET + index * DPI_STAGE_LEN;
            let dpi = if index == 0 {
                800
            } else if index == 1 {
                stage_dpi
            } else {
                0
            };
            sector[at..at + 2].copy_from_slice(&dpi.to_le_bytes());
            sector[at + 2..at + 4].copy_from_slice(&dpi.to_le_bytes());
            sector[at + 4] = 1;
        }
        for (index, raw) in buttons.iter().enumerate() {
            let at = BUTTONS_OFFSET + index * 4;
            sector[at..at + 4].copy_from_slice(raw);
        }
        for slot in 0..12 {
            let at = GSHIFT_OFFSET + slot * 4;
            sector[at..at + 4].copy_from_slice(&[0xFF; 4]);
        }
        sector[NAME_OFFSET..NAME_OFFSET + NAME_BYTES].fill(0xFF);
        let mut out = sector[..253].to_vec();
        append_crc16(&mut out);
        out
    }

    #[test]
    fn decodes_format7_buttons_dpi_and_shifts() {
        let mut buttons = [[0xFFu8; 4]; 16];
        buttons[0] = [0x80, 0x01, 0x00, 0x01];
        buttons[1] = [0x80, 0x01, 0x00, 0x02];
        buttons[2] = [0x80, 0x01, 0x00, 0x04];
        buttons[3] = [0x80, 0x01, 0x00, 0x08];
        buttons[4] = [0x80, 0x01, 0x00, 0x10];
        let sector = sector_with(1600, buttons);
        let profile = decode(&sector).unwrap();
        assert_eq!(profile.dpi_levels.len(), 2);
        assert_eq!(profile.dpi_levels[1].x, 1600);
        assert_eq!(profile.active_dpi, 1);
        assert_eq!(profile.buttons.len(), 5);
        assert_eq!(profile.buttons[4].button, 5);
        assert_eq!(profile.polling_rate, PollingRate::Hz1000);
        assert!(matches!(
            encode(&profile, 255),
            Err(HidppError::InvalidData(_))
        ));
    }
}

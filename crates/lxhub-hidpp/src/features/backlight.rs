//! HID++ 2.0 feature 0x1982 – Backlight2 (keyboard backlight).
//!
//! Replaces the invalid `0x8070` functions 4/5 previously used for keyboard
//! brightness (those are `getNvConfig`/`setNvConfig`). Wire layout follows
//! OpenLogi's typed `BacklightFeature` (MIT/Apache-2.0, Copyright 2026
//! AprilNEA): all multi-byte fields are little-endian.
//!
//! - 0 `getBacklightConfig()` -> long reply: byte 0 enabled, bytes 1..3 options
//!   (low byte carries enabled flags and the 2-bit mode at bits 3..=4, high byte
//!   reports supported capabilities), bytes 3..5 effect list, byte 5 current
//!   level, bytes 6..8 / 8..10 / 10..12 / 12..14 fade-out durations (5 s units).
//! - 1 `setBacklightConfig(config)` -> long request writing the same layout;
//!   effect byte `0xFF` leaves the current effect unchanged.
//! - 2 `getBacklightInfo()` -> long reply: byte 0 level count, byte 1 current
//!   level, byte 2 status, byte 3 effect, bytes 4..12 out-of-box durations.
//! - 3 `setBacklightEffect(effect)`.
//!
//! Version 3 is required to read/write the manual level.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::framing::ReportId;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x1982;
/// First feature version exposing the manual level and fade durations.
pub const MIN_VERSION: u8 = 3;

const FN_GET_CONFIG: u8 = 0;
const FN_SET_CONFIG: u8 = 1;
const FN_GET_INFO: u8 = 2;
const FN_SET_EFFECT: u8 = 3;

const EFFECT_UNCHANGED: u8 = 0xFF;
const MODE_SHIFT: u8 = 3;
const MODE_MASK: u16 = 0b11 << MODE_SHIFT;

/// Option flags: low bits enabled, high bits supported.
pub const OPT_WOW: u16 = 1 << 0;
pub const OPT_CROWN: u16 = 1 << 1;
pub const OPT_PWR_SAVE: u16 = 1 << 2;
pub const OPT_WOW_SUPPORTED: u16 = 1 << 8;
pub const OPT_CROWN_SUPPORTED: u16 = 1 << 9;
pub const OPT_PWR_SAVE_SUPPORTED: u16 = 1 << 10;
pub const OPT_AUTO_MODE_SUPPORTED: u16 = 1 << 11;
pub const OPT_TEMP_MANUAL_SUPPORTED: u16 = 1 << 12;
pub const OPT_PERM_MANUAL_SUPPORTED: u16 = 1 << 13;

/// Backlight mode (bits 3..=4 of the options field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BacklightMode {
    None = 0,
    Automatic = 1,
    TemporaryManual = 2,
    PermanentManual = 3,
}

impl BacklightMode {
    pub fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Automatic,
            2 => Self::TemporaryManual,
            3 => Self::PermanentManual,
            _ => Self::None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Backlight configuration (`getBacklightConfig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BacklightConfig {
    pub enabled: bool,
    /// Raw options word; the mode bits are preserved for round-tripping.
    pub options: u16,
    pub mode: BacklightMode,
    pub effect_list: u16,
    pub current_level: u8,
    pub duration_hands_out: u16,
    pub duration_hands_in: u16,
    pub duration_powered: u16,
    pub duration_not_powered: u16,
}

impl BacklightConfig {
    pub fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 14, "Backlight.getConfig")?;
        let raw_options = u16::from_le_bytes([payload[1], payload[2]]);
        Ok(Self {
            enabled: payload[0] & 1 != 0,
            options: raw_options & !MODE_MASK,
            mode: BacklightMode::from_u8(((raw_options & MODE_MASK) >> MODE_SHIFT) as u8),
            effect_list: u16::from_le_bytes([payload[3], payload[4]]),
            current_level: payload[5],
            duration_hands_out: u16::from_le_bytes([payload[6], payload[7]]),
            duration_hands_in: u16::from_le_bytes([payload[8], payload[9]]),
            duration_powered: u16::from_le_bytes([payload[10], payload[11]]),
            duration_not_powered: u16::from_le_bytes([payload[12], payload[13]]),
        })
    }

    /// Whether the device reports support for software-selected manual level.
    pub fn supports_manual_level(&self) -> bool {
        self.options & OPT_PERM_MANUAL_SUPPORTED != 0
    }

    /// Builds the 16-byte `setBacklightConfig` request, preserving option bits
    /// (including unmodelled bits 5..=7) read from the device.
    pub fn to_payload(&self) -> [u8; 16] {
        let options_low = (self.options & !MODE_MASK) as u8;
        let options_byte = options_low | (self.mode.as_u8() << MODE_SHIFT);
        let [out_lo, out_hi] = self.duration_hands_out.to_le_bytes();
        let [in_lo, in_hi] = self.duration_hands_in.to_le_bytes();
        let [pwr_lo, pwr_hi] = self.duration_powered.to_le_bytes();
        let [np_lo, np_hi] = self.duration_not_powered.to_le_bytes();
        let mut args = [0u8; 16];
        args[..12].copy_from_slice(&[
            u8::from(self.enabled),
            options_byte,
            EFFECT_UNCHANGED,
            self.current_level,
            out_lo,
            out_hi,
            in_lo,
            in_hi,
            pwr_lo,
            pwr_hi,
            np_lo,
            np_hi,
        ]);
        args
    }
}

/// Backlight information (`getBacklightInfo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BacklightInfo {
    pub nb_levels: u8,
    pub current_level: u8,
    pub status: u8,
    pub effect: u8,
}

/// Handler namespace for feature 0x1982.
pub struct Backlight;

impl Backlight {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    pub fn supports<T: Transport>(client: &HidppClient<T>) -> bool {
        client.features().version(FEATURE_ID) >= MIN_VERSION
    }

    /// `getBacklightConfig()`; the reply must be long.
    pub fn get_config<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BacklightConfig, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CONFIG, &[0, 0, 0])?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "Backlight.getConfig reply was short".into(),
            ));
        }
        BacklightConfig::from_payload(reply.params())
    }

    /// `setBacklightConfig(config)` – writes non-volatile backlight settings.
    pub fn set_config<T: Transport>(
        client: &mut HidppClient<T>,
        config: &BacklightConfig,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_CONFIG, &config.to_payload())?;
        Ok(())
    }

    /// `getBacklightInfo()`; the reply must be long.
    pub fn get_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BacklightInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_INFO, &[0, 0, 0])?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "Backlight.getInfo reply was short".into(),
            ));
        }
        let payload = reply.params();
        require_params(payload, 4, "Backlight.getInfo")?;
        Ok(BacklightInfo {
            nb_levels: payload[0],
            current_level: payload[1],
            status: payload[2],
            effect: payload[3],
        })
    }

    /// `setBacklightEffect(effect)` – applies a predefined effect in RAM only.
    pub fn set_effect<T: Transport>(
        client: &mut HidppClient<T>,
        effect: u8,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_EFFECT, &[effect, 0, 0])?;
        Ok(())
    }
}

/// Converts a 0..=100 percentage to a backlight level in `0..=max_level`.
pub fn percentage_to_level(percent: u8, nb_levels: u8) -> u8 {
    if nb_levels <= 1 {
        return 0;
    }
    let max_level = nb_levels - 1;
    let scaled = (u16::from(percent.min(100)) * u16::from(max_level) + 50) / 100;
    (scaled as u8).min(max_level)
}

/// Converts a backlight level in `0..=max_level` to a 0..=100 percentage.
pub fn level_to_percentage(level: u8, nb_levels: u8) -> u8 {
    if nb_levels <= 1 {
        return 0;
    }
    let max_level = nb_levels - 1;
    ((u16::from(level.min(max_level)) * 100 + u16::from(max_level) / 2) / u16::from(max_level))
        as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert_version(FEATURE_ID, 4, 3);
        client
    }

    fn config_reply() -> [u8; 16] {
        let mut payload = [0u8; 16];
        payload[0] = 1;
        // Auto + permanent-manual supported, permanent-manual selected.
        payload[1] = (3 << 3) | 0b0000_0001;
        payload[2] = ((OPT_AUTO_MODE_SUPPORTED | OPT_PERM_MANUAL_SUPPORTED) >> 8) as u8;
        payload[3] = 0x01;
        payload[5] = 2;
        payload[6..14].copy_from_slice(&[0x01, 0, 0x02, 0, 0x03, 0, 0x05, 0x04]);
        payload
    }

    #[test]
    fn parses_config_and_preserves_unmodelled_option_bits_on_write() {
        let mut payload = config_reply();
        payload[1] |= 0b0010_0000; // unmodelled bit 5
        let config = BacklightConfig::from_payload(&payload).unwrap();
        assert!(config.enabled);
        assert_eq!(config.mode, BacklightMode::PermanentManual);
        assert_eq!(config.options & 0x20, 0x20);
        assert_eq!(config.current_level, 2);
        assert_eq!(config.duration_not_powered, 0x0405);
        assert!(config.supports_manual_level());

        let request = config.to_payload();
        assert_eq!(request[0], 1);
        assert_eq!(request[1], (3 << 3) | 1 | 0x20);
        assert_eq!(request[2], 0xFF, "effect left unchanged");
        assert_eq!(request[3], 2);
    }

    #[test]
    fn reads_and_writes_over_the_wire() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_CONFIG => req.reply_long(&config_reply()),
            FN_SET_CONFIG => req.reply(&[]),
            FN_GET_INFO => req.reply_long(&[4, 2, 5, 0]),
            FN_SET_EFFECT => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let config = Backlight::get_config(&mut client).unwrap();
        assert_eq!(config.current_level, 2);
        let info = Backlight::get_info(&mut client).unwrap();
        assert_eq!(info.nb_levels, 4);
        assert_eq!(info.current_level, 2);
        assert_eq!(info.status, 5);

        let mut updated = config;
        updated.current_level = 3;
        Backlight::set_config(&mut client, &updated).unwrap();
        let written = client.transport().last_written().unwrap();
        assert_eq!(written.function_id(), FN_SET_CONFIG);
        assert_eq!(written.params()[3], 3);
        Backlight::set_effect(&mut client, 2).unwrap();
        assert_eq!(
            &client.transport().last_written().unwrap().params()[..3],
            &[2, 0, 0]
        );
    }

    #[test]
    fn rejects_short_replies() {
        let mut client = client(|req| req.reply_short(&[0; 3]));
        assert!(Backlight::get_config(&mut client).is_err());
        assert!(Backlight::get_info(&mut client).is_err());
    }

    #[test]
    fn percentage_and_level_mapping_is_round_trip_for_endpoints() {
        assert_eq!(percentage_to_level(0, 4), 0);
        assert_eq!(percentage_to_level(100, 4), 3);
        assert_eq!(percentage_to_level(50, 4), 2);
        assert_eq!(level_to_percentage(0, 4), 0);
        assert_eq!(level_to_percentage(3, 4), 100);
        assert_eq!(percentage_to_level(50, 0), 0);
        assert_eq!(level_to_percentage(0, 1), 0);
    }
}

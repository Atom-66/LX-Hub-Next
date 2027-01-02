//! HID++ 2.0 feature 0x1982 – Backlight2 (keyboard backlight).
//!
//! Replaces the invalid `0x8070` functions 4/5 previously used for keyboard
//! brightness (those are `getNvConfig`/`setNvConfig`). The 0x1982 wire layout
//! uses little-endian multi-byte fields throughout.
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

use std::fmt;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::framing::ReportId;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x1982;
/// First feature version exposing the manual level and fade durations.
pub const MIN_VERSION: u8 = 3;
/// Seconds represented by one fade-out duration unit on the wire.
pub const DURATION_UNIT_SECONDS: u16 = 5;
/// Longest fade-out `0x1982` stores (two hours), in wire units.
pub const MAX_DURATION_UNITS: u16 = 0x05A0;
/// Longest fade-out `0x1982` stores, in seconds.
pub const MAX_DURATION_SECONDS: u16 = MAX_DURATION_UNITS * DURATION_UNIT_SECONDS;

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
pub enum BacklightControlMode {
    None = 0,
    Automatic = 1,
    TemporaryManual = 2,
    PermanentManual = 3,
}

impl BacklightControlMode {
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
pub struct BacklightSettings {
    pub enabled: bool,
    /// Raw options word; the mode bits are preserved for round-tripping.
    pub options: u16,
    pub mode: BacklightControlMode,
    pub effect_list: u16,
    pub current_level: u8,
    pub duration_hands_out: u16,
    pub duration_hands_in: u16,
    pub duration_powered: u16,
    pub duration_not_powered: u16,
}

impl BacklightSettings {
    pub fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 14, "Backlight.getConfig")?;
        let raw_options = u16::from_le_bytes([payload[1], payload[2]]);
        Ok(Self {
            enabled: payload[0] & 1 != 0,
            options: raw_options & !MODE_MASK,
            mode: BacklightControlMode::from_u8(((raw_options & MODE_MASK) >> MODE_SHIFT) as u8),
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

    /// Whether the device reports support for automatic (ambient light) mode.
    pub fn supports_auto_mode(&self) -> bool {
        self.options & OPT_AUTO_MODE_SUPPORTED != 0
    }

    /// Whether the device reports support for battery power saving.
    pub fn supports_power_save(&self) -> bool {
        self.options & OPT_PWR_SAVE_SUPPORTED != 0
    }

    /// Whether power saving is currently enabled in the option flags.
    pub fn power_save(&self) -> bool {
        self.options & OPT_PWR_SAVE != 0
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
pub struct BacklightReadout {
    pub nb_levels: u8,
    pub current_level: u8,
    pub status: u8,
    pub effect: u8,
}

/// Merged `getBacklightConfig` + `getBacklightInfo` state exposed to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BacklightState {
    pub enabled: bool,
    pub mode: BacklightControlMode,
    /// Raw status byte from `getBacklightInfo`.
    pub status: u8,
    pub nb_levels: u8,
    pub current_level: u8,
    pub power_save: bool,
    /// Software can switch between ambient sensor and a held level.
    pub supports_automatic: bool,
    /// Software can pick the manual level (version 3+, manual mode supported).
    pub supports_level: bool,
    /// Firmware can turn the backlight off on low battery.
    pub supports_power_save: bool,
    /// Software can set the fade-out timers (version 3+).
    pub supports_duration: bool,
    /// Current hands-out fade-out in seconds (`None` when unsupported/unset).
    pub duration_seconds: Option<u16>,
}

/// A validated backlight change written through read-modify-write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BacklightChange {
    Enabled(bool),
    /// `true` hands the level back to the ambient-light sensor; `false` holds
    /// the level the keyboard shows right now (permanent manual).
    Automatic(bool),
    /// Hold this manual level (`0` off .. `nb_levels - 1`).
    Level(u8),
    PowerSave(bool),
    /// Fade-out delay after the last keystroke, in seconds (positive multiple
    /// of 5, at most two hours). Sets both inactivity fades.
    Duration(u16),
}

impl fmt::Display for BacklightChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Enabled(on) => write!(f, "backlight {}", if *on { "on" } else { "off" }),
            Self::Automatic(on) => write!(
                f,
                "automatic brightness {}",
                if *on { "on" } else { "off" }
            ),
            Self::Level(level) => write!(f, "backlight level {level}"),
            Self::PowerSave(on) => {
                write!(f, "battery saving {}", if *on { "on" } else { "off" })
            }
            Self::Duration(seconds) => write!(f, "backlight duration {seconds}s"),
        }
    }
}

/// Converts a fade-out duration in wire units to seconds (`None` when zero or
/// beyond the two-hour maximum).
pub fn duration_from_units(units: u16) -> Option<u16> {
    if units == 0 || units > MAX_DURATION_UNITS {
        return None;
    }
    units.checked_mul(DURATION_UNIT_SECONDS)
}

/// Converts a fade-out duration in seconds to wire units, rejecting values
/// that are not a positive multiple of five seconds or exceed two hours.
pub fn duration_to_units(seconds: u16) -> Result<u16, HidppError> {
    if seconds < DURATION_UNIT_SECONDS {
        return Err(HidppError::InvalidData(format!(
            "backlight duration must be at least {DURATION_UNIT_SECONDS} seconds, {seconds} was given"
        )));
    }
    if !seconds.is_multiple_of(DURATION_UNIT_SECONDS) {
        return Err(HidppError::InvalidData(format!(
            "backlight duration must be a multiple of {DURATION_UNIT_SECONDS} seconds, {seconds} was given"
        )));
    }
    if seconds > MAX_DURATION_SECONDS {
        return Err(HidppError::InvalidData(format!(
            "backlight duration cannot exceed {MAX_DURATION_SECONDS} seconds, {seconds} was given"
        )));
    }
    Ok(seconds / DURATION_UNIT_SECONDS)
}

fn controls_from(config: &BacklightSettings, version: u8, nb_levels: u8) -> (bool, bool, bool, bool) {
    let manual = config.supports_manual_level();
    let automatic = manual && config.supports_auto_mode();
    let level = manual && version >= MIN_VERSION && nb_levels > 1;
    let power_save = config.supports_power_save();
    let duration = version >= MIN_VERSION;
    (automatic, level, power_save, duration)
}

/// Projects a configuration + info pair into the semantic state the UI uses.
pub fn state_from(
    config: &BacklightSettings,
    info: &BacklightReadout,
    version: u8,
) -> BacklightState {
    let (supports_automatic, supports_level, supports_power_save, supports_duration) =
        controls_from(config, version, info.nb_levels);
    BacklightState {
        enabled: config.enabled,
        mode: config.mode,
        status: info.status,
        nb_levels: info.nb_levels,
        current_level: info.current_level,
        power_save: config.power_save(),
        supports_automatic,
        supports_level,
        supports_power_save,
        supports_duration,
        duration_seconds: if supports_duration {
            duration_from_units(config.duration_hands_out)
        } else {
            None
        },
    }
}

impl BacklightState {
    /// Whether the keyboard accepts `change` right now.
    pub fn accepts(&self, change: BacklightChange) -> bool {
        match change {
            BacklightChange::Enabled(_) => true,
            BacklightChange::Automatic(_) => self.supports_automatic,
            BacklightChange::Level(level) => self.supports_level && level < self.nb_levels,
            BacklightChange::PowerSave(_) => self.supports_power_save,
            BacklightChange::Duration(seconds) => {
                self.supports_duration && duration_to_units(seconds).is_ok()
            }
        }
    }

    /// Whether the ambient-light sensor (or the keyboard's own temporary
    /// manual mode on top of it) chooses the level.
    pub fn is_automatic(&self) -> bool {
        matches!(
            self.mode,
            BacklightControlMode::Automatic | BacklightControlMode::TemporaryManual
        )
    }
}

/// Mode written back to the firmware. TemporaryManual cannot be set by
/// software, so it falls back to Automatic (the firmware's own fallback).
fn firmware_mode(mode: BacklightControlMode) -> BacklightControlMode {
    match mode {
        BacklightControlMode::TemporaryManual => BacklightControlMode::Automatic,
        other => other,
    }
}

/// Below feature version 3 software does not choose the level, so turning the
/// sensor off keeps the stored level (`None` means "write the level back as
/// read").
fn held_level(change: BacklightChange, info: &BacklightReadout, supports_level: bool) -> Option<u8> {
    match change {
        BacklightChange::Level(level) => Some(level),
        BacklightChange::Automatic(false) if supports_level => Some(info.current_level),
        _ => None,
    }
}

fn request_for(
    config: &BacklightSettings,
    change: BacklightChange,
    held: Option<u8>,
) -> BacklightSettings {
    let mut request = BacklightSettings {
        enabled: config.enabled,
        options: config.options,
        mode: firmware_mode(config.mode),
        effect_list: config.effect_list,
        current_level: config.current_level,
        duration_hands_out: config.duration_hands_out,
        duration_hands_in: config.duration_hands_in,
        duration_powered: config.duration_powered,
        duration_not_powered: config.duration_not_powered,
    };
    match change {
        BacklightChange::Enabled(enabled) => request.enabled = enabled,
        BacklightChange::Automatic(true) => request.mode = BacklightControlMode::Automatic,
        BacklightChange::Automatic(false) | BacklightChange::Level(_) => {
            request.mode = BacklightControlMode::PermanentManual;
            if let Some(level) = held {
                request.current_level = level;
            }
        }
        BacklightChange::PowerSave(on) => {
            if on {
                request.options |= OPT_PWR_SAVE;
            } else {
                request.options &= !OPT_PWR_SAVE;
            }
        }
        BacklightChange::Duration(seconds) => {
            let units = seconds / DURATION_UNIT_SECONDS;
            request.duration_hands_out = units;
            request.duration_hands_in = units;
        }
    }
    request
}

fn carries(config: &BacklightSettings, change: BacklightChange, held: Option<u8>) -> bool {
    match change {
        BacklightChange::Enabled(enabled) => config.enabled == enabled,
        BacklightChange::Automatic(true) => matches!(
            config.mode,
            BacklightControlMode::Automatic | BacklightControlMode::TemporaryManual
        ),
        BacklightChange::Automatic(false) | BacklightChange::Level(_) => {
            config.mode == BacklightControlMode::PermanentManual
                && held.is_none_or(|level| config.current_level == level)
        }
        BacklightChange::PowerSave(on) => config.power_save() == on,
        BacklightChange::Duration(seconds) => {
            let units = seconds / DURATION_UNIT_SECONDS;
            config.duration_hands_out == units && config.duration_hands_in == units
        }
    }
}

/// Handler namespace for feature 0x1982.
pub struct Backlight;

impl Backlight {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    pub fn supports<T: Transport>(client: &HidppClient<T>) -> bool {
        client.features().version(FEATURE_ID) >= MIN_VERSION
    }

    /// Advertised feature version (0 when the feature is absent).
    pub fn version<T: Transport>(client: &HidppClient<T>) -> u8 {
        client.features().version(FEATURE_ID)
    }

    /// `true` when the device advertises Backlight2 at any version.
    pub fn has_feature<T: Transport>(client: &HidppClient<T>) -> bool {
        client.features().contains(FEATURE_ID)
    }

    /// `getBacklightConfig()`; the reply must be long.
    pub fn get_config<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BacklightSettings, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CONFIG, &[0, 0, 0])?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "Backlight.getConfig reply was short".into(),
            ));
        }
        BacklightSettings::from_payload(reply.params())
    }

    /// `setBacklightConfig(config)` – writes non-volatile backlight settings.
    pub fn set_config<T: Transport>(
        client: &mut HidppClient<T>,
        config: &BacklightSettings,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_CONFIG, &config.to_payload())?;
        Ok(())
    }

    /// `getBacklightInfo()`; the reply must be long.
    pub fn get_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BacklightReadout, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_INFO, &[0, 0, 0])?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "Backlight.getInfo reply was short".into(),
            ));
        }
        let payload = reply.params();
        require_params(payload, 4, "Backlight.getInfo")?;
        Ok(BacklightReadout {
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

    /// Reads both the persistent configuration and the live readout into the
    /// merged [`BacklightState`].
    pub fn read_state<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BacklightState, HidppError> {
        let config = Self::get_config(client)?;
        let info = Self::get_info(client)?;
        Ok(state_from(&config, &info, Self::version(client)))
    }

    /// Applies one validated change to the persistent configuration using a
    /// read-modify-write cycle that preserves every field the change does not
    /// touch (including unknown option bits and all four fade timers), then
    /// reads the configuration back and verifies the change stuck.
    ///
    /// Changes the keyboard does not advertise (levels and timers below
    /// feature version 3, automatic mode without sensor support, battery
    /// saving without its capability bit) are rejected before any write.
    pub fn update<T: Transport>(
        client: &mut HidppClient<T>,
        change: BacklightChange,
    ) -> Result<BacklightState, HidppError> {
        if !Self::has_feature(client) {
            return Err(HidppError::UnsupportedFeature(FEATURE_ID));
        }
        let version = Self::version(client);
        let config = Self::get_config(client)?;
        let info = Self::get_info(client)?;
        let before = state_from(&config, &info, version);
        if !before.accepts(change) {
            return Err(HidppError::InvalidData(format!(
                "backlight change is not supported by this keyboard: {change}"
            )));
        }
        let held = held_level(change, &info, before.supports_level);
        let request = request_for(&config, change, held);
        Self::set_config(client, &request)?;
        let readback = Self::get_config(client)?;
        let info_after = Self::get_info(client)?;
        if !carries(&readback, change, held) {
            return Err(HidppError::InvalidData(format!(
                "backlight change did not stick after writing: {change}"
            )));
        }
        Ok(state_from(&readback, &info_after, version))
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
        let config = BacklightSettings::from_payload(&payload).unwrap();
        assert!(config.enabled);
        assert_eq!(config.mode, BacklightControlMode::PermanentManual);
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

    fn stateful_keyboard(
        initial: [u8; 16],
        version: u8,
        ignores_level: bool,
    ) -> HidppClient<MockTransport> {
        let state = std::sync::Arc::new(std::sync::Mutex::new(initial));
        let mut client = HidppClient::new(
            MockTransport::new(move |req: &Report| match req.function_id() {
                FN_GET_CONFIG => {
                    let current = *state.lock().unwrap();
                    req.reply_long(&current)
                }
                FN_SET_CONFIG => {
                    let mut current = state.lock().unwrap();
                    let p = req.params();
                    if p.len() >= 16 {
                        current[0] = p[0];
                        if p[2] != EFFECT_UNCHANGED {
                            current[2] = p[2];
                        }
                        current[1] = p[1];
                        if !ignores_level {
                            current[5] = p[3];
                        }
                        current[6..14].copy_from_slice(&p[4..12]);
                    }
                    req.reply(&[])
                }
                FN_GET_INFO => req.reply_long(&[4, 2, 5, 0, 1, 0, 3, 0, 2, 0, 3, 0, 5, 4]),
                _ => Err(HidppError::InvalidData("unexpected function".into())),
            }),
            DEVICE_INDEX_DIRECT,
        );
        client.features_mut().insert_version(FEATURE_ID, 4, version);
        client
    }

    #[test]
    fn update_writes_only_the_changed_field_and_preserves_unknown_bits_and_durations() {
        let mut initial = config_reply();
        initial[1] |= 0b1110_0000; // unmodelled option bits 5..=7
        initial[2] |= (OPT_PWR_SAVE_SUPPORTED >> 8) as u8;
        let mut client = stateful_keyboard(initial, 3, false);

        let state = Backlight::update(&mut client, BacklightChange::PowerSave(true)).unwrap();
        assert!(state.power_save);
        assert!(state.supports_automatic);
        assert!(state.supports_level);
        assert!(state.supports_power_save);
        assert!(state.supports_duration);
        assert_eq!(state.duration_seconds, Some(5));
        let written = client
            .transport()
            .written()
            .iter()
            .rev()
            .find(|report| report.function_id() == FN_SET_CONFIG)
            .unwrap();
        let p = written.params();
        assert_eq!(p[0], 1);
        assert_eq!(p[1], (3 << 3) | 1 | 0x20 | 0b1110_0000 | 0b0000_0100);
        assert_eq!(p[2], 0xFF, "effect unchanged");
        assert_eq!(p[3], 2, "level untouched");
        assert_eq!(&p[4..12], &[0x01, 0, 0x02, 0, 0x03, 0, 0x05, 0x04]);

        let state = Backlight::update(&mut client, BacklightChange::Duration(15)).unwrap();
        assert_eq!(state.duration_seconds, Some(15));
        let _ = state;
        let written = client
            .transport()
            .written()
            .iter()
            .rev()
            .find(|report| report.function_id() == FN_SET_CONFIG)
            .unwrap();
        let p = written.params();
        assert_eq!(&p[4..8], &[0x03, 0, 0x03, 0], "both inactivity fades");
        assert_eq!(&p[8..12], &[0x03, 0, 0x05, 0x04], "powered/fourth preserved");

        let state = Backlight::update(&mut client, BacklightChange::Automatic(true)).unwrap();
        assert!(state.is_automatic());
        let state = Backlight::update(&mut client, BacklightChange::Automatic(false)).unwrap();
        assert_eq!(state.mode, BacklightControlMode::PermanentManual);
        assert_eq!(state.current_level, 2, "freezes the level the device shows");
    }

    #[test]
    fn update_rejects_level_and_duration_before_version_3_and_unsupported_capabilities() {
        let mut client = stateful_keyboard(config_reply(), 2, false);
        for change in [
            BacklightChange::Level(2),
            BacklightChange::Duration(15),
        ] {
            let err = Backlight::update(&mut client, change).unwrap_err();
            assert!(err.to_string().contains("not supported"), "{err}");
        }
        assert!(
            !client
                .transport()
                .written()
                .iter()
                .any(|report| report.function_id() == FN_SET_CONFIG),
            "unsupported changes must not write"
        );
        assert!(duration_to_units(0).is_err());
        assert!(duration_to_units(7).is_err());
        assert!(duration_to_units(MAX_DURATION_SECONDS + 5).is_err());
        assert_eq!(duration_to_units(15).unwrap(), 3);
        assert_eq!(duration_from_units(3), Some(15));
        assert_eq!(duration_from_units(0), None);

        // Device without the battery-saving or automatic capabilities.
        let mut payload = config_reply();
        payload[1] = (3 << 3) | 0b0000_0001;
        payload[2] = (OPT_PERM_MANUAL_SUPPORTED >> 8) as u8;
        let mut client = stateful_keyboard(payload, 3, false);
        assert!(
            Backlight::update(&mut client, BacklightChange::PowerSave(true)).is_err(),
            "power save capability missing"
        );
        assert!(
            Backlight::update(&mut client, BacklightChange::Automatic(true)).is_err(),
            "automatic mode capability missing"
        );
        assert!(
            !client
                .transport()
                .written()
                .iter()
                .any(|report| report.function_id() == FN_SET_CONFIG)
        );
    }

    #[test]
    fn update_reports_when_the_keyboard_does_not_keep_the_requested_change() {
        let mut client = stateful_keyboard(config_reply(), 3, true);
        let err = Backlight::update(&mut client, BacklightChange::Level(3)).unwrap_err();
        assert!(err.to_string().contains("did not stick"), "{err}");
    }
}
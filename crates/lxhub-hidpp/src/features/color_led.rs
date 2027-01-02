//! HID++ 2.0 feature 0x8070 – ColorLedEffects.
//!
//! Per-zone RGB effect engine used by Logitech keyboards and older RGB mice.
//! The wire layout follows the public HID++ 0x8070 layout (multi-byte fields
//! are big-endian unless noted):
//!
//! - 0 `getInfo()` -> `[0, 0, 0]`; reply byte 0 = zone count, bytes 1..3 = NV
//!   capabilities (BE), bytes 3..5 = extended capabilities (BE).
//! - 1 `getZoneInfo(zone)` -> `[zone, 0, 0]`; long reply echoing the zone:
//!   byte 0 = zone index, bytes 1..3 = location id (BE), byte 3 = effect count,
//!   byte 4 = persistency capabilities.
//! - 2 `getZoneEffectInfo(zone, effectIndex)` -> `[zone, effectIndex, 0]`:
//!   bytes 0/1 = zone/effect index, bytes 2..4 = effect id (BE), bytes 4..6 =
//!   capabilities, bytes 6..8 = period (all big-endian).
//! - 3 `setZoneEffect(zone, effectIndex, params[10], persistence)` -> long
//!   request `[zone, effectIndex, params[0..10], persistence, 0, 0, 0]`.
//!   `params` meaning depends on the effect id; `FixedColor` uses `[R, G, B]`.
//! - 6 `getLedBinInfo`, 9 `getEffectSettings`, 10 `clearEffectSettings`,
//!   11 `setCyclingDirection`, 12 `getCurrentColor`, 14 `getZoneEffect`,
//!   15 `setLedBinInfo`.
//!
//! Feature version 1 adds 4 `getNvConfig`, 5 `setNvConfig`, 7 `getSwControl`,
//! 8 `setSwControl` and 13 `synchronizeEffect`. Version-0 devices must never be
//! sent them (Logi Options+ 2.8 gates on version 1 as well).
//!
//! Policy: volatile `setZoneEffect` (function 3) overrides the running effect
//! even when the firmware owns the LEDs, so the version-1 `getSwControl` /
//! `setSwControl` pair is NOT required to apply colours. LX-Hub-Next writes
//! 0x8070 effects volatilely and re-applies them locally after reconnect
//! (matching OpenLogi); software control exists only to arbitrate ownership
//! and is not claimed on this path. On 0x8071 (`RgbEffects`) the firmware
//! draws over host frames without a claim, so that path does hold the
//! `ALL_CLUSTERS` software-control lease.
//!
//! Note: functions 4 and 5 are **not** LED brightness. Reading/writing keyboard
//! brightness uses feature 0x8040 `BrightnessControl`.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::framing::ReportId;
use crate::led::EFFECT_PARAM_COUNT;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8070;

/// First feature version implementing non-volatile config and software control.
pub const VERSION_WITH_SW_CONTROL: u8 = 1;

const FN_GET_INFO: u8 = 0;
const FN_GET_ZONE_INFO: u8 = 1;
const FN_GET_ZONE_EFFECT_INFO: u8 = 2;
const FN_SET_ZONE_EFFECT: u8 = 3;
const FN_GET_NV_CONFIG: u8 = 4;
const FN_SET_NV_CONFIG: u8 = 5;
const FN_GET_LED_BIN_INFO: u8 = 6;
const FN_GET_SW_CONTROL: u8 = 7;
const FN_SET_SW_CONTROL: u8 = 8;
const FN_GET_EFFECT_SETTINGS: u8 = 9;
const FN_CLEAR_EFFECT_SETTINGS: u8 = 10;
const FN_SET_CYCLING_DIRECTION: u8 = 11;
const FN_GET_CURRENT_COLOR: u8 = 12;
const FN_SYNCHRONIZE_EFFECT: u8 = 13;
const FN_GET_ZONE_EFFECT: u8 = 14;
const FN_SET_LED_BIN_INFO: u8 = 15;

/// Extended capabilities from `getInfo`.
pub const EXT_CAP_GET_ZONE_EFFECT: u16 = 1 << 0;
pub const EXT_CAP_NO_GET_EFFECT_SETTINGS: u16 = 1 << 1;
pub const EXT_CAP_SET_LED_BIN_INFO: u16 = 1 << 2;
pub const EXT_CAP_MONOCHROME_ONLY: u16 = 1 << 3;
pub const EXT_CAP_NO_SYNCHRONIZE_EFFECT: u16 = 1 << 4;

/// Backwards-compatible alias for the `getZoneEffect` capability bit.
pub const EXT_CAP_HAS_ZONE_EFFECT: u16 = EXT_CAP_GET_ZONE_EFFECT;

/// Non-volatile configuration capability bits from `getInfo`.
pub const NV_CAP_BOOT_UP_EFFECT: u16 = 1 << 0;
pub const NV_CAP_DEMO: u16 = 1 << 1;
pub const NV_CAP_USER_DEMO_MODE: u16 = 1 << 2;

/// Storage persistence for `setZoneEffect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Persistence {
    /// Applied to RAM only; lost on power cycle.
    Volatile = 0,
    /// Applied to RAM and stored in EEPROM.
    VolatileAndNonVolatile = 1,
    /// Stored in EEPROM only.
    NonVolatileOnly = 2,
}

impl Persistence {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Which storage a read function should read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PersistenceSource {
    Ram = 0,
    Eeprom = 1,
}

/// Whether firmware or software owns the LEDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SwControl {
    Firmware = 0,
    Software = 1,
}

impl SwControl {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Firmware),
            1 => Some(Self::Software),
            _ => None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Reply of `getInfo()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedInfo {
    pub zone_count: u8,
    pub nv_capabilities: u16,
    pub ext_capabilities: u16,
}

impl LedInfo {
    pub fn has_zone_effect(&self) -> bool {
        self.ext_capabilities & EXT_CAP_GET_ZONE_EFFECT != 0
    }
}

/// Reply of `getZoneInfo(zone)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneInfo {
    pub index: u8,
    pub location: u16,
    pub effect_count: u8,
    pub persistency_capabilities: u8,
}

/// Reply of `getZoneEffectInfo(zone, effect_index)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneEffectInfo {
    pub zone: u8,
    pub effect_index: u8,
    pub effect_id: u16,
    pub capabilities: u16,
    pub period_ms: u16,
}

/// Reply of `getEffectSettings(zone, source)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectSettings {
    pub zone: u8,
    pub color: [u8; 3],
    pub period_ms: u16,
    pub brightness: u8,
    pub param: u8,
}

/// Reply of `getSwControl()` (version 1+).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwControlState {
    pub control: SwControl,
    pub sync_events: bool,
}

/// Reply of `getNvConfig()` (version 1+).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NvConfig {
    pub capability: u16,
    pub state: u8,
    pub param1: u8,
    pub param2: u8,
}

/// Handler namespace for feature 0x8070.
pub struct ColorLedEffects;

impl ColorLedEffects {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `true` when the device reported feature version 1 or later, which is
    /// required before sending functions 4, 5, 7, 8 and 13.
    pub fn supports_v1<T: Transport>(client: &HidppClient<T>) -> bool {
        client.features().version(FEATURE_ID) >= VERSION_WITH_SW_CONTROL
    }

    /// `getInfo()`.
    pub fn get_info<T: Transport>(client: &mut HidppClient<T>) -> Result<LedInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_INFO, &[0, 0, 0])?;
        let params = reply.params();
        require_params(params, 5, "ColorLedEffects.getInfo")?;
        Ok(LedInfo {
            zone_count: params[0],
            nv_capabilities: be_u16(params, 1)?,
            ext_capabilities: be_u16(params, 3)?,
        })
    }

    /// `getZoneInfo(zone)`. The reply must be long and must echo `zone` in
    /// byte 0; a short reply or another zone's info is rejected.
    pub fn get_zone_info<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
    ) -> Result<ZoneInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_ZONE_INFO, &[zone, 0, 0])?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "ColorLedEffects.getZoneInfo reply was short".into(),
            ));
        }
        let params = reply.params();
        require_params(params, 5, "ColorLedEffects.getZoneInfo")?;
        if params[0] != zone {
            return Err(HidppError::InvalidData(format!(
                "ColorLedEffects.getZoneInfo echoed zone {}, expected {zone}",
                params[0]
            )));
        }
        Ok(ZoneInfo {
            index: params[0],
            location: be_u16(params, 1)?,
            effect_count: params[3],
            persistency_capabilities: params[4],
        })
    }

    /// `getZoneEffectInfo(zone, effect_index)`.
    pub fn get_zone_effect_info<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        effect_index: u8,
    ) -> Result<ZoneEffectInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_ZONE_EFFECT_INFO,
            &[zone, effect_index, 0],
        )?;
        let params = reply.params();
        require_params(params, 8, "ColorLedEffects.getZoneEffectInfo")?;
        Ok(ZoneEffectInfo {
            zone: params[0],
            effect_index: params[1],
            effect_id: be_u16(params, 2)?,
            capabilities: be_u16(params, 4)?,
            period_ms: be_u16(params, 6)?,
        })
    }

    /// `setZoneEffect(zone, effect_index, params, persistence)`.
    ///
    /// Long request layout: `[zone, effect_index, params[0..10], persistence,
    /// 0, 0, 0]`. The caller must pass the index of an effect the zone actually
    /// advertises (see [`ColorLedEffects::get_zone_effect_info`]).
    pub fn set_zone_effect<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        effect_index: u8,
        params: [u8; EFFECT_PARAM_COUNT],
        persistence: Persistence,
    ) -> Result<(), HidppError> {
        let mut args = [0u8; 16];
        args[0] = zone;
        args[1] = effect_index;
        args[2..2 + EFFECT_PARAM_COUNT].copy_from_slice(&params);
        args[12] = persistence.as_u8();
        client.request_feature(FEATURE_ID, FN_SET_ZONE_EFFECT, &args)?;
        Ok(())
    }

    /// `getLedBinInfo(zone, led_bin_index)` – raw manufacturing calibration.
    pub fn get_led_bin_info<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        led_bin_index: u8,
    ) -> Result<[u8; 8], HidppError> {
        let reply =
            client.request_feature(FEATURE_ID, FN_GET_LED_BIN_INFO, &[zone, led_bin_index, 0])?;
        let params = reply.params();
        require_params(params, 10, "ColorLedEffects.getLedBinInfo")?;
        let mut out = [0u8; 8];
        out.copy_from_slice(&params[2..10]);
        Ok(out)
    }

    /// `getEffectSettings(zone, source)`. Not supported when the device sets
    /// [`EXT_CAP_NO_GET_EFFECT_SETTINGS`].
    pub fn get_effect_settings<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        source: PersistenceSource,
    ) -> Result<EffectSettings, HidppError> {
        let reply =
            client.request_feature(FEATURE_ID, FN_GET_EFFECT_SETTINGS, &[zone, source as u8, 0])?;
        let params = reply.params();
        require_params(params, 8, "ColorLedEffects.getEffectSettings")?;
        Ok(EffectSettings {
            zone: params[0],
            color: [params[1], params[2], params[3]],
            period_ms: be_u16(params, 4)?,
            brightness: params[6],
            param: params[7],
        })
    }

    /// `clearEffectSettings(zone)` – reverts the zone to its default mode.
    pub fn clear_effect_settings<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_CLEAR_EFFECT_SETTINGS, &[zone, 0, 0])?;
        Ok(())
    }

    /// `setCyclingDirection(direction)` – clock/counter-clockwise colour cycle.
    pub fn set_cycling_direction<T: Transport>(
        client: &mut HidppClient<T>,
        anticlockwise: bool,
    ) -> Result<(), HidppError> {
        client.request_feature(
            FEATURE_ID,
            FN_SET_CYCLING_DIRECTION,
            &[u8::from(anticlockwise), 0, 0],
        )?;
        Ok(())
    }

    /// `getCurrentColor(zone)` – RGB color currently shown by the zone.
    pub fn get_current_color<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
    ) -> Result<[u8; 3], HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CURRENT_COLOR, &[zone, 0, 0])?;
        let params = reply.params();
        require_params(params, 4, "ColorLedEffects.getCurrentColor")?;
        Ok([params[1], params[2], params[3]])
    }

    /// `getZoneEffect(zone, source)` – returns `(zone_effect_index, params)`.
    pub fn get_zone_effect<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        source: PersistenceSource,
    ) -> Result<(u8, [u8; EFFECT_PARAM_COUNT]), HidppError> {
        let reply =
            client.request_feature(FEATURE_ID, FN_GET_ZONE_EFFECT, &[zone, source as u8, 0])?;
        let params = reply.params();
        require_params(params, 12, "ColorLedEffects.getZoneEffect")?;
        let mut effect_params = [0u8; EFFECT_PARAM_COUNT];
        effect_params.copy_from_slice(&params[2..2 + EFFECT_PARAM_COUNT]);
        Ok((params[1], effect_params))
    }

    /// `setLedBinInfo` – only when [`EXT_CAP_SET_LED_BIN_INFO`] is advertised.
    pub fn set_led_bin_info<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        led_bin_index: u8,
        values: [u16; 4],
    ) -> Result<(), HidppError> {
        let mut args = [0u8; 16];
        args[0] = zone;
        args[1] = led_bin_index;
        for (index, value) in values.iter().enumerate() {
            args[2 + index * 2..4 + index * 2].copy_from_slice(&value.to_be_bytes());
        }
        client.request_feature(FEATURE_ID, FN_SET_LED_BIN_INFO, &args)?;
        Ok(())
    }

    /// `getNvConfig(capability)` – version 1+; exactly one capability bit.
    pub fn get_nv_config<T: Transport>(
        client: &mut HidppClient<T>,
        capability: u16,
    ) -> Result<NvConfig, HidppError> {
        if !Self::supports_v1(client) {
            return Err(HidppError::UnsupportedFeature(FEATURE_ID));
        }
        if capability.count_ones() != 1 {
            return Err(HidppError::InvalidData(
                "ColorLedEffects.getNvConfig needs exactly one capability bit".into(),
            ));
        }
        let [hi, lo] = capability.to_be_bytes();
        let reply = client.request_feature(FEATURE_ID, FN_GET_NV_CONFIG, &[hi, lo, 0])?;
        let params = reply.params();
        require_params(params, 5, "ColorLedEffects.getNvConfig")?;
        Ok(NvConfig {
            capability: be_u16(params, 0)?,
            state: params[2],
            param1: params[3],
            param2: params[4],
        })
    }

    /// `setNvConfig(capability, state, param1, param2)` – version 1+, writes
    /// EEPROM. Exactly one capability bit may be set.
    pub fn set_nv_config<T: Transport>(
        client: &mut HidppClient<T>,
        capability: u16,
        state: u8,
        param1: u8,
        param2: u8,
    ) -> Result<(), HidppError> {
        if !Self::supports_v1(client) {
            return Err(HidppError::UnsupportedFeature(FEATURE_ID));
        }
        if capability.count_ones() != 1 {
            return Err(HidppError::InvalidData(
                "ColorLedEffects.setNvConfig needs exactly one capability bit".into(),
            ));
        }
        let [hi, lo] = capability.to_be_bytes();
        let mut args = [0u8; 16];
        args[..5].copy_from_slice(&[hi, lo, state, param1, param2]);
        client.request_feature(FEATURE_ID, FN_SET_NV_CONFIG, &args)?;
        Ok(())
    }

    /// `getSwControl()` – version 1+; `None` for an unmodelled control byte.
    pub fn get_sw_control<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<SwControlState, HidppError> {
        if !Self::supports_v1(client) {
            return Err(HidppError::UnsupportedFeature(FEATURE_ID));
        }
        let reply = client.request_feature(FEATURE_ID, FN_GET_SW_CONTROL, &[0, 0, 0])?;
        let params = reply.params();
        require_params(params, 2, "ColorLedEffects.getSwControl")?;
        let control = SwControl::from_u8(params[0]).ok_or_else(|| {
            HidppError::InvalidData(format!(
                "ColorLedEffects.getSwControl returned unknown control {}",
                params[0]
            ))
        })?;
        Ok(SwControlState {
            control,
            sync_events: params[1] != 0,
        })
    }

    /// `setSwControl(control, sync_events)` – version 1+; hands LEDs to the
    /// host or back to the firmware.
    pub fn set_sw_control<T: Transport>(
        client: &mut HidppClient<T>,
        control: SwControl,
        sync_events: bool,
    ) -> Result<(), HidppError> {
        if !Self::supports_v1(client) {
            return Err(HidppError::UnsupportedFeature(FEATURE_ID));
        }
        client.request_feature(
            FEATURE_ID,
            FN_SET_SW_CONTROL,
            &[control.as_u8(), u8::from(sync_events), 0],
        )?;
        Ok(())
    }

    /// `synchronizeEffect(zone, drift_ms)` – version 1+; `0xFF` targets all
    /// zones.
    pub fn synchronize_effect<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        drift_ms: i16,
    ) -> Result<(), HidppError> {
        if !Self::supports_v1(client) {
            return Err(HidppError::UnsupportedFeature(FEATURE_ID));
        }
        let [hi, lo] = drift_ms.to_be_bytes();
        let mut args = [0u8; 16];
        args[..4].copy_from_slice(&[zone, 0, hi, lo]);
        client.request_feature(FEATURE_ID, FN_SYNCHRONIZE_EFFECT, &args)?;
        Ok(())
    }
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
        client.features_mut().insert_version(FEATURE_ID, 8, 1);
        client
    }

    #[test]
    fn parses_info_zone_and_effect_replies() {
        let mut client = client(|req| match req.function_id() {
            0 => {
                assert_eq!(&req.params()[..3], &[0, 0, 0]);
                req.reply_long(&[2, 0x00, 0x01, 0x00, 0x03])
            }
            1 => {
                assert_eq!(&req.params()[..3], &[1, 0, 0]);
                req.reply_long(&[1, 0x00, 0x03, 4, 0x05])
            }
            2 => {
                assert_eq!(&req.params()[..2], &[1, 2]);
                req.reply_long(&[1, 2, 0x00, 0x0A, 0x00, 0x01, 0x0F, 0xA0])
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let info = ColorLedEffects::get_info(&mut client).unwrap();
        assert_eq!(info.zone_count, 2);
        assert_eq!(info.nv_capabilities, 0x0001);
        assert_eq!(info.ext_capabilities, 0x0003);
        assert!(info.has_zone_effect());

        let zone = ColorLedEffects::get_zone_info(&mut client, 1).unwrap();
        assert_eq!(zone.index, 1);
        assert_eq!(zone.location, 3);
        assert_eq!(zone.effect_count, 4);
        assert_eq!(zone.persistency_capabilities, 5);

        let effect = ColorLedEffects::get_zone_effect_info(&mut client, 1, 2).unwrap();
        assert_eq!(effect.effect_id, 0x000A);
        assert_eq!(effect.capabilities, 0x0001);
        assert_eq!(effect.period_ms, 0x0FA0);
    }

    #[test]
    fn rejects_short_or_mismatched_zone_info_replies() {
        let mut short = client(|req| req.reply_short(&[1, 0, 0]));
        assert!(matches!(
            ColorLedEffects::get_zone_info(&mut short, 1),
            Err(HidppError::InvalidData(_))
        ));
        let mut wrong = client(|req| req.reply_long(&[2, 0, 3, 4, 5]));
        assert!(matches!(
            ColorLedEffects::get_zone_info(&mut wrong, 1),
            Err(HidppError::InvalidData(_))
        ));
    }

    #[test]
    fn set_zone_effect_encodes_effect_index_params_and_persistence() {
        let mut client = client(|req| req.reply(&[]));
        let params = crate::led::effect_params(&lxhub_core::LightingEffect::Static(
            lxhub_core::RgbColor::new(34, 211, 238),
        ));
        ColorLedEffects::set_zone_effect(&mut client, 3, 2, params, Persistence::Volatile).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), 3);
        assert_eq!(request.params()[0], 3);
        assert_eq!(request.params()[1], 2, "effect index selects the slot");
        assert_eq!(&request.params()[2..5], &[34, 211, 238]);
        assert_eq!(request.params()[12], 0, "volatile persistence");
        ColorLedEffects::set_zone_effect(
            &mut client,
            3,
            2,
            params,
            Persistence::VolatileAndNonVolatile,
        )
        .unwrap();
        assert_eq!(client.transport().last_written().unwrap().params()[12], 1);
    }

    #[test]
    fn version_one_functions_are_refused_on_version_zero_devices() {
        let mut client = HidppClient::new(
            MockTransport::new(|_req| {
                Ok(Report::new(ReportId::Long, DEVICE_INDEX_DIRECT, 0, 0, 0, &[]).unwrap())
            }),
            DEVICE_INDEX_DIRECT,
        );
        client.features_mut().insert(FEATURE_ID, 8);
        assert!(!ColorLedEffects::supports_v1(&client));
        assert!(matches!(
            ColorLedEffects::get_sw_control(&mut client),
            Err(HidppError::UnsupportedFeature(FEATURE_ID))
        ));
        assert!(matches!(
            ColorLedEffects::set_sw_control(&mut client, SwControl::Software, false),
            Err(HidppError::UnsupportedFeature(FEATURE_ID))
        ));
        assert!(matches!(
            ColorLedEffects::get_nv_config(&mut client, NV_CAP_BOOT_UP_EFFECT),
            Err(HidppError::UnsupportedFeature(FEATURE_ID))
        ));
        assert!(client.transport().written().is_empty());
    }

    #[test]
    fn sw_control_and_effect_settings_round_trip() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_SW_CONTROL => req.reply(&[1, 0]),
            FN_SET_SW_CONTROL => req.reply(&[]),
            FN_GET_EFFECT_SETTINGS => req.reply_long(&[1, 0x11, 0x22, 0x33, 0x07, 0xD0, 80, 1]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let state = ColorLedEffects::get_sw_control(&mut client).unwrap();
        assert_eq!(state.control, SwControl::Software);
        assert!(!state.sync_events);
        ColorLedEffects::set_sw_control(&mut client, SwControl::Firmware, true).unwrap();
        let written = client.transport().last_written().unwrap();
        assert_eq!(written.function_id(), FN_SET_SW_CONTROL);
        assert_eq!(&written.params()[..3], &[0, 1, 0]);

        let settings =
            ColorLedEffects::get_effect_settings(&mut client, 1, PersistenceSource::Ram).unwrap();
        assert_eq!(settings.color, [0x11, 0x22, 0x33]);
        assert_eq!(settings.period_ms, 2000);
        assert_eq!(settings.brightness, 80);
    }

    #[test]
    fn nv_config_requires_one_capability_bit() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_NV_CONFIG => req.reply_long(&[0x00, 0x01, 1, 2, 3]),
            _ => req.reply(&[]),
        });
        let config = ColorLedEffects::get_nv_config(&mut client, NV_CAP_BOOT_UP_EFFECT).unwrap();
        assert_eq!(config.capability, 1);
        assert_eq!(config.state, 1);
        assert!(ColorLedEffects::get_nv_config(&mut client, 3).is_err());
        assert!(ColorLedEffects::set_nv_config(&mut client, 0, 1, 0, 0).is_err());
        ColorLedEffects::set_nv_config(&mut client, NV_CAP_BOOT_UP_EFFECT, 2, 1, 1).unwrap();
        let written = client.transport().last_written().unwrap();
        assert_eq!(&written.params()[..5], &[0, 1, 2, 1, 1]);
    }
}
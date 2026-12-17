//! HID++ 2.0 feature 0x8070 – ColorLedEffects.
//!
//! Functions: 0 `getInfo()` → byte 0 = zone count, bytes 1..3 = NV capabilities
//! (big-endian), bytes 3..5 = extended capabilities; 1 `getZoneInfo(zone)` →
//! byte 0 = zone index, bytes 1..3 = location id (big-endian), byte 3 = effect
//! count, byte 4 = persistency capabilities; 2 `getZoneEffectInfo(zone, idx)` →
//! bytes 0/1 = zone/effect index, bytes 2..4 = effect id, bytes 4..6 =
//! capabilities, bytes 6..8 = period (all big-endian); 3 `setZoneEffect(...)` →
//! long request: zone byte, 11-byte LED record, persist flag, 3 reserved bytes;
//! 8 `setSwControl(enabled)` → byte 0 = 1 to hand LEDs to software control.

use lxhub_core::LightingEffect;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::led::{LED_ENCODED_LEN, encode_effect};
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8070;

const FN_GET_INFO: u8 = 0;
const FN_GET_ZONE_INFO: u8 = 1;
const FN_GET_ZONE_EFFECT_INFO: u8 = 2;
const FN_SET_ZONE_EFFECT: u8 = 3;
const FN_GET_BRIGHTNESS: u8 = 4;
const FN_SET_BRIGHTNESS: u8 = 5;
const FN_SET_SW_CONTROL: u8 = 8;

/// Extended capability bit advertising `getZoneEffect`/effect slots.
pub const EXT_CAP_HAS_ZONE_EFFECT: u16 = 0x0001;

/// Reply of `getInfo()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedInfo {
    pub zone_count: u8,
    pub nv_capabilities: u16,
    pub ext_capabilities: u16,
}

impl LedInfo {
    pub fn has_zone_effect(&self) -> bool {
        self.ext_capabilities & EXT_CAP_HAS_ZONE_EFFECT != 0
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

/// Handler namespace for feature 0x8070.
pub struct ColorLedEffects;

impl ColorLedEffects {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getInfo()`.
    pub fn get_info<T: Transport>(client: &mut HidppClient<T>) -> Result<LedInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_INFO, &[])?;
        let params = reply.params();
        require_params(params, 5, "ColorLedEffects.getInfo")?;
        Ok(LedInfo {
            zone_count: params[0],
            nv_capabilities: be_u16(params, 1)?,
            ext_capabilities: be_u16(params, 3)?,
        })
    }

    /// `getZoneInfo(zone)`.
    pub fn get_zone_info<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
    ) -> Result<ZoneInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_ZONE_INFO, &[zone])?;
        let params = reply.params();
        require_params(params, 5, "ColorLedEffects.getZoneInfo")?;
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
        let reply =
            client.request_feature(FEATURE_ID, FN_GET_ZONE_EFFECT_INFO, &[zone, effect_index])?;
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

    /// `setZoneEffect(zone, ledRecord, persist)` using the 11-byte LED record.
    pub fn set_zone_effect<T: Transport>(
        client: &mut HidppClient<T>,
        zone: u8,
        effect: &LightingEffect,
        persist: bool,
    ) -> Result<(), HidppError> {
        let mut params = [0u8; 16];
        params[0] = zone;
        params[1..1 + LED_ENCODED_LEN].copy_from_slice(&encode_effect(effect));
        params[1 + LED_ENCODED_LEN] = u8::from(persist);
        client.request_feature(FEATURE_ID, FN_SET_ZONE_EFFECT, &params)?;
        Ok(())
    }

    /// `setSwControl(enabled)` – hands lighting control to the host.
    pub fn set_sw_control<T: Transport>(
        client: &mut HidppClient<T>,
        enabled: bool,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_SW_CONTROL, &[u8::from(enabled)])?;
        Ok(())
    }

    /// `getBrightness()` – current LED brightness as a 0..=100 percentage.
    pub fn get_brightness<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_BRIGHTNESS, &[])?;
        let params = reply.params();
        require_params(params, 1, "ColorLedEffects.getBrightness")?;
        Ok(params[0].min(100))
    }

    /// `setBrightness(value)` – sets LED brightness (0..=100).
    pub fn set_brightness<T: Transport>(
        client: &mut HidppClient<T>,
        brightness: u8,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_BRIGHTNESS, &[brightness.min(100)])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;
    use lxhub_core::RgbColor;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, 8);
        client
    }

    #[test]
    fn parses_info_zone_and_effect_replies() {
        let mut client = client(|req| match req.function_id() {
            0 => req.reply(&[2, 0x00, 0x01, 0x00, 0x03]),
            1 => {
                assert_eq!(req.params()[0], 1);
                req.reply(&[1, 0x00, 0x03, 4, 0x05])
            }
            2 => {
                assert_eq!(&req.params()[..2], &[1, 2]);
                req.reply(&[1, 2, 0x00, 0x0A, 0x00, 0x01, 0x0F, 0xA0])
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
    fn set_zone_effect_encodes_led_record_and_persist_flag() {
        let mut client = client(|req| req.reply(&[]));
        let effect = LightingEffect::Static(RgbColor::new(34, 211, 238));
        ColorLedEffects::set_zone_effect(&mut client, 3, &effect, true).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), 3);
        assert_eq!(request.params()[0], 3);
        assert_eq!(&request.params()[1..4], &[0x01, 34, 211]);
        assert_eq!(request.params()[12], 1);
    }

    #[test]
    fn set_sw_control_writes_flag() {
        let mut client = client(|req| req.reply(&[]));
        ColorLedEffects::set_sw_control(&mut client, true).unwrap();
        assert_eq!(client.transport().last_written().unwrap().params()[0], 1);
        ColorLedEffects::set_sw_control(&mut client, false).unwrap();
        assert_eq!(client.transport().last_written().unwrap().params()[0], 0);
    }

    #[test]
    fn brightness_round_trips_and_clamps() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_BRIGHTNESS => req.reply(&[65]),
            FN_SET_BRIGHTNESS => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert_eq!(ColorLedEffects::get_brightness(&mut client).unwrap(), 65);
        ColorLedEffects::set_brightness(&mut client, 150).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), FN_SET_BRIGHTNESS);
        assert_eq!(request.params()[0], 100);
    }
}

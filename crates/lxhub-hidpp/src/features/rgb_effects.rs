//! HID++ 2.0 feature 0x8071 – RgbEffects.
//!
//! Modern per-cluster RGB used by the G502 X PLUS and newer G mice. Function 0
//! doubles as `getInfo`, `getClusterInfo` and `getEffectInfo` depending on the
//! parameters it carries (which cluster / effect / type-of-info is queried),
//! matching the public HID++ 2.0 documentation and the Solaar / libratbag
//! implementations.
//!
//! - `getInfo()` -> request `[0xFF, 0xFF, 0x00]`; reply byte 2 = cluster count,
//!   bytes 3..5 = NV capabilities (big-endian), bytes 5..7 = extended caps.
//! - `getClusterInfo(cluster)` -> request `[cluster, 0xFF, 0x00]`; reply byte 0
//!   = index, bytes 2..4 = location id (big-endian), byte 4 = effect count,
//!   byte 5 = persistency capabilities.
//! - `getEffectInfo(cluster, idx)` -> request `[cluster, idx, 0x00]`; reply
//!   bytes 0/1 = cluster/effect index, bytes 2..4 = effect id, bytes 4..6 =
//!   capabilities, bytes 6..8 = period (all big-endian).
//! - `setClusterEffect(cluster, effectIndex, params)` -> function 1
//!   (request byte 0x10).
//! - `manageSwControl(enabled)` -> function 5 (request byte 0x50).

use lxhub_core::LightingEffect;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::led::{LED_ENCODED_LEN, encode_effect};
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8071;

const FN_GET_INFO: u8 = 0x00;
const FN_SET_CLUSTER_EFFECT: u8 = 0x01;
const FN_SET_SW_CONTROL: u8 = 0x05;

/// Selects the device-wide info query (all clusters).
const INDEX_ALL: u8 = 0xFF;
/// Selects the "general" type-of-info reply.
const TOI_GENERAL: u8 = 0x00;

/// Reply of the device-wide `getInfo()` query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbEffectsInfo {
    pub cluster_count: u8,
    pub nv_capabilities: u16,
    pub ext_capabilities: u16,
}

/// Reply of the per-cluster `getClusterInfo()` query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbClusterInfo {
    pub index: u8,
    pub location: u16,
    pub effect_count: u8,
    pub persistency_capabilities: u8,
}

/// Reply of the per-effect `getEffectInfo()` query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbEffectInfo {
    pub cluster: u8,
    pub effect_index: u8,
    pub effect_id: u16,
    pub capabilities: u16,
    pub period_ms: u16,
}

/// Handler namespace for feature 0x8071.
pub struct RgbEffects;

impl RgbEffects {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getInfo()` – the device-wide RGB effects overview.
    pub fn get_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<RgbEffectsInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_INFO,
            &[INDEX_ALL, INDEX_ALL, TOI_GENERAL],
        )?;
        let params = reply.params();
        require_params(params, 7, "RgbEffects.getInfo")?;
        Ok(RgbEffectsInfo {
            cluster_count: params[2],
            nv_capabilities: be_u16(params, 3)?,
            ext_capabilities: be_u16(params, 5)?,
        })
    }

    /// `getClusterInfo(cluster)`.
    pub fn get_cluster_info<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
    ) -> Result<RgbClusterInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_INFO,
            &[cluster, INDEX_ALL, TOI_GENERAL],
        )?;
        let params = reply.params();
        require_params(params, 6, "RgbEffects.getClusterInfo")?;
        Ok(RgbClusterInfo {
            index: params[0],
            location: be_u16(params, 2)?,
            effect_count: params[4],
            persistency_capabilities: params[5],
        })
    }

    /// `getEffectInfo(cluster, effect_index)`.
    pub fn get_effect_info<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        effect_index: u8,
    ) -> Result<RgbEffectInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_INFO,
            &[cluster, effect_index, TOI_GENERAL],
        )?;
        let params = reply.params();
        require_params(params, 8, "RgbEffects.getEffectInfo")?;
        Ok(RgbEffectInfo {
            cluster: params[0],
            effect_index: params[1],
            effect_id: be_u16(params, 2)?,
            capabilities: be_u16(params, 4)?,
            period_ms: be_u16(params, 6)?,
        })
    }

    /// `setClusterEffect(cluster, effectIndex, params)` using the 10-byte
    /// effect parameter block (the 0x8070 LED record without its leading mode
    /// byte).
    pub fn set_cluster_effect<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        effect_index: u8,
        effect: &LightingEffect,
    ) -> Result<(), HidppError> {
        let encoded = encode_effect(effect);
        let mut params = [0u8; 2 + (LED_ENCODED_LEN - 1)];
        params[0] = cluster;
        params[1] = effect_index;
        params[2..].copy_from_slice(&encoded[1..LED_ENCODED_LEN]);
        client.request_feature(FEATURE_ID, FN_SET_CLUSTER_EFFECT, &params)?;
        Ok(())
    }

    /// `manageSwControl(enabled)` – hands RGB cluster control to the host.
    pub fn set_sw_control<T: Transport>(
        client: &mut HidppClient<T>,
        enabled: bool,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_SW_CONTROL, &[u8::from(enabled)])?;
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
    fn parses_info_cluster_and_effect_replies() {
        let mut client = client(|req| {
            let params = req.params();
            match (params.first(), params.get(1)) {
                (Some(0xFF), Some(0xFF)) => req.reply(&[0xFF, 0xFF, 2, 0x00, 0x01, 0x00, 0x03]),
                (Some(1), Some(0xFF)) => req.reply(&[1, 0xFF, 0x00, 0x03, 4, 0x05]),
                (Some(1), Some(2)) => req.reply(&[1, 2, 0x00, 0x0A, 0x00, 0x01, 0x0F, 0xA0]),
                _ => Err(HidppError::InvalidData("unexpected query".into())),
            }
        });

        let info = RgbEffects::get_info(&mut client).unwrap();
        assert_eq!(info.cluster_count, 2);
        assert_eq!(info.nv_capabilities, 0x0001);
        assert_eq!(info.ext_capabilities, 0x0003);

        let cluster = RgbEffects::get_cluster_info(&mut client, 1).unwrap();
        assert_eq!(cluster.index, 1);
        assert_eq!(cluster.location, 3);
        assert_eq!(cluster.effect_count, 4);
        assert_eq!(cluster.persistency_capabilities, 5);

        let effect = RgbEffects::get_effect_info(&mut client, 1, 2).unwrap();
        assert_eq!(effect.effect_id, 0x000A);
        assert_eq!(effect.capabilities, 0x0001);
        assert_eq!(effect.period_ms, 0x0FA0);
    }

    #[test]
    fn set_cluster_effect_encodes_ten_byte_block() {
        let mut client = client(|req| req.reply(&[]));
        let effect = LightingEffect::Static(RgbColor::new(34, 211, 238));
        RgbEffects::set_cluster_effect(&mut client, 3, 1, &effect).unwrap();

        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), FN_SET_CLUSTER_EFFECT);
        assert_eq!(request.params()[0], 3);
        assert_eq!(request.params()[1], 1);
        // The 10-byte block drops the leading mode byte of the 0x8070 record.
        assert_eq!(&request.params()[2..5], &[34, 211, 238]);
        // The 10-byte block occupies params[2..12]; the long report pads the rest.
        assert_eq!(&request.params()[5..12], &[0u8; 7]);
        assert_eq!(&request.params()[12..16], &[0u8; 4]);
    }

    #[test]
    fn set_sw_control_writes_flag() {
        let mut client = client(|req| req.reply(&[]));
        RgbEffects::set_sw_control(&mut client, true).unwrap();
        assert_eq!(client.transport().last_written().unwrap().params()[0], 1);
        RgbEffects::set_sw_control(&mut client, false).unwrap();
        assert_eq!(client.transport().last_written().unwrap().params()[0], 0);
    }
}

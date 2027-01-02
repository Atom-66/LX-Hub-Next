//! HID++ 2.0 feature 0x0003 – DeviceInformation.
//!
//! Used to read the device unit ID, a four-byte value that tells apart two
//! physical devices that share one transport route (for example two mice
//! paired into the same receiver slot at different times). The layout was
//! cross-checked against OpenLogi's `DeviceInformationFeature` (MIT/Apache-2.0,
//! Copyright 2026 AprilNEA):
//!
//! - 0 `getDeviceInfo()` -> long reply: byte 0 entity count, bytes 1..5 the
//!   unique unit ID, byte 6 transport bitfield, bytes 7..13 application PIDs,
//!   byte 13 extended model ID, byte 14 capabilities.
//!
//! Feature version 1 introduced the unit ID; older firmware always reports
//! zeros, which simply never distinguishes two units.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x0003;

const FN_GET_DEVICE_INFO: u8 = 0;

/// Reply of `getDeviceInfo()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInformation {
    pub entity_count: u8,
    /// Four-byte random unit identifier (all zeros on feature version 0).
    pub unit_id: [u8; 4],
}

/// Handler namespace for feature 0x0003.
pub struct DeviceInfo;

impl DeviceInfo {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getDeviceInfo()`. Replies shorter than the unit-ID field are
    /// zero-padded like OpenLogi's decoder, so a firmware with a short reply
    /// yields the all-zero unit ID instead of failing the read.
    pub fn get_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<DeviceInformation, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_DEVICE_INFO, &[0, 0, 0])?;
        let params = reply.params();
        let mut payload = [0u8; 16];
        let take = params.len().min(payload.len());
        payload[..take].copy_from_slice(&params[..take]);
        Ok(DeviceInformation {
            entity_count: payload[0],
            unit_id: [payload[1], payload[2], payload[3], payload[4]],
        })
    }

    /// Reads the device's unit ID, or `Ok(None)` when the device does not
    /// expose `DeviceInformation` (0x0003) at all.
    pub fn unit_id<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<Option<[u8; 4]>, HidppError> {
        if !client.features().contains(FEATURE_ID) {
            return Ok(None);
        }
        Ok(Some(Self::get_info(client)?.unit_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;

    #[test]
    fn reads_unit_id_and_entity_count() {
        let mut client = HidppClient::new(
            MockTransport::new(|req: &Report| {
                assert_eq!(req.function_id(), FN_GET_DEVICE_INFO);
                req.reply_long(&[2, 0xDE, 0xAD, 0xBE, 0xEF, 0x08])
            }),
            DEVICE_INDEX_DIRECT,
        );
        client.features_mut().insert_version(FEATURE_ID, 4, 1);
        let info = DeviceInfo::get_info(&mut client).unwrap();
        assert_eq!(info.entity_count, 2);
        assert_eq!(info.unit_id, [0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(
            DeviceInfo::unit_id(&mut client).unwrap(),
            Some([0xDE, 0xAD, 0xBE, 0xEF])
        );
    }

    #[test]
    fn missing_feature_returns_none_without_sending_requests() {
        let mut client = HidppClient::new(
            MockTransport::new(|_req: &Report| {
                Err(HidppError::InvalidData("no request expected".into()))
            }),
            DEVICE_INDEX_DIRECT,
        );
        assert_eq!(DeviceInfo::unit_id(&mut client).unwrap(), None);
        assert!(client.transport().written().is_empty());
    }

    #[test]
    fn short_reply_zero_pads_the_unit_id() {
        let mut client = HidppClient::new(
            MockTransport::new(|req: &Report| req.reply_short(&[3, 0x01])),
            DEVICE_INDEX_DIRECT,
        );
        client.features_mut().insert_version(FEATURE_ID, 4, 1);
        let info = DeviceInfo::get_info(&mut client).unwrap();
        assert_eq!(info.entity_count, 3);
        assert_eq!(info.unit_id, [0x01, 0, 0, 0]);
    }
}

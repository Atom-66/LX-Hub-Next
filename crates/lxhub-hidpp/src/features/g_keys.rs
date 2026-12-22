//! HID++ 2.0 feature 0x8010 – Gkey (dedicated G-keys).
//!
//! Functions: 0 `getCapabilities()` -> byte 0 = number of G-keys, byte 1 =
//! flags; 1 `getKeyState(key)` -> byte 0 = state (0 unpressed, 1 pressed);
//! 2 `setKeyState(key, state)`.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8010;

const FN_GET_CAPABILITIES: u8 = 0x00;
const FN_GET_KEY_STATE: u8 = 0x01;
const FN_SET_KEY_STATE: u8 = 0x02;

/// Reply of `getCapabilities()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GKeyCapabilities {
    pub key_count: u8,
    pub flags: u8,
}

/// Handler namespace for feature 0x8010.
pub struct GKey;

impl GKey {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getCapabilities()`.
    pub fn capabilities<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<GKeyCapabilities, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CAPABILITIES, &[])?;
        let params = reply.params();
        require_params(params, 2, "GKey.getCapabilities")?;
        Ok(GKeyCapabilities {
            key_count: params[0],
            flags: params[1],
        })
    }

    /// `getKeyState(key)`.
    pub fn key_state<T: Transport>(
        client: &mut HidppClient<T>,
        key: u8,
    ) -> Result<bool, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_KEY_STATE, &[key])?;
        let params = reply.params();
        require_params(params, 1, "GKey.getKeyState")?;
        Ok(params[0] != 0)
    }

    /// `setKeyState(key, state)`.
    pub fn set_key_state<T: Transport>(
        client: &mut HidppClient<T>,
        key: u8,
        pressed: bool,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_KEY_STATE, &[key, u8::from(pressed)])?;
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
        client.features_mut().insert(FEATURE_ID, 8);
        client
    }

    #[test]
    fn parses_capabilities_and_key_state() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_CAPABILITIES => req.reply(&[5, 0x00]),
            FN_GET_KEY_STATE => {
                assert_eq!(req.params()[0], 2);
                req.reply(&[1])
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let caps = GKey::capabilities(&mut client).unwrap();
        assert_eq!(caps.key_count, 5);
        assert_eq!(caps.flags, 0);
        assert!(GKey::key_state(&mut client, 2).unwrap());
    }

    #[test]
    fn set_key_state_writes_index_and_state() {
        let mut client = client(|req| req.reply(&[]));
        GKey::set_key_state(&mut client, 3, true).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), FN_SET_KEY_STATE);
        assert_eq!(&request.params()[..2], &[3, 1]);
        GKey::set_key_state(&mut client, 3, false).unwrap();
        assert_eq!(
            &client.transport().last_written().unwrap().params()[..2],
            &[3, 0]
        );
    }
}

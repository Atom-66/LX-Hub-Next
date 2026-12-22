//! HID++ 2.0 feature 0x2121 – HiResWheel.
//!
//! Functions: 0 `getCapabilities()` -> byte 0 = number of supported wheel modes,
//! byte 1 = flags (0x08 invert supported, 0x04 ratchet switch supported);
//! 1 `getMode()` -> byte 0 = wheel mode bitmask (bit0 target, bit1 hi-res,
//! bit2 invert); 2 `setMode(wheelMode)`; 3 `getRatchetMode()` -> byte 0
//! bit0 = ratchet engaged.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x2121;

const FN_GET_CAPABILITIES: u8 = 0x00;
const FN_GET_MODE: u8 = 0x01;
const FN_SET_MODE: u8 = 0x02;
const FN_GET_RATCHET: u8 = 0x03;

pub const CAP_INVERT: u8 = 0x08;
pub const CAP_RATCHET_SWITCH: u8 = 0x04;

pub const MODE_TARGET: u8 = 0x01;
pub const MODE_HI_RES: u8 = 0x02;
pub const MODE_INVERT: u8 = 0x04;

/// Capabilities reported by `getCapabilities()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HiResWheelCapabilities {
    pub mode_count: u8,
    pub flags: u8,
}

impl HiResWheelCapabilities {
    pub fn supports_invert(&self) -> bool {
        self.flags & CAP_INVERT != 0
    }

    pub fn supports_ratchet_switch(&self) -> bool {
        self.flags & CAP_RATCHET_SWITCH != 0
    }
}

/// Wheel mode bitmask wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HiResWheelMode {
    pub target: bool,
    pub hi_res: bool,
    pub inverted: bool,
}

impl HiResWheelMode {
    pub fn from_byte(value: u8) -> Self {
        Self {
            target: value & MODE_TARGET != 0,
            hi_res: value & MODE_HI_RES != 0,
            inverted: value & MODE_INVERT != 0,
        }
    }

    pub fn as_byte(self) -> u8 {
        let mut value = 0;
        if self.target {
            value |= MODE_TARGET;
        }
        if self.hi_res {
            value |= MODE_HI_RES;
        }
        if self.inverted {
            value |= MODE_INVERT;
        }
        value
    }
}

/// Handler namespace for feature 0x2121.
pub struct HiResWheel;

impl HiResWheel {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getCapabilities()`.
    pub fn capabilities<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<HiResWheelCapabilities, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CAPABILITIES, &[])?;
        let params = reply.params();
        require_params(params, 2, "HiResWheel.getCapabilities")?;
        Ok(HiResWheelCapabilities {
            mode_count: params[0],
            flags: params[1],
        })
    }

    /// `getMode()`.
    pub fn mode<T: Transport>(client: &mut HidppClient<T>) -> Result<HiResWheelMode, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_MODE, &[])?;
        let params = reply.params();
        require_params(params, 1, "HiResWheel.getMode")?;
        Ok(HiResWheelMode::from_byte(params[0]))
    }

    /// `setMode(wheelMode)`.
    pub fn set_mode<T: Transport>(
        client: &mut HidppClient<T>,
        mode: HiResWheelMode,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_MODE, &[mode.as_byte()])?;
        Ok(())
    }

    /// `getRatchetMode()` – whether the wheel is currently ratcheted.
    pub fn ratchet<T: Transport>(client: &mut HidppClient<T>) -> Result<bool, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_RATCHET, &[])?;
        let params = reply.params();
        require_params(params, 1, "HiResWheel.getRatchetMode")?;
        Ok(params[0] & 0x01 != 0)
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
        client.features_mut().insert(FEATURE_ID, 9);
        client
    }

    #[test]
    fn parses_capabilities_mode_and_ratchet() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_CAPABILITIES => req.reply(&[0x02, CAP_INVERT | CAP_RATCHET_SWITCH]),
            FN_GET_MODE => req.reply(&[MODE_TARGET | MODE_HI_RES]),
            FN_GET_RATCHET => req.reply(&[1]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });

        let caps = HiResWheel::capabilities(&mut client).unwrap();
        assert_eq!(caps.mode_count, 2);
        assert!(caps.supports_invert());
        assert!(caps.supports_ratchet_switch());

        let mode = HiResWheel::mode(&mut client).unwrap();
        assert!(mode.target);
        assert!(mode.hi_res);
        assert!(!mode.inverted);

        assert!(HiResWheel::ratchet(&mut client).unwrap());
    }

    #[test]
    fn set_mode_encodes_bitmask() {
        let mut client = client(|req| req.reply(&[]));
        let mode = HiResWheelMode {
            target: true,
            hi_res: true,
            inverted: true,
        };
        HiResWheel::set_mode(&mut client, mode).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.params()[0], MODE_TARGET | MODE_HI_RES | MODE_INVERT);
    }

    #[test]
    fn mode_byte_round_trips() {
        for byte in 0u8..8 {
            assert_eq!(HiResWheelMode::from_byte(byte).as_byte(), byte);
        }
    }
}

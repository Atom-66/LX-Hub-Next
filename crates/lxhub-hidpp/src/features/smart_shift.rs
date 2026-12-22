//! HID++ 2.0 features 0x2110 SmartShift and 0x2111 SmartShiftEnhanced.
//!
//! SmartShift (0x2110): function 0 `get()` -> `[mode, threshold]`; function 1
//! `set(mode, threshold)` -> `[mode, threshold]`. Mode `0` = SmartShift
//! (adaptive ratchet), `1` = Freespin, `2` = Ratchet.
//!
//! SmartShiftEnhanced (0x2111): function 0 `getCapabilities()` -> `[caps]`
//! (bit0 = tunable torque), function 1 `get()` and function 2
//! `set(mode, threshold)` use the same byte layout as 0x2110.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x2110;
pub const FEATURE_ID_ENHANCED: u16 = 0x2111;

const FN_GET: u8 = 0x00;
const FN_SET: u8 = 0x01;

const FN_ENH_CAPABILITIES: u8 = 0x00;
const FN_ENH_GET: u8 = 0x01;
const FN_ENH_SET: u8 = 0x02;

/// Enhanced capability bit advertising tunable SmartShift torque.
pub const ENH_CAP_TUNABLE_TORQUE: u8 = 0x01;

/// SmartShift operating mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartShiftMode {
    /// Adaptive ratchet: firmware engages the ratchet above the threshold.
    SmartShift,
    /// Free-spinning wheel.
    Freespin,
    /// Ratcheted wheel.
    Ratchet,
}

impl SmartShiftMode {
    pub const fn as_byte(self) -> u8 {
        match self {
            SmartShiftMode::SmartShift => 0,
            SmartShiftMode::Freespin => 1,
            SmartShiftMode::Ratchet => 2,
        }
    }

    pub const fn from_byte(value: u8) -> Self {
        match value {
            1 => SmartShiftMode::Freespin,
            2 => SmartShiftMode::Ratchet,
            _ => SmartShiftMode::SmartShift,
        }
    }
}

/// Mode plus SmartShift threshold (0..=50, higher = ratchet engages sooner).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmartShiftState {
    pub mode: SmartShiftMode,
    pub threshold: u8,
}

/// Handler namespace for feature 0x2110.
pub struct SmartShift;

impl SmartShift {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `get()` – current mode and threshold.
    pub fn get<T: Transport>(client: &mut HidppClient<T>) -> Result<SmartShiftState, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET, &[])?;
        let params = reply.params();
        require_params(params, 2, "SmartShift.get")?;
        Ok(SmartShiftState {
            mode: SmartShiftMode::from_byte(params[0]),
            threshold: params[1],
        })
    }

    /// `set(mode, threshold)`.
    pub fn set<T: Transport>(
        client: &mut HidppClient<T>,
        state: SmartShiftState,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET, &[state.mode.as_byte(), state.threshold])?;
        Ok(())
    }
}

/// Handler namespace for feature 0x2111 (SmartShiftEnhanced).
pub struct SmartShiftEnhanced;

impl SmartShiftEnhanced {
    pub const FEATURE_ID: u16 = FEATURE_ID_ENHANCED;

    /// `getCapabilities()` – returns the raw capability byte.
    pub fn capabilities<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature(FEATURE_ID_ENHANCED, FN_ENH_CAPABILITIES, &[])?;
        let params = reply.params();
        require_params(params, 1, "SmartShiftEnhanced.getCapabilities")?;
        Ok(params[0])
    }

    /// `get()` – current mode and threshold.
    pub fn get<T: Transport>(client: &mut HidppClient<T>) -> Result<SmartShiftState, HidppError> {
        let reply = client.request_feature(FEATURE_ID_ENHANCED, FN_ENH_GET, &[])?;
        let params = reply.params();
        require_params(params, 2, "SmartShiftEnhanced.get")?;
        Ok(SmartShiftState {
            mode: SmartShiftMode::from_byte(params[0]),
            threshold: params[1],
        })
    }

    /// `set(mode, threshold)`.
    pub fn set<T: Transport>(
        client: &mut HidppClient<T>,
        state: SmartShiftState,
    ) -> Result<(), HidppError> {
        client.request_feature(
            FEATURE_ID_ENHANCED,
            FN_ENH_SET,
            &[state.mode.as_byte(), state.threshold],
        )?;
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
        client.features_mut().insert(FEATURE_ID, 6);
        client.features_mut().insert(FEATURE_ID_ENHANCED, 7);
        client
    }

    #[test]
    fn smart_shift_get_and_set() {
        let mut client = client(|req| match req.function_id() {
            FN_GET => req.reply(&[1, 50]),
            FN_SET => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });

        let state = SmartShift::get(&mut client).unwrap();
        assert_eq!(state.mode, SmartShiftMode::Freespin);
        assert_eq!(state.threshold, 50);

        SmartShift::set(
            &mut client,
            SmartShiftState {
                mode: SmartShiftMode::SmartShift,
                threshold: 60,
            },
        )
        .unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(&request.params()[..2], &[0, 60]);
    }

    #[test]
    fn enhanced_capabilities_get_and_set() {
        let mut client = client(|req| match req.function_id() {
            FN_ENH_CAPABILITIES => req.reply(&[ENH_CAP_TUNABLE_TORQUE]),
            FN_ENH_GET => req.reply(&[2, 30]),
            FN_ENH_SET => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });

        let caps = SmartShiftEnhanced::capabilities(&mut client).unwrap();
        assert_eq!(caps & ENH_CAP_TUNABLE_TORQUE, ENH_CAP_TUNABLE_TORQUE);

        let state = SmartShiftEnhanced::get(&mut client).unwrap();
        assert_eq!(state.mode, SmartShiftMode::Ratchet);
        assert_eq!(state.threshold, 30);

        SmartShiftEnhanced::set(&mut client, state).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(&request.params()[..2], &[2, 30]);
    }

    #[test]
    fn mode_byte_mapping_round_trips() {
        for mode in [
            SmartShiftMode::SmartShift,
            SmartShiftMode::Freespin,
            SmartShiftMode::Ratchet,
        ] {
            assert_eq!(SmartShiftMode::from_byte(mode.as_byte()), mode);
        }
        assert_eq!(SmartShiftMode::from_byte(9), SmartShiftMode::SmartShift);
    }
}

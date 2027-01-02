//! HID++ 2.0 feature 0x8040 – BrightnessControl.
//!
//! Lets the host set a device's brightness (and, on devices advertising the
//! capability, illumination) directly instead of scaling RGB colour values.
//! The wire layout was cross-checked against OpenLogi's `BrightnessControl`
//! implementation (MIT/Apache-2.0, Copyright 2026 AprilNEA):
//!
//! - 0 `getInfo()` -> reply: bytes 0..2 max brightness (BE), byte 2 low byte
//!   of the step count, byte 3 capability bits, bytes 4..6 min brightness (BE),
//!   byte 6 high byte of the step count (BE `[payload[6], payload[2]]`).
//! - 1 `getBrightness()` -> reply: bytes 0..2 current brightness (BE).
//! - 2 `setBrightness(brightness)` -> request `[hi, lo, 0]`.
//! - 3 `getIllumination()` -> reply byte 0 bit 0 = illumination enabled.
//! - 4 `setIllumination(enabled)` -> request `[enabled, 0, 0]`.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8040;

const FN_GET_INFO: u8 = 0;
const FN_GET_BRIGHTNESS: u8 = 1;
const FN_SET_BRIGHTNESS: u8 = 2;
const FN_GET_ILLUMINATION: u8 = 3;
const FN_SET_ILLUMINATION: u8 = 4;

/// Capability bits reported by `getInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BrightnessCapabilities(pub u8);

impl BrightnessCapabilities {
    /// Hardware can change brightness directly.
    pub const HARDWARE_BRIGHTNESS: u8 = 1 << 0;
    /// The device emits brightness or illumination change events.
    pub const EVENTS: u8 = 1 << 1;
    /// Illumination can be queried and controlled separately.
    pub const ILLUMINATION: u8 = 1 << 2;
    /// Hardware can toggle illumination on and off directly.
    pub const HARDWARE_ON_OFF: u8 = 1 << 3;
    /// Brightness is transient and not persisted by the device.
    pub const TRANSIENT: u8 = 1 << 4;

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn contains(self, flag: u8) -> bool {
        self.0 & flag != 0
    }
}

/// Brightness range and capability information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrightnessInfo {
    pub min_brightness: u16,
    pub max_brightness: u16,
    pub steps: u16,
    pub capabilities: BrightnessCapabilities,
}

impl BrightnessInfo {
    pub fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 7, "BrightnessControl.getInfo")?;
        Ok(Self {
            max_brightness: u16::from_be_bytes([payload[0], payload[1]]),
            steps: u16::from_be_bytes([payload[6], payload[2]]),
            capabilities: BrightnessCapabilities(payload[3]),
            min_brightness: u16::from_be_bytes([payload[4], payload[5]]),
        })
    }

    /// `false` when the reported range cannot be scaled (max <= min).
    pub fn has_range(&self) -> bool {
        self.max_brightness > self.min_brightness
    }
}

/// Handler namespace for feature 0x8040.
pub struct BrightnessControl;

impl BrightnessControl {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    pub fn has_feature<T: Transport>(client: &HidppClient<T>) -> bool {
        client.features().contains(FEATURE_ID)
    }

    pub fn get_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BrightnessInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_INFO, &[0, 0, 0])?;
        BrightnessInfo::from_payload(reply.params())
    }

    pub fn get_brightness<T: Transport>(client: &mut HidppClient<T>) -> Result<u16, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_BRIGHTNESS, &[0, 0, 0])?;
        let params = reply.params();
        require_params(params, 2, "BrightnessControl.getBrightness")?;
        Ok(u16::from_be_bytes([params[0], params[1]]))
    }

    pub fn set_brightness<T: Transport>(
        client: &mut HidppClient<T>,
        brightness: u16,
    ) -> Result<(), HidppError> {
        let [hi, lo] = brightness.to_be_bytes();
        client.request_feature(FEATURE_ID, FN_SET_BRIGHTNESS, &[hi, lo, 0])?;
        Ok(())
    }

    pub fn get_illumination<T: Transport>(client: &mut HidppClient<T>) -> Result<bool, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_ILLUMINATION, &[0, 0, 0])?;
        let params = reply.params();
        require_params(params, 1, "BrightnessControl.getIllumination")?;
        Ok(params[0] & 1 != 0)
    }

    pub fn set_illumination<T: Transport>(
        client: &mut HidppClient<T>,
        enabled: bool,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_ILLUMINATION, &[u8::from(enabled), 0, 0])?;
        Ok(())
    }
}

/// Maps a percentage `0..=100` into the device's `min..=max` brightness scale.
pub fn percent_to_brightness(percent: u8, min: u16, max: u16) -> u16 {
    if max <= min {
        return min;
    }
    let span = u32::from(max - min);
    let offset = (span * u32::from(percent.min(100)) + 50) / 100;
    min + offset as u16
}

/// Maps a raw device brightness value back to a `0..=100` percentage.
pub fn brightness_to_percent(value: u16, min: u16, max: u16) -> u8 {
    if max <= min {
        return 0;
    }
    let value = value.clamp(min, max);
    let span = u32::from(max - min);
    let offset = u32::from(value - min);
    ((offset * 100 + span / 2) / span).min(100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn parses_split_steps_field() {
        let mut payload = [0u8; 16];
        payload[0..=1].copy_from_slice(&1000u16.to_be_bytes());
        payload[2] = 0x34;
        payload[3] = BrightnessCapabilities::ILLUMINATION;
        payload[4..=5].copy_from_slice(&10u16.to_be_bytes());
        payload[6] = 0x12;

        let info = BrightnessInfo::from_payload(&payload).unwrap();
        assert_eq!(info.min_brightness, 10);
        assert_eq!(info.max_brightness, 1000);
        assert_eq!(info.steps, 0x1234);
        assert!(
            info.capabilities
                .contains(BrightnessCapabilities::ILLUMINATION)
        );
        assert!(info.has_range());
    }

    #[test]
    fn reads_and_writes_brightness_and_illumination_over_the_wire() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_INFO => {
                let mut payload = [0u8; 16];
                payload[0..=1].copy_from_slice(&1000u16.to_be_bytes());
                payload[2] = 0x10;
                payload[3] = BrightnessCapabilities::HARDWARE_BRIGHTNESS
                    | BrightnessCapabilities::ILLUMINATION;
                payload[4..=5].copy_from_slice(&0u16.to_be_bytes());
                payload[6] = 0x00;
                req.reply_long(&payload)
            }
            FN_GET_BRIGHTNESS => req.reply(&[0x01, 0xF4]), // 500
            FN_SET_BRIGHTNESS => req.reply(&[]),
            FN_GET_ILLUMINATION => req.reply(&[1]),
            FN_SET_ILLUMINATION => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let info = BrightnessControl::get_info(&mut client).unwrap();
        assert_eq!(info.max_brightness, 1000);
        assert_eq!(info.steps, 0x0010);
        assert!(
            !info
                .capabilities
                .contains(BrightnessCapabilities::HARDWARE_ON_OFF)
        );
        assert_eq!(BrightnessControl::get_brightness(&mut client).unwrap(), 500);
        BrightnessControl::set_brightness(&mut client, 750).unwrap();
        assert_eq!(
            &client.transport().last_written().unwrap().params()[..3],
            &[0x02, 0xEE, 0]
        );
        assert!(BrightnessControl::get_illumination(&mut client).unwrap());
        BrightnessControl::set_illumination(&mut client, false).unwrap();
        assert_eq!(
            &client.transport().last_written().unwrap().params()[..3],
            &[0, 0, 0]
        );
    }

    #[test]
    fn percent_and_raw_brightness_round_trip() {
        assert_eq!(percent_to_brightness(0, 10, 1010), 10);
        assert_eq!(percent_to_brightness(100, 10, 1010), 1010);
        assert_eq!(percent_to_brightness(50, 10, 1010), 510);
        assert_eq!(brightness_to_percent(10, 10, 1010), 0);
        assert_eq!(brightness_to_percent(1010, 10, 1010), 100);
        assert_eq!(brightness_to_percent(510, 10, 1010), 50);
        assert_eq!(percent_to_brightness(50, 5, 5), 5);
        assert_eq!(brightness_to_percent(5, 5, 5), 0);
    }
}

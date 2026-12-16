//! HID++ feature handlers. Each feature lives in its own module and exposes
//! associated functions operating on a [`crate::client::HidppClient`].

pub mod battery;
pub mod color_led;
pub mod device_name;
pub mod dpi;
pub mod fw_version;
pub mod onboard;
pub mod report_rate;

pub use battery::{BatteryCapabilities, BatteryLevel, BatteryStatus, ChargeState, UnifiedBattery};
pub use color_led::{ColorLedEffects, LedInfo, ZoneEffectInfo, ZoneInfo};
pub use device_name::{DeviceName, DeviceType};
pub use dpi::{AdjustableDpi, SensorDpi};
pub use fw_version::{DeviceFwVersion, FirmwareInfo, FirmwareKind};
pub use onboard::{CurrentProfile, OnboardMode, OnboardProfiles, ProfilesDesc};
pub use report_rate::ReportRate;

use crate::error::HidppError;

/// Fails with [`HidppError::InvalidData`] when a reply carries fewer than
/// `required` parameter bytes.
pub(crate) fn require_params(
    params: &[u8],
    required: usize,
    context: &str,
) -> Result<(), HidppError> {
    if params.len() < required {
        return Err(HidppError::InvalidData(format!(
            "{context} reply has {} parameter bytes, expected at least {required}",
            params.len()
        )));
    }
    Ok(())
}

/// Reads a big-endian `u16` at `offset` from a reply.
pub(crate) fn be_u16(params: &[u8], offset: usize) -> Result<u16, HidppError> {
    let bytes = params.get(offset..offset + 2).ok_or_else(|| {
        HidppError::InvalidData(format!("reply too short for big-endian u16 at offset {offset}"))
    })?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

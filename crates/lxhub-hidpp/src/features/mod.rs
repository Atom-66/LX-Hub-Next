//! HID++ feature handlers. Each feature lives in its own module and exposes
//! associated functions operating on a [`crate::client::HidppClient`].

pub mod backlight;
pub mod battery;
pub mod brightness_control;
pub mod color_led;
pub mod device_information;
pub mod device_name;
pub mod dpi;
pub mod extended_dpi;
pub mod fw_version;
pub mod g_keys;
pub mod game_mode;
pub mod hi_res_wheel;
pub mod m_keys;
pub mod onboard;
pub mod per_key_illumination;
pub mod per_key_legacy;
pub mod report_rate;
pub mod reprog_controls;
pub mod rgb_effects;
pub mod smart_shift;

pub use backlight::{
    Backlight, BacklightChange, BacklightControlMode, BacklightReadout, BacklightSettings,
    BacklightState,
};
pub use battery::{BatteryCapabilities, BatteryLevel, BatteryStatus, ChargeState, UnifiedBattery};
pub use brightness_control::{
    BrightnessCapabilities, BrightnessControl, BrightnessInfo,
};
pub use device_information::{DeviceInfo, DeviceInformation};
pub use color_led::{
    ColorLedEffects, EffectSettings, LedInfo, Persistence as LedPersistence, SwControl,
    ZoneEffectInfo, ZoneInfo,
};
pub use device_name::{DeviceName, DeviceType};
pub use dpi::{AdjustableDpi, SensorDpi};
pub use extended_dpi::{
    DpiSensorCaps, ExtendedAdjustableDpi, ExtendedDpiRange, ExtendedDpiReading, SensorDpiWrite,
};
pub use fw_version::{DeviceFwVersion, FirmwareInfo, FirmwareKind};
pub use g_keys::{GKey, GKeyCapabilities};
pub use game_mode::{GameMode, GameModeState};
pub use hi_res_wheel::{HiResWheel, HiResWheelCapabilities, HiResWheelMode};
pub use m_keys::{MKey, MKeyCapabilities};
pub use onboard::{CurrentProfile, OnboardOperatingMode, OnboardProfiles, ProfilesDesc};
pub use per_key_illumination::PerKeyIllumination;
pub use per_key_legacy::PerKeyLegacy;
pub use report_rate::{ConnectionType, ExtendedReportRate, ReportRate};
pub use reprog_controls::{
    ControlCapabilities, ControlRow, ReportingState, ReportingChange, ControlNumber, ReprogControls,
};
pub use rgb_effects::{RgbClusterInfo, RgbEffectInfo, RgbEffects, RgbEffectsInfo};
pub use smart_shift::{SmartShift, SmartShiftEnhanced, SmartShiftMode, SmartShiftState};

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
        HidppError::InvalidData(format!(
            "reply too short for big-endian u16 at offset {offset}"
        ))
    })?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}
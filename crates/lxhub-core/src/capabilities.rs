//! Hardware capability reporting for a device.

use serde::{Deserialize, Serialize};

use crate::{AudioCapabilities, DeviceCategory, DpiRange, KeyboardCapabilities, PollingRate};

/// What a device can actually do. Consumers must hide UI for capabilities that
/// are absent rather than faking them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    /// Product category driving navigation; defaults to a mouse.
    #[serde(default)]
    pub category: DeviceCategory,
    pub dpi: DpiRange,
    #[serde(default)]
    pub polling_rates: Vec<PollingRate>,
    pub rgb_zones: u8,
    pub has_battery: bool,
    pub onboard_profiles: u8,
    /// Number of physical, user-assignable buttons, not profile-storage slots.
    pub button_count: u8,
    pub has_gshift: bool,
    #[serde(default)]
    pub has_smartshift: bool,
    /// Whether the device exposes HID++ BrightnessControl (0x8040). Probed
    /// live; never set by device descriptors.
    #[serde(default)]
    pub has_brightness_control: bool,
    pub max_macros: u16,
    /// Audio-only controls for headsets and microphones; `None` for mice.
    #[serde(default)]
    pub audio: Option<AudioCapabilities>,
    /// Keyboard-only controls for gaming keyboards; `None` for mice/audio.
    #[serde(default)]
    pub keyboard: Option<KeyboardCapabilities>,
}

impl Default for DeviceCapabilities {
    fn default() -> Self {
        Self {
            category: DeviceCategory::Mouse,
            dpi: DpiRange::default(),
            polling_rates: vec![
                PollingRate::Hz125,
                PollingRate::Hz250,
                PollingRate::Hz500,
                PollingRate::Hz1000,
            ],
            rgb_zones: 0,
            has_battery: false,
            onboard_profiles: 1,
            button_count: 5,
            has_gshift: false,
            has_smartshift: false,
            has_brightness_control: false,
            max_macros: 0,
            audio: None,
            keyboard: None,
        }
    }
}

impl DeviceCapabilities {
    pub fn supports_rgb(&self) -> bool {
        self.rgb_zones > 0
    }

    pub fn supports_battery(&self) -> bool {
        self.has_battery
    }

    pub fn supports_smart_shift(&self) -> bool {
        self.has_smartshift
    }

    /// Whether the device exposes hardware brightness control (0x8040).
    pub fn supports_brightness_control(&self) -> bool {
        self.has_brightness_control
    }

    pub fn supports_rate(&self, rate: PollingRate) -> bool {
        self.polling_rates.contains(&rate)
    }

    pub fn dpi_in_range(&self, dpi: u16) -> bool {
        self.dpi.contains(dpi)
    }

    /// Whether this device carries audio controls (a headset or microphone).
    pub fn supports_audio(&self) -> bool {
        self.category.is_audio() || self.audio.is_some()
    }

    /// Audio capability report, if the device is an audio device.
    pub fn audio(&self) -> Option<&AudioCapabilities> {
        self.audio.as_ref()
    }

    /// Whether this device carries keyboard controls.
    pub fn supports_keyboard(&self) -> bool {
        self.category.is_keyboard() || self.keyboard.is_some()
    }

    /// Keyboard capability report, if the device is a keyboard.
    pub fn keyboard(&self) -> Option<&KeyboardCapabilities> {
        self.keyboard.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_capabilities_hide_rgb_and_battery() {
        let caps = DeviceCapabilities::default();
        assert!(!caps.supports_rgb());
        assert!(!caps.supports_battery());
        assert!(!caps.supports_smart_shift());
        assert!(caps.supports_rate(PollingRate::Hz1000));
        assert!(!caps.supports_rate(PollingRate::Hz2000));
    }

    #[test]
    fn rgb_and_battery_flags() {
        let caps = DeviceCapabilities {
            rgb_zones: 8,
            has_battery: true,
            ..DeviceCapabilities::default()
        };
        assert!(caps.supports_rgb());
        assert!(caps.supports_battery());
    }

    #[test]
    fn smart_shift_flag() {
        let caps = DeviceCapabilities {
            has_smartshift: true,
            ..DeviceCapabilities::default()
        };
        assert!(caps.supports_smart_shift());
    }

    #[test]
    fn dpi_range_check_delegates() {
        let caps = DeviceCapabilities {
            dpi: DpiRange::new(200, 12000, 50),
            ..DeviceCapabilities::default()
        };
        assert!(caps.dpi_in_range(1600));
        assert!(!caps.dpi_in_range(100));
    }
}

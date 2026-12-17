//! Coarse device category used to drive category-aware navigation.

use serde::{Deserialize, Serialize};

/// Top-level product category of a supported device.
///
/// The GUI uses this to pick the right rail/pages instead of assuming every
/// device is a mouse. Defaults to [`DeviceCategory::Mouse`] for backward
/// compatibility with descriptors authored before multi-category support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceCategory {
    #[default]
    Mouse,
    Headset,
    Microphone,
    Keyboard,
}

impl DeviceCategory {
    /// Stable lowercase identifier shared with TOML descriptors and the UI.
    pub const fn as_str(self) -> &'static str {
        match self {
            DeviceCategory::Mouse => "mouse",
            DeviceCategory::Headset => "headset",
            DeviceCategory::Microphone => "microphone",
            DeviceCategory::Keyboard => "keyboard",
        }
    }

    /// Whether this category is an audio device (headset or microphone).
    pub const fn is_audio(self) -> bool {
        matches!(self, DeviceCategory::Headset | DeviceCategory::Microphone)
    }

    /// Whether this category is a keyboard.
    pub const fn is_keyboard(self) -> bool {
        matches!(self, DeviceCategory::Keyboard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_mouse() {
        assert_eq!(DeviceCategory::default(), DeviceCategory::Mouse);
        assert!(!DeviceCategory::Mouse.is_audio());
    }

    #[test]
    fn audio_categories_report_audio() {
        assert!(DeviceCategory::Headset.is_audio());
        assert!(DeviceCategory::Microphone.is_audio());
        assert!(!DeviceCategory::Keyboard.is_audio());
    }

    #[test]
    fn keyboard_category_reports_keyboard() {
        assert!(DeviceCategory::Keyboard.is_keyboard());
        assert!(!DeviceCategory::Mouse.is_keyboard());
        assert!(!DeviceCategory::Headset.is_keyboard());
    }

    #[test]
    fn serializes_snake_case() {
        let json = serde_json::to_string(&DeviceCategory::Microphone).unwrap();
        assert_eq!(json, "\"microphone\"");
        let back: DeviceCategory = serde_json::from_str("\"headset\"").unwrap();
        assert_eq!(back, DeviceCategory::Headset);
    }
}

//! Keyboard-specific capability model for gaming keyboards.
//!
//! Mirrors [`crate::AudioCapabilities`]: descriptor-provided static facts that
//! the UI uses to hide surfaces the hardware does not advertise, e.g. G-Keys
//! and Game Mode on boards that have neither.

use serde::{Deserialize, Serialize};

/// Physical key layout family of a keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardLayout {
    /// Full-size board with a dedicated number pad.
    #[default]
    Full,
    /// Tenkeyless board without a number pad.
    Tkl,
}

impl KeyboardLayout {
    /// Stable lowercase name shared with TOML descriptors and the UI.
    pub const fn as_str(self) -> &'static str {
        match self {
            KeyboardLayout::Full => "full",
            KeyboardLayout::Tkl => "tkl",
        }
    }
}

/// Keyboard-specific capabilities advertised by a descriptor (or probed live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeyboardCapabilities {
    /// Whether the board exposes per-key RGB (feature 0x8081) beyond the
    /// zone/cluster effects reachable through 0x8070/0x8071.
    #[serde(default)]
    pub has_per_key_rgb: bool,
    /// Whether Game Mode (feature 0x4522) can disable the Windows/Menu keys
    /// during gaming.
    #[serde(default)]
    pub has_game_mode: bool,
    /// Number of dedicated G-keys; `0` means the board has none.
    #[serde(default)]
    pub g_key_count: u8,
    /// Physical layout family (full-size vs tenkeyless).
    #[serde(default)]
    pub layout: KeyboardLayout,
    /// Whether Backlight2 (0x1982 v3+) exposes a software-selected level.
    #[serde(default)]
    pub has_backlight: bool,
}

impl KeyboardCapabilities {
    pub const fn supports_game_mode(&self) -> bool {
        self.has_game_mode
    }

    pub const fn supports_g_keys(&self) -> bool {
        self.g_key_count > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_hide_keyboard_surfaces() {
        let caps = KeyboardCapabilities::default();
        assert_eq!(caps.layout, KeyboardLayout::Full);
        assert!(!caps.has_per_key_rgb);
        assert!(!caps.supports_game_mode());
        assert!(!caps.supports_g_keys());
    }

    #[test]
    fn layout_serializes_snake_case() {
        let json = serde_json::to_string(&KeyboardLayout::Tkl).unwrap();
        assert_eq!(json, "\"tkl\"");
        let back: KeyboardLayout = serde_json::from_str("\"full\"").unwrap();
        assert_eq!(back, KeyboardLayout::Full);
    }

    #[test]
    fn game_mode_and_g_keys_flags() {
        let caps = KeyboardCapabilities {
            has_game_mode: true,
            g_key_count: 5,
            ..KeyboardCapabilities::default()
        };
        assert!(caps.supports_game_mode());
        assert!(caps.supports_g_keys());
    }

    #[test]
    fn capabilities_round_trip() {
        let caps = KeyboardCapabilities {
            has_per_key_rgb: true,
            has_game_mode: true,
            g_key_count: 5,
            layout: KeyboardLayout::Tkl,
            has_backlight: false,
        };
        let json = serde_json::to_string(&caps).unwrap();
        let back: KeyboardCapabilities = serde_json::from_str(&json).unwrap();
        assert_eq!(back, caps);
    }
}

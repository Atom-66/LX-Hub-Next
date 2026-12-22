//! RGB lighting domain types.

use serde::{Deserialize, Serialize};

/// An 8-bit RGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const BLACK: RgbColor = RgbColor { r: 0, g: 0, b: 0 };
    pub const WHITE: RgbColor = RgbColor {
        r: 255,
        g: 255,
        b: 255,
    };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

impl Default for RgbColor {
    fn default() -> Self {
        Self::BLACK
    }
}

/// A logical lighting zone exposed by a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightingZone {
    pub id: String,
    pub name: String,
    pub led_count: u8,
}

/// A lighting effect. `Custom` carries a per-LED color buffer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightingEffect {
    #[default]
    Off,
    Static(RgbColor),
    Breathing {
        color: RgbColor,
        period_ms: u16,
    },
    Cycle {
        period_ms: u16,
    },
    Wave {
        period_ms: u16,
    },
    Custom(Vec<RgbColor>),
}

/// Overall lighting state (brightness plus the active effect).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightingConfig {
    /// Brightness percent, `0..=100`.
    pub brightness: u8,
    #[serde(default)]
    pub effect: LightingEffect,
}

impl Default for LightingConfig {
    fn default() -> Self {
        Self {
            brightness: 100,
            effect: LightingEffect::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_color_defaults_to_black() {
        assert_eq!(RgbColor::default(), RgbColor { r: 0, g: 0, b: 0 });
    }

    #[test]
    fn effect_round_trips() {
        let cases = vec![
            LightingEffect::Off,
            LightingEffect::Static(RgbColor::new(34, 211, 238)),
            LightingEffect::Breathing {
                color: RgbColor::new(1, 2, 3),
                period_ms: 4000,
            },
            LightingEffect::Cycle { period_ms: 5000 },
            LightingEffect::Wave { period_ms: 3000 },
            LightingEffect::Custom(vec![RgbColor::WHITE, RgbColor::BLACK]),
        ];
        for effect in cases {
            let json = serde_json::to_string(&effect).unwrap();
            let back: LightingEffect = serde_json::from_str(&json).unwrap();
            assert_eq!(back, effect);
        }
    }

    #[test]
    fn lighting_config_defaults() {
        let cfg = LightingConfig::default();
        assert_eq!(cfg.brightness, 100);
        assert_eq!(cfg.effect, LightingEffect::Off);
    }
}

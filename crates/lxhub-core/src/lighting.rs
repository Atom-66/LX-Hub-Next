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

/// UI-level per-zone lighting setting: the unscaled colour and brightness are
/// stored separately so the UI can show and re-edit them after a restart.
/// `effect` uses the UI kind numbering: 0 off, 1 static, 2 breathing, 3 cycle,
/// 4 wave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneLightingSetting {
    pub effect: u8,
    pub color: RgbColor,
    pub brightness: u8,
    pub period_ms: u16,
}

impl ZoneLightingSetting {
    pub const DEFAULT_COLOR: RgbColor = RgbColor::new(34, 211, 238);
    pub const DEFAULT_PERIOD_MS: u16 = 4000;

    pub const fn new(effect: u8, color: RgbColor, brightness: u8, period_ms: u16) -> Self {
        Self {
            effect,
            color,
            brightness,
            period_ms,
        }
    }

    pub const fn default_static() -> Self {
        Self {
            effect: 1,
            color: Self::DEFAULT_COLOR,
            brightness: 100,
            period_ms: Self::DEFAULT_PERIOD_MS,
        }
    }

    /// Clamps every field to the values the UI and hardware accept.
    pub fn clamped(mut self) -> Self {
        self.effect = self.effect.min(4);
        self.brightness = self.brightness.min(100);
        self.period_ms = self.period_ms.max(100);
        self
    }

    /// The logical lighting effect with the unscaled colour.
    pub fn effect_value(&self) -> LightingEffect {
        let clamped = self.clamped();
        match clamped.effect {
            0 => LightingEffect::Off,
            1 => LightingEffect::Static(clamped.color),
            2 => LightingEffect::Breathing {
                color: clamped.color,
                period_ms: clamped.period_ms,
            },
            3 => LightingEffect::Cycle {
                period_ms: clamped.period_ms,
            },
            _ => LightingEffect::Wave {
                period_ms: clamped.period_ms,
            },
        }
    }

    /// The effect with brightness folded into the RGB colour, ready for the
    /// HID++ RGB features (which have no separate brightness parameter).
    pub fn hardware_effect(&self) -> LightingEffect {
        let clamped = self.clamped();
        let color = scale_color(clamped.color, clamped.brightness);
        match clamped.effect {
            0 => LightingEffect::Off,
            1 => LightingEffect::Static(color),
            2 => LightingEffect::Breathing {
                color,
                period_ms: clamped.period_ms,
            },
            3 => LightingEffect::Cycle {
                period_ms: clamped.period_ms,
            },
            _ => LightingEffect::Wave {
                period_ms: clamped.period_ms,
            },
        }
    }
}

/// Scales an RGB colour by a 0..=100 brightness percentage (rounded).
pub fn scale_color(color: RgbColor, brightness: u8) -> RgbColor {
    let factor = u32::from(brightness.min(100));
    let channel = |value: u8| ((u32::from(value) * factor + 50) / 100).min(255) as u8;
    RgbColor {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
    }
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
    fn zone_setting_scales_brightness_and_builds_effects() {
        let setting = ZoneLightingSetting::new(1, RgbColor::new(200, 100, 50), 50, 0);
        assert_eq!(
            setting.effect_value(),
            LightingEffect::Static(RgbColor::new(200, 100, 50))
        );
        assert_eq!(
            setting.hardware_effect(),
            LightingEffect::Static(RgbColor::new(100, 50, 25))
        );
        assert_eq!(
            ZoneLightingSetting::new(2, RgbColor::WHITE, 100, 2500).effect_value(),
            LightingEffect::Breathing {
                color: RgbColor::WHITE,
                period_ms: 2500
            }
        );
        assert_eq!(
            ZoneLightingSetting::new(3, RgbColor::WHITE, 100, 500).effect_value(),
            LightingEffect::Cycle { period_ms: 500 }
        );
        assert_eq!(
            ZoneLightingSetting::new(4, RgbColor::WHITE, 100, 900).effect_value(),
            LightingEffect::Wave { period_ms: 900 }
        );
        assert_eq!(
            ZoneLightingSetting::new(9, RgbColor::WHITE, 200, 10).clamped(),
            ZoneLightingSetting::new(4, RgbColor::WHITE, 100, 100)
        );
        assert_eq!(
            scale_color(RgbColor::new(255, 128, 0), 50),
            RgbColor::new(128, 64, 0)
        );
        assert_eq!(scale_color(RgbColor::new(255, 128, 1), 0), RgbColor::BLACK);
    }

    #[test]
    fn lighting_config_defaults() {
        let cfg = LightingConfig::default();
        assert_eq!(cfg.brightness, 100);
        assert_eq!(cfg.effect, LightingEffect::Off);
    }
}

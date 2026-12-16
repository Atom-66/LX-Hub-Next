//! Live lighting engine: schedules per-zone colors from an effect, a DPI value,
//! and optional screen/audio samples.

pub mod dpi_color;
pub mod gsi;
pub mod sampler;
pub mod wave;

use lxhub_core::RgbColor;
use serde::{Deserialize, Serialize};

use sampler::{SampleFrame, dominant_color};

/// A live, host-driven lighting effect. Extends the device's static
/// [`lxhub_core::LightingEffect`] with host-sampled effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LiveEffect {
    #[default]
    Off,
    Static(RgbColor),
    Breathing {
        color: RgbColor,
        period_ms: u16,
    },
    Wave {
        period_ms: u16,
    },
    DpiColor,
    ScreenSample,
    AudioSample,
}

/// Computes per-zone colors for the active live effect.
#[derive(Debug, Clone)]
pub struct LightingEngine {
    effect: LiveEffect,
    zones: u8,
    sample: Option<SampleFrame>,
}

impl LightingEngine {
    /// Creates an engine for a device with `zones` RGB zones (0 disables output).
    pub fn new(zones: u8) -> Self {
        Self {
            effect: LiveEffect::Off,
            zones,
            sample: None,
        }
    }

    /// The number of lighting zones this engine drives.
    pub fn zones(&self) -> u8 {
        self.zones
    }

    /// The active live effect.
    pub fn effect(&self) -> LiveEffect {
        self.effect
    }

    /// Switches the active live effect.
    pub fn set_effect(&mut self, effect: LiveEffect) {
        self.effect = effect;
    }

    /// Stores the latest host sample used by the sampled effects.
    pub fn feed_sample(&mut self, frame: SampleFrame) {
        self.sample = Some(frame);
    }

    /// Returns the per-zone colors for `now_ms` (milliseconds since the effect
    /// started) at the current sensor `dpi`.
    pub fn frame(&self, now_ms: u64, dpi: u16) -> Vec<RgbColor> {
        let zones = self.zones as usize;
        if zones == 0 {
            return Vec::new();
        }
        match self.effect {
            LiveEffect::Off => vec![RgbColor::BLACK; zones],
            LiveEffect::Static(color) => vec![color; zones],
            LiveEffect::Breathing { color, period_ms } => {
                let factor = breathing_factor(now_ms, period_ms);
                vec![scale(color, factor); zones]
            }
            LiveEffect::Wave { period_ms } => wave::wave_frame(now_ms, period_ms, self.zones),
            LiveEffect::DpiColor => vec![dpi_color::dpi_color(dpi); zones],
            LiveEffect::ScreenSample | LiveEffect::AudioSample => {
                let color = self
                    .sample
                    .as_ref()
                    .map(dominant_color)
                    .unwrap_or(RgbColor::BLACK);
                vec![color; zones]
            }
        }
    }
}

/// A slow cosine breathing envelope in `0.15..=1.0`.
pub fn breathing_factor(now_ms: u64, period_ms: u16) -> f32 {
    if period_ms == 0 {
        return 1.0;
    }
    let phase = (now_ms % period_ms as u64) as f32 / period_ms as f32;
    let wave = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    0.15 + 0.85 * wave
}

/// Scales a color's channels by `factor` (clamped to `0.0..=1.0`).
pub fn scale(color: RgbColor, factor: f32) -> RgbColor {
    let f = factor.clamp(0.0, 1.0);
    let apply = |c: u8| (c as f32 * f).round().clamp(0.0, 255.0) as u8;
    RgbColor::new(apply(color.r), apply(color.g), apply(color.b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_zones_produces_no_frames() {
        let engine = LightingEngine::new(0);
        assert!(engine.frame(0, 800).is_empty());
    }

    #[test]
    fn off_is_black_per_zone() {
        let engine = LightingEngine::new(3);
        assert_eq!(engine.frame(0, 800), vec![RgbColor::BLACK; 3]);
    }

    #[test]
    fn static_repeats_the_color() {
        let mut engine = LightingEngine::new(2);
        engine.set_effect(LiveEffect::Static(RgbColor::new(1, 2, 3)));
        assert_eq!(engine.frame(0, 800), vec![RgbColor::new(1, 2, 3); 2]);
    }

    #[test]
    fn breathing_spans_dim_to_bright() {
        let dim = breathing_factor(0, 1000);
        let bright = breathing_factor(500, 1000);
        assert!((dim - 0.15).abs() < 1e-4);
        assert!((bright - 1.0).abs() < 1e-4);
    }

    #[test]
    fn breathing_zero_period_is_full_brightness() {
        assert_eq!(breathing_factor(123, 0), 1.0);
    }

    #[test]
    fn wave_is_deterministic_and_per_zone() {
        let mut engine = LightingEngine::new(4);
        engine.set_effect(LiveEffect::Wave { period_ms: 2000 });
        let a = engine.frame(500, 800);
        let b = engine.frame(500, 800);
        assert_eq!(a, b);
        assert_eq!(a.len(), 4);
        // Evenly spread hues give at least two distinct zone colors.
        assert!(a.windows(2).any(|w| w[0] != w[1]));
    }

    #[test]
    fn dpi_color_depends_on_dpi() {
        let mut engine = LightingEngine::new(1);
        engine.set_effect(LiveEffect::DpiColor);
        let low = engine.frame(0, 100);
        let high = engine.frame(0, 25600);
        assert_ne!(low, high);
        assert!(low[0].b > low[0].r);
        assert!(high[0].r > high[0].b);
    }

    #[test]
    fn sampled_effects_use_fed_frames() {
        let mut engine = LightingEngine::new(2);
        engine.set_effect(LiveEffect::ScreenSample);
        // With no sample yet, output is black.
        assert_eq!(engine.frame(0, 800), vec![RgbColor::BLACK; 2]);

        engine.feed_sample(SampleFrame::Screen {
            width: 1,
            height: 1,
            rgba: vec![10, 20, 30, 255],
        });
        assert_eq!(engine.frame(0, 800), vec![RgbColor::new(10, 20, 30); 2]);
    }

    #[test]
    fn scale_clamps_factor() {
        let c = RgbColor::new(100, 200, 255);
        assert_eq!(scale(c, 0.0), RgbColor::BLACK);
        assert_eq!(scale(c, 1.0), c);
        assert_eq!(scale(c, 2.0), c);
        assert_eq!(scale(c, 0.5), RgbColor::new(50, 100, 128));
    }
}

//! Color-wave live effect: a moving hue sweep across lighting zones.

use lxhub_core::RgbColor;

/// Converts an HSV color (`h` in degrees `0..360`, `s`/`v` in `0..1`) to RGB.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> RgbColor {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);

    let c = v * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let to_u8 = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    RgbColor::new(to_u8(r), to_u8(g), to_u8(b))
}

/// Returns a frame of `zones` colors whose hues are spread evenly around the
/// wheel and rotate one full revolution every `period_ms`.
pub fn wave_frame(now_ms: u64, period_ms: u16, zones: u8) -> Vec<RgbColor> {
    if zones == 0 {
        return Vec::new();
    }
    let period = period_ms.max(1) as f32;
    let base = (now_ms as f32 / period).fract() * 360.0;
    let step = 360.0 / zones as f32;
    (0..zones)
        .map(|i| hsv_to_rgb(base + i as f32 * step, 1.0, 1.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_primaries() {
        assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), RgbColor::new(255, 0, 0));
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), RgbColor::new(0, 255, 0));
        assert_eq!(hsv_to_rgb(240.0, 1.0, 1.0), RgbColor::new(0, 0, 255));
        assert_eq!(hsv_to_rgb(0.0, 0.0, 1.0), RgbColor::WHITE);
        assert_eq!(hsv_to_rgb(0.0, 1.0, 0.0), RgbColor::BLACK);
    }

    #[test]
    fn hsv_wraps_hue() {
        assert_eq!(hsv_to_rgb(360.0, 1.0, 1.0), hsv_to_rgb(0.0, 1.0, 1.0));
        assert_eq!(hsv_to_rgb(-120.0, 1.0, 1.0), hsv_to_rgb(240.0, 1.0, 1.0));
    }

    #[test]
    fn wave_wraps_every_period() {
        let start = wave_frame(0, 1000, 3);
        let wrapped = wave_frame(1000, 1000, 3);
        assert_eq!(start, wrapped);
    }

    #[test]
    fn wave_zero_zones_is_empty() {
        assert!(wave_frame(0, 1000, 0).is_empty());
    }

    #[test]
    fn wave_frame_length_matches_zones() {
        assert_eq!(wave_frame(123, 2000, 5).len(), 5);
    }
}

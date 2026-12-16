//! Maps the current sensor DPI to a color for the `DpiColor` live effect.

use lxhub_core::RgbColor;

use super::wave::hsv_to_rgb;

/// Lower DPI bound of the color ramp.
const DPI_MIN: f32 = 100.0;
/// Upper DPI bound of the color ramp.
const DPI_MAX: f32 = 25_600.0;

/// Maps a DPI value onto a cool-to-hot hue ramp (blue at low DPI, red at high).
pub fn dpi_color(dpi: u16) -> RgbColor {
    let t = ((dpi as f32 - DPI_MIN) / (DPI_MAX - DPI_MIN)).clamp(0.0, 1.0);
    let hue = 240.0 * (1.0 - t);
    hsv_to_rgb(hue, 1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_dpi_is_cool_high_dpi_is_hot() {
        let low = dpi_color(100);
        let high = dpi_color(25_600);
        assert_eq!(low, RgbColor::new(0, 0, 255));
        assert_eq!(high, RgbColor::new(255, 0, 0));
    }

    #[test]
    fn mid_dpi_is_greenish() {
        // Midpoint of the ramp is hue ~120 -> green-dominant.
        let mid = dpi_color(12_850);
        assert!(mid.g > mid.r && mid.g > mid.b);
    }

    #[test]
    fn dpi_is_clamped_to_ramp_bounds() {
        assert_eq!(dpi_color(0), dpi_color(100));
        assert_eq!(dpi_color(u16::MAX), dpi_color(25_600));
    }
}

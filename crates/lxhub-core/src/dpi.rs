//! Sensor DPI (resolution) domain types.

use serde::{Deserialize, Serialize};

/// A single DPI stage with independent horizontal and vertical resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiLevel {
    pub x: u16,
    pub y: u16,
}

impl DpiLevel {
    /// Creates a DPI level with independent X/Y resolutions.
    pub const fn new(x: u16, y: u16) -> Self {
        Self { x, y }
    }

    /// Creates a DPI level where both axes share the same resolution.
    pub const fn uniform(dpi: u16) -> Self {
        Self { x: dpi, y: dpi }
    }
}

impl Default for DpiLevel {
    fn default() -> Self {
        Self::uniform(800)
    }
}

/// The supported sensor resolution range for a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiRange {
    pub min: u16,
    pub max: u16,
    pub step: u16,
}

impl DpiRange {
    pub const fn new(min: u16, max: u16, step: u16) -> Self {
        Self { min, max, step }
    }

    /// Returns `true` if `dpi` is within the range and aligned to `step`.
    pub fn contains(&self, dpi: u16) -> bool {
        self.step > 0 && dpi >= self.min && dpi <= self.max && (dpi - self.min) % self.step == 0
    }
}

impl Default for DpiRange {
    fn default() -> Self {
        Self { min: 100, max: 25_600, step: 50 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_level_uniform_and_split() {
        assert_eq!(DpiLevel::uniform(1600), DpiLevel { x: 1600, y: 1600 });
        assert_eq!(DpiLevel::new(1600, 800), DpiLevel { x: 1600, y: 800 });
    }

    #[test]
    fn dpi_level_default_is_800() {
        assert_eq!(DpiLevel::default(), DpiLevel { x: 800, y: 800 });
    }

    #[test]
    fn dpi_range_contains_boundaries_and_steps() {
        let range = DpiRange::new(100, 25600, 50);
        assert!(range.contains(100));
        assert!(range.contains(25600));
        assert!(range.contains(2550));
        assert!(!range.contains(99));
        assert!(!range.contains(25601));
        assert!(!range.contains(1001)); // not aligned to 50
    }

    #[test]
    fn dpi_range_rejects_zero_step() {
        let range = DpiRange::new(100, 1000, 0);
        assert!(!range.contains(100));
    }
}

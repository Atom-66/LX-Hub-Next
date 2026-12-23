//! Audio capability model and shared equalizer math for headsets and mics.
//!
//! Battery reporting is shared with [`crate::DeviceCapabilities::has_battery`];
//! the flags here describe audio-only controls so the UI can hide anything the
//! hardware does not advertise.

use serde::{Deserialize, Serialize};

/// Lowest boost/cut an equalizer band supports (dB).
pub const EQ_MIN_DB: i8 = -12;
/// Highest boost/cut an equalizer band supports (dB).
pub const EQ_MAX_DB: i8 = 12;
/// Lowest preamp attenuation supported ahead of the equalizer chain (dB).
pub const EQ_PREAMP_MIN_DB: f32 = -24.0;
/// Highest preamp gain supported ahead of the equalizer chain (dB).
pub const EQ_PREAMP_MAX_DB: f32 = 12.0;

/// Audio-specific capabilities advertised by a descriptor (or probed live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AudioCapabilities {
    /// Whether the device exposes a hardware equalizer.
    #[serde(default)]
    pub has_eq: bool,
    /// Number of equalizer bands (0 when `has_eq` is false; typically 5 or 10).
    #[serde(default)]
    pub eq_bands: u8,
    /// Whether a sidetone (mic monitoring) level can be set.
    #[serde(default)]
    pub has_sidetone: bool,
    /// Whether microphone gain can be adjusted.
    #[serde(default)]
    pub has_mic_gain: bool,
    /// Whether the microphone can be muted in hardware/software.
    #[serde(default)]
    pub has_mic_mute: bool,
    /// Whether an inactivity auto-sleep timer can be configured.
    #[serde(default)]
    pub has_auto_sleep: bool,
    /// Whether the device advertises virtual surround processing.
    #[serde(default)]
    pub has_surround: bool,
}

impl AudioCapabilities {
    pub const fn supports_eq(&self) -> bool {
        self.has_eq && self.eq_bands > 0
    }

    pub const fn eq_band_count(&self) -> usize {
        if self.has_eq {
            self.eq_bands as usize
        } else {
            0
        }
    }
}

/// Clamps a requested band gain to the supported [`EQ_MIN_DB`]..=[`EQ_MAX_DB`] range.
pub fn clamp_eq_db(db: i8) -> i8 {
    db.clamp(EQ_MIN_DB, EQ_MAX_DB)
}

/// Clamps a preamp gain (dB) to [`EQ_PREAMP_MIN_DB`]..=[`EQ_PREAMP_MAX_DB`]
/// and rounds to 0.1 dB; non-finite inputs fall back to `0.0`.
pub fn clamp_eq_preamp_db(db: f32) -> f32 {
    if !db.is_finite() {
        return 0.0;
    }
    let clamped = db.clamp(EQ_PREAMP_MIN_DB, EQ_PREAMP_MAX_DB);
    let rounded = (clamped * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Centre frequency labels for the supported equalizer band counts.
///
/// The 5-band set mirrors Logitech G HUB's headset/DAC equalizer
/// (`80 Hz`, `240 Hz`, `750 Hz`, `2200 Hz`, `6600 Hz`). Unknown band counts
/// return an empty list so the UI can fall back to generic numbering instead
/// of guessing frequencies.
pub fn eq_band_labels(bands: u8) -> Vec<&'static str> {
    match bands {
        5 => vec!["80", "240", "750", "2200", "6600"],
        10 => vec![
            "32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
        ],
        _ => Vec::new(),
    }
}

/// Built-in equalizer presets exposed as one-click curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqPreset {
    Flat,
    Fps,
    Bass,
    Voice,
}

impl EqPreset {
    /// Stable lowercase name shared with IPC and descriptors.
    pub const fn as_str(self) -> &'static str {
        match self {
            EqPreset::Flat => "flat",
            EqPreset::Fps => "fps",
            EqPreset::Bass => "bass",
            EqPreset::Voice => "voice",
        }
    }

    /// Parses a preset by its lowercase name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "flat" => Some(EqPreset::Flat),
            "fps" => Some(EqPreset::Fps),
            "bass" => Some(EqPreset::Bass),
            "voice" => Some(EqPreset::Voice),
            _ => None,
        }
    }

    /// Band gains (dB) for the requested band count, clamped and length-matched.
    ///
    /// Unknown band counts return an empty curve.
    pub fn gains(self, bands: u8) -> Vec<i8> {
        let curve: &[i8] = match (self, bands) {
            (EqPreset::Flat, 5) => &[0, 0, 0, 0, 0],
            (EqPreset::Fps, 5) => &[-2, -1, 0, 3, 4],
            (EqPreset::Bass, 5) => &[5, 3, 0, -1, 0],
            (EqPreset::Voice, 5) => &[-2, -1, 4, 4, 1],
            (EqPreset::Flat, 10) => &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            (EqPreset::Fps, 10) => &[-2, -1, 0, 0, 0, 1, 2, 3, 4, 3],
            (EqPreset::Bass, 10) => &[5, 4, 2, 1, 0, 0, 0, 0, 0, 0],
            (EqPreset::Voice, 10) => &[-2, -2, -1, 1, 3, 4, 4, 2, 1, 0],
            _ => &[],
        };
        curve.iter().map(|db| clamp_eq_db(*db)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_db_is_clamped_to_supported_range() {
        assert_eq!(clamp_eq_db(-99), EQ_MIN_DB);
        assert_eq!(clamp_eq_db(99), EQ_MAX_DB);
        assert_eq!(clamp_eq_db(4), 4);
    }

    #[test]
    fn eq_preamp_is_clamped_and_sanitized() {
        assert_eq!(clamp_eq_preamp_db(-99.0), EQ_PREAMP_MIN_DB);
        assert_eq!(clamp_eq_preamp_db(99.0), EQ_PREAMP_MAX_DB);
        assert_eq!(clamp_eq_preamp_db(-5.26), -5.3);
        assert_eq!(clamp_eq_preamp_db(-0.0), 0.0);
        assert_eq!(clamp_eq_preamp_db(f32::NAN), 0.0);
        assert_eq!(clamp_eq_preamp_db(f32::INFINITY), 0.0);
    }

    #[test]
    fn band_labels_match_supported_counts() {
        assert_eq!(eq_band_labels(5).len(), 5);
        assert_eq!(eq_band_labels(5), vec!["80", "240", "750", "2200", "6600"]);
        assert_eq!(eq_band_labels(10).len(), 10);
        assert!(eq_band_labels(7).is_empty());
    }

    #[test]
    fn presets_are_length_matched_and_clamped() {
        for preset in [
            EqPreset::Flat,
            EqPreset::Fps,
            EqPreset::Bass,
            EqPreset::Voice,
        ] {
            for bands in [5u8, 10u8] {
                let gains = preset.gains(bands);
                assert_eq!(gains.len(), usize::from(bands));
                assert!(gains.iter().all(|db| (EQ_MIN_DB..=EQ_MAX_DB).contains(db)));
            }
            assert!(preset.gains(7).is_empty());
        }
    }

    #[test]
    fn preset_round_trips_by_name() {
        assert_eq!(EqPreset::from_name("fps"), Some(EqPreset::Fps));
        assert_eq!(EqPreset::from_name("nope"), None);
    }

    #[test]
    fn capabilities_report_eq_band_count() {
        let audio = AudioCapabilities {
            has_eq: true,
            eq_bands: 10,
            ..AudioCapabilities::default()
        };
        assert!(audio.supports_eq());
        assert_eq!(audio.eq_band_count(), 10);
        let disabled = AudioCapabilities {
            has_eq: false,
            eq_bands: 10,
            ..AudioCapabilities::default()
        };
        assert!(!disabled.supports_eq());
        assert_eq!(disabled.eq_band_count(), 0);
    }
}

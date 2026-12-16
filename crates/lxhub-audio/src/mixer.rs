//! `pactl` mixer backend for PipeWire/PulseAudio audio controls.
//!
//! Used for controls that are not exposed over HID++ (microphone mute/gain,
//! output volume) and for audio devices without a HID++ interface (Blue Yeti).
//! Command construction is pure and unit-tested; only the `pactl` invocation
//! touches the system.

use std::process::Command;

use crate::AudioError;

/// Executable used for all mixer operations.
pub const PACTL: &str = "pactl";
/// Placeholder target for PipeWire's default playback sink.
pub const DEFAULT_SINK: &str = "@DEFAULT_SINK@";
/// Placeholder target for PipeWire's default capture source.
pub const DEFAULT_SOURCE: &str = "@DEFAULT_SOURCE@";

/// Clamps a percentage to `0..=100`.
pub fn clamp_percent(percent: u8) -> u8 {
    percent.min(100)
}

/// Arguments for `pactl set-source-mute`.
pub fn set_source_mute_args(target: &str, muted: bool) -> Vec<String> {
    vec![
        "set-source-mute".to_string(),
        target.to_string(),
        if muted { "1" } else { "0" }.to_string(),
    ]
}

/// Arguments for `pactl set-source-volume`.
pub fn set_source_volume_args(target: &str, percent: u8) -> Vec<String> {
    vec![
        "set-source-volume".to_string(),
        target.to_string(),
        format!("{}%", clamp_percent(percent)),
    ]
}

/// Arguments for `pactl set-sink-mute`.
pub fn set_sink_mute_args(target: &str, muted: bool) -> Vec<String> {
    vec![
        "set-sink-mute".to_string(),
        target.to_string(),
        if muted { "1" } else { "0" }.to_string(),
    ]
}

/// Arguments for `pactl set-sink-volume`.
pub fn set_sink_volume_args(target: &str, percent: u8) -> Vec<String> {
    vec![
        "set-sink-volume".to_string(),
        target.to_string(),
        format!("{}%", clamp_percent(percent)),
    ]
}

/// A `pactl` client bound to one capture source and one playback sink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PactlMixer {
    sink: String,
    source: String,
}

impl PactlMixer {
    /// Targets PipeWire/PulseAudio's default sink and source.
    pub fn new() -> Self {
        Self {
            sink: DEFAULT_SINK.to_string(),
            source: DEFAULT_SOURCE.to_string(),
        }
    }

    /// Binds the mixer to explicit sink/source names.
    pub fn with_targets(sink: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            sink: sink.into(),
            source: source.into(),
        }
    }

    /// The playback sink target.
    pub fn sink(&self) -> &str {
        &self.sink
    }

    /// The capture source target.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Mutes or unmutes the capture source.
    pub fn set_mic_mute(&self, muted: bool) -> Result<(), AudioError> {
        run_pactl(&set_source_mute_args(&self.source, muted)).map(|_| ())
    }

    /// Sets the capture source gain as a percentage (`0..=100`).
    pub fn set_mic_gain(&self, percent: u8) -> Result<(), AudioError> {
        run_pactl(&set_source_volume_args(&self.source, percent)).map(|_| ())
    }

    /// Mutes or unmutes the playback sink.
    pub fn set_output_mute(&self, muted: bool) -> Result<(), AudioError> {
        run_pactl(&set_sink_mute_args(&self.sink, muted)).map(|_| ())
    }

    /// Sets the playback sink volume as a percentage (`0..=100`).
    pub fn set_output_volume(&self, percent: u8) -> Result<(), AudioError> {
        run_pactl(&set_sink_volume_args(&self.sink, percent)).map(|_| ())
    }
}

impl Default for PactlMixer {
    fn default() -> Self {
        Self::new()
    }
}

/// Executes `pactl` with `args`, returning trimmed stdout on success.
pub fn run_pactl(args: &[String]) -> Result<String, AudioError> {
    let output = Command::new(PACTL)
        .args(args)
        .output()
        .map_err(|err| AudioError::Mixer(format!("failed to run {PACTL}: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(AudioError::Mixer(if stderr.is_empty() {
            format!("{PACTL} exited with {}", output.status)
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_clamped() {
        assert_eq!(clamp_percent(150), 100);
        assert_eq!(clamp_percent(40), 40);
    }

    #[test]
    fn source_mute_args() {
        assert_eq!(
            set_source_mute_args("@DEFAULT_SOURCE@", true),
            vec!["set-source-mute", "@DEFAULT_SOURCE@", "1"]
        );
        assert_eq!(
            set_source_mute_args("alsa_input.usb-yeti", false),
            vec!["set-source-mute", "alsa_input.usb-yeti", "0"]
        );
    }

    #[test]
    fn volume_args_clamp_to_full_scale() {
        assert_eq!(
            set_source_volume_args("@DEFAULT_SOURCE@", 200),
            vec!["set-source-volume", "@DEFAULT_SOURCE@", "100%"]
        );
        assert_eq!(
            set_sink_volume_args("alsa_output.speakers", 35),
            vec!["set-sink-volume", "alsa_output.speakers", "35%"]
        );
    }

    #[test]
    fn sink_mute_args() {
        assert_eq!(
            set_sink_mute_args("@DEFAULT_SINK@", true),
            vec!["set-sink-mute", "@DEFAULT_SINK@", "1"]
        );
    }

    #[test]
    fn mixer_exposes_configured_targets() {
        let mixer = PactlMixer::with_targets("sink0", "source0");
        assert_eq!(mixer.sink(), "sink0");
        assert_eq!(mixer.source(), "source0");
        let defaults = PactlMixer::new();
        assert_eq!(defaults.sink(), DEFAULT_SINK);
        assert_eq!(defaults.source(), DEFAULT_SOURCE);
    }
}

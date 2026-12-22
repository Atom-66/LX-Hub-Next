//! Audio device control for LX-Hub: headset/microphone equalizer state,
//! raw HID++ audio feature handlers, and a `pactl` (PipeWire/PulseAudio) mixer
//! fallback for controls the hardware does not expose over HID++.

pub mod eq;
pub mod hidpp;
pub mod mixer;
pub mod pipewire;
pub mod profiles;
pub mod runtime;

use std::fmt;

pub use eq::{EqState, MAX_BANDS};
pub use hidpp::{AudioBattery, AudioHidppProfile, FeatureRef};
pub use mixer::PactlMixer;
pub use pipewire::{
    AudioNode, AudioNodeKind, DeviceIdentity, discover_audio_nodes, matching_nodes,
};
pub use profiles::{EqProfile, EqProfileStore};

/// Errors returned by audio control operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioError {
    /// The device/protocol does not expose this control.
    Unsupported(String),
    /// A band index or value was outside the supported range.
    InvalidValue(String),
    /// A HID++ transport/feature error occurred.
    Hidpp(String),
    /// The `pactl` helper could not be executed or exited non-zero.
    Mixer(String),
    /// Local filesystem I/O failed.
    Io(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::Unsupported(message) => write!(f, "unsupported: {message}"),
            AudioError::InvalidValue(message) => write!(f, "invalid value: {message}"),
            AudioError::Hidpp(message) => write!(f, "HID++ error: {message}"),
            AudioError::Mixer(message) => write!(f, "mixer error: {message}"),
            AudioError::Io(message) => write!(f, "I/O error: {message}"),
        }
    }
}

impl std::error::Error for AudioError {}

impl From<lxhub_hidpp::HidppError> for AudioError {
    fn from(err: lxhub_hidpp::HidppError) -> Self {
        AudioError::Hidpp(err.to_string())
    }
}

impl From<std::io::Error> for AudioError {
    fn from(err: std::io::Error) -> Self {
        AudioError::Io(err.to_string())
    }
}

//! Error type shared by the framing, transport, feature, and codec layers.

use thiserror::Error;

/// Convenience alias used across `lxhub-hidpp`.
pub type Result<T> = std::result::Result<T, HidppError>;

/// Everything that can go wrong while talking HID++ to a device.
#[derive(Debug, Error)]
pub enum HidppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A raw HID++ error code without the request it belonged to.
    #[error("HID++ protocol error code 0x{0:02x}")]
    Protocol(u8),
    /// A HID++ error reply tied back to the feature/function that failed.
    #[error("HID++ error 0x{code:02x} for feature index {feature_index} function {function_id}")]
    FeatureError {
        feature_index: u8,
        function_id: u8,
        code: u8,
    },
    #[error("No supported device found")]
    NotFound,
    #[error("Permission denied opening {0}")]
    PermissionDenied(String),
    #[error("timed out waiting for a HID++ reply")]
    Timeout,
    #[error("HID++ request timed out (feature index {feature_index}, function {function_id})")]
    RequestTimeout { feature_index: u8, function_id: u8 },
    #[error("device is busy")]
    Busy,
    #[error("HID++ operation cancelled")]
    Cancelled,
    #[error("malformed HID++ report: {0}")]
    Frame(String),
    #[error("onboard memory CRC mismatch (expected 0x{expected:04x}, computed 0x{actual:04x})")]
    Crc { expected: u16, actual: u16 },
    #[error("unsupported HID++ feature 0x{0:04x}")]
    UnsupportedFeature(u16),
    #[error("invalid device data: {0}")]
    InvalidData(String),
}

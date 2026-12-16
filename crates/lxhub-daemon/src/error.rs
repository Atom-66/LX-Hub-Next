//! Error types for the background daemon.

use thiserror::Error;

/// Errors raised by the daemon's background engines.
#[derive(Debug, Error)]
pub enum DaemonError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("device registry error: {0}")]
    Device(#[from] lxhub_devices::DeviceError),

    /// A macro referenced a missing macro id or exceeded the nesting limit.
    #[error("macro error: {0}")]
    Macro(String),

    /// Configuration is malformed or references missing data.
    #[error("configuration error: {0}")]
    Config(String),

    /// An HTTP/GSI endpoint failed to understand a request.
    #[error("gsi error: {0}")]
    Gsi(String),

    /// A Linux `/dev/uinput` device could not be created or driven.
    #[error("uinput error: {0}")]
    Uinput(String),

    /// A D-Bus connection or IPC error.
    #[error("d-bus error: {0}")]
    Dbus(String),

    /// A screen/audio sampler backend failed to capture or decode a frame.
    #[error("sampler error: {0}")]
    Sampler(String),
}

/// Convenience alias used throughout the daemon.
pub type Result<T> = std::result::Result<T, DaemonError>;

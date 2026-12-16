//! Error type for device descriptor loading and validation.

use thiserror::Error;

/// Errors that can occur while loading or validating device descriptors.
#[derive(Debug, Error)]
pub enum DeviceError {
    #[error("failed to read device descriptor {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse TOML device descriptor {path}: {source}")]
    Toml {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    #[error("device descriptor '{id}' is invalid: {message}")]
    Invalid { id: String, message: String },

    #[error("duplicate device id '{0}'")]
    DuplicateId(String),

    #[error("duplicate PID 0x{pid:04x} for vendor 0x{vid:04x} in category '{category}'")]
    DuplicatePid {
        vid: u16,
        pid: u16,
        category: &'static str,
    },

    #[error("no .toml device descriptors found in {0}")]
    EmptyDir(String),

    #[error("device descriptor directory not found: {0}")]
    DirNotFound(String),
}

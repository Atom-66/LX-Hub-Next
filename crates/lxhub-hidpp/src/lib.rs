//! Clean-room HID++ 2.0 / 4.2 framing, feature discovery, and Linux hidraw transport.

use thiserror::Error;

pub const LOGITECH_VID: u16 = 0x046D;

#[derive(Debug, Error)]
pub enum HidppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HID++ protocol error code 0x{0:02x}")]
    Protocol(u8),
    #[error("No supported device found")]
    NotFound,
    #[error("Permission denied opening {0}")]
    PermissionDenied(String),
}

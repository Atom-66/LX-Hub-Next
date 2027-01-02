//! Clean-room HID++ 2.0 / 4.2 framing, feature discovery, feature handlers,
//! onboard profile codecs with CRC-16, and a Linux `/dev/hidraw*` transport.

pub mod cancel;
pub mod client;
pub mod crc16;
pub mod device;
pub mod diag;
pub mod error;
pub mod features;
pub mod framing;
#[cfg(target_os = "linux")]
pub mod hidraw;
pub mod led;
pub mod lighting;
pub mod matcher;
pub mod profiles;
pub mod receiver;
pub mod transport;

pub use cancel::{CancelSignal, CancelToken};
pub use client::{FeatureTable, HidppClient};
pub use device::HidppDevice;
pub use error::{HidppError, Result};
pub use framing::{DEVICE_INDEX_DIRECT, Report, ReportId, function_byte};
#[cfg(target_os = "linux")]
pub use hidraw::{
    HidrawDeviceInfo, HidrawTransport, discover_devices, discover_devices_in,
    discover_logitech_devices,
};
pub use matcher::{ErrorInfo, Reply, Request, match_reply};
pub use receiver::{
    MAX_RECEIVER_SLOTS, ReceiverProtocol, ReceiverSlot, is_receiver_selector,
    parse_device_selector, receiver_protocol, receiver_selector,
};
pub use transport::{MockTransport, Transport};

/// Logitech USB vendor ID.
pub const LOGITECH_VID: u16 = 0x046D;

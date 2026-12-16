//! Linux `/dev/hidraw*` discovery and report transport.
//!
//! Discovery scans `/sys/class/hidraw/hidrawN/device/uevent` for `HID_ID`
//! (`bus:vendor:product`) and `HID_NAME`, then probes `/dev/hidrawN` for
//! read/write access. Transport reads use `poll(2)` with a configurable timeout
//! so blocking reads can never hang the worker thread indefinitely.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::HidppError;
use crate::framing::{LONG_REPORT_ID, Report, SHORT_REPORT_ID};
use crate::transport::Transport;

/// Directory holding hidraw device nodes.
pub const HIDRAW_DEV_DIR: &str = "/dev";
/// Sysfs class directory exposing one entry per hidraw device.
pub const HIDRAW_SYSFS_DIR: &str = "/sys/class/hidraw";
/// HID++ vendor-defined usage page advertised by a HID++ report descriptor.
pub const HIDPP_VENDOR_USAGE_PAGE: u16 = 0xFF00;

/// Metadata for one discovered hidraw node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidrawDeviceInfo {
    /// Device node such as `/dev/hidraw0`.
    pub path: PathBuf,
    /// Sysfs/hidraw name such as `hidraw0`.
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub device_name: String,
    /// `true` when the node's HID report descriptor exposes the Logitech HID++
    /// vendor usage page (`0xFF00`) with report IDs `0x10`/`0x11`.
    pub is_hidpp: bool,
    /// `true` when the node could be opened read/write by this process.
    pub accessible: bool,
}

/// Parses `HID_ID` and `HID_NAME` out of a sysfs `uevent` file.
pub fn parse_uevent(contents: &str) -> Option<(u16, u16, String)> {
    let mut vendor_id = None;
    let mut product_id = None;
    let mut name = String::new();
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("HID_ID=") {
            let mut parts = value.split(':');
            let _bus = parts.next()?;
            let vendor = parts.next()?;
            let product = parts.next()?;
            vendor_id = u16::from_str_radix(vendor, 16).ok();
            product_id = u16::from_str_radix(product, 16).ok();
        } else if let Some(value) = line.strip_prefix("HID_NAME=") {
            name = value.trim().to_string();
        }
    }
    Some((vendor_id?, product_id?, name))
}

/// Returns `true` when a raw USB HID report descriptor exposes the Logitech
/// HID++ vendor usage page (`0xFF00`) together with a `0x10` or `0x11` report ID.
///
/// The walker understands the HID short-item encoding (`bSize` in bits 0..2,
/// `bType` in bits 2..4, `bTag` in bits 4..8) and skips long items. The 2-byte
/// Usage Page item carrying `0xFF00` is encoded `0x06 0x00 0xFF`.
pub fn is_hidpp_report_descriptor(descriptor: &[u8]) -> bool {
    const ITEM_TYPE_GLOBAL: u8 = 1;
    const TAG_USAGE_PAGE: u8 = 0x00;
    const TAG_REPORT_ID: u8 = 0x08;

    let mut hidpp_page = false;
    let mut hidpp_report_id = false;
    let mut i = 0;
    while i < descriptor.len() {
        let header = descriptor[i];
        // Long item: bSize == 2 and bType == 3 (header low nibble `0b1110`).
        if header & 0x0F == 0x0E {
            let data_size = descriptor.get(i + 1).copied().unwrap_or(0) as usize;
            i += 3 + data_size;
            continue;
        }
        let size = match header & 0x03 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let item_type = (header >> 2) & 0x03;
        let tag = header >> 4;
        let Some(end) = i.checked_add(1 + size) else {
            break;
        };
        if end > descriptor.len() {
            break;
        }
        let data = &descriptor[i + 1..end];

        if item_type == ITEM_TYPE_GLOBAL {
            match tag {
                TAG_USAGE_PAGE => {
                    let page = match size {
                        1 => u32::from(data[0]),
                        2 => u32::from(u16::from_le_bytes([data[0], data[1]])),
                        4 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
                        _ => 0,
                    };
                    if page == u32::from(HIDPP_VENDOR_USAGE_PAGE) {
                        hidpp_page = true;
                    }
                }
                TAG_REPORT_ID if size == 1 => {
                    if matches!(data[0], SHORT_REPORT_ID | LONG_REPORT_ID) {
                        hidpp_report_id = true;
                    }
                }
                _ => {}
            }
        }
        i = end;
    }
    hidpp_page && hidpp_report_id
}

fn probe_access(path: &Path) -> bool {
    OpenOptions::new().read(true).write(true).open(path).is_ok()
}

/// Scans a sysfs class directory and matching device directory for hidraw nodes.
/// Split out from [`discover_devices`] so it can be exercised with temporary directories.
pub fn discover_devices_in(sysfs_dir: &Path, dev_dir: &Path) -> Vec<HidrawDeviceInfo> {
    let mut devices = Vec::new();
    let Ok(entries) = fs::read_dir(sysfs_dir) else {
        return devices;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("hidraw") {
            continue;
        }
        let uevent_path = entry.path().join("device/uevent");
        let Ok(contents) = fs::read_to_string(&uevent_path) else {
            continue;
        };
        let Some((vendor_id, product_id, device_name)) = parse_uevent(&contents) else {
            continue;
        };
        let path = dev_dir.join(&name);
        let accessible = probe_access(&path);
        let is_hidpp = fs::read(entry.path().join("device/report_descriptor"))
            .map(|descriptor| is_hidpp_report_descriptor(&descriptor))
            .unwrap_or(false);
        devices.push(HidrawDeviceInfo {
            path,
            name,
            vendor_id,
            product_id,
            device_name,
            is_hidpp,
            accessible,
        });
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    devices
}

/// Discovers every hidraw device under `/sys/class/hidraw`.
pub fn discover_devices() -> Vec<HidrawDeviceInfo> {
    discover_devices_in(Path::new(HIDRAW_SYSFS_DIR), Path::new(HIDRAW_DEV_DIR))
}

/// Discovers Logitech hidraw devices (vendor ID `0x046D`).
pub fn discover_logitech_devices() -> Vec<HidrawDeviceInfo> {
    discover_devices()
        .into_iter()
        .filter(|device| device.vendor_id == crate::LOGITECH_VID)
        .collect()
}

/// Blocking report transport over a hidraw device node.
pub struct HidrawTransport {
    file: File,
    path: PathBuf,
    timeout_ms: i32,
}

impl HidrawTransport {
    /// Default timeout for a single report read.
    pub const DEFAULT_TIMEOUT_MS: i32 = 2000;

    /// Opens a hidraw node read/write.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, HidppError> {
        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::PermissionDenied => {
                    HidppError::PermissionDenied(path.display().to_string())
                }
                std::io::ErrorKind::NotFound => HidppError::NotFound,
                _ => HidppError::Io(err),
            })?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
            timeout_ms: Self::DEFAULT_TIMEOUT_MS,
        })
    }

    /// Opens the node described by a discovered device.
    pub fn open_info(info: &HidrawDeviceInfo) -> Result<Self, HidppError> {
        Self::open(&info.path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Overrides the `poll(2)` timeout used by reads.
    pub fn set_timeout_ms(&mut self, timeout_ms: i32) {
        self.timeout_ms = timeout_ms;
    }

    fn wait_readable_timeout(&self, timeout_ms: i32) -> Result<(), HidppError> {
        let mut poll_fd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poll_fd` is a valid, uniquely borrowed pollfd for the call.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, timeout_ms) };
        if ready < 0 {
            return Err(HidppError::Io(std::io::Error::last_os_error()));
        }
        if ready == 0 {
            return Err(HidppError::Timeout);
        }
        if poll_fd.revents & libc::POLLIN == 0 {
            return Err(HidppError::Io(std::io::Error::other(
                "hidraw became ready without POLLIN",
            )));
        }
        Ok(())
    }
}

impl Transport for HidrawTransport {
    fn write(&mut self, report: &Report) -> Result<(), HidppError> {
        let bytes = report.to_bytes();
        self.file.write_all(&bytes)?;
        Ok(())
    }

    fn read(&mut self) -> Result<Report, HidppError> {
        // A shared hidraw interface can carry unrelated HID reports (mouse
        // motion, button presses, ...). Keep reading within a single overall
        // timeout until a HID++ report (`0x10`/`0x11`) arrives.
        let timeout_ms = self.timeout_ms.max(0);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(HidppError::Timeout);
            }
            let wait_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
            self.wait_readable_timeout(wait_ms)?;

            let mut buffer = [0u8; 64];
            let read = self.file.read(&mut buffer)?;
            if read == 0 {
                return Err(HidppError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "hidraw device closed",
                )));
            }
            if matches!(buffer[0], SHORT_REPORT_ID | LONG_REPORT_ID) {
                return Report::decode(&buffer[..read]);
            }
        }
    }
}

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

use crate::error::HidppError;
use crate::framing::Report;
use crate::transport::Transport;

/// Directory holding hidraw device nodes.
pub const HIDRAW_DEV_DIR: &str = "/dev";
/// Sysfs class directory exposing one entry per hidraw device.
pub const HIDRAW_SYSFS_DIR: &str = "/sys/class/hidraw";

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
        devices.push(HidrawDeviceInfo {
            path,
            name,
            vendor_id,
            product_id,
            device_name,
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

    fn wait_readable(&self) -> Result<(), HidppError> {
        let mut poll_fd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poll_fd` is a valid, uniquely borrowed pollfd for the call.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, self.timeout_ms) };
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
        self.wait_readable()?;
        let mut buffer = [0u8; 64];
        let read = self.file.read(&mut buffer)?;
        if read == 0 {
            return Err(HidppError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "hidraw device closed",
            )));
        }
        Report::decode(&buffer[..read])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sysfs_uevent() {
        let uevent = "DRIVER=hid-generic\nHID_ID=0003:0000046D:0000C08B\nHID_NAME=Logitech G502 HERO Gaming Mouse\n";
        let (vid, pid, name) = parse_uevent(uevent).unwrap();
        assert_eq!(vid, 0x046D);
        assert_eq!(pid, 0xC08B);
        assert_eq!(name, "Logitech G502 HERO Gaming Mouse");
        assert_eq!(parse_uevent("DRIVER=hid-generic\n"), None);
    }

    #[test]
    fn discovers_devices_from_sysfs_and_dev_dirs() {
        let root = std::env::temp_dir().join(format!("lxhub-hidpp-hidraw-{}", std::process::id()));
        let sysfs = root.join("sys");
        let dev = root.join("dev");
        let entry = sysfs.join("hidraw2");
        fs::create_dir_all(entry.join("device")).unwrap();
        fs::create_dir_all(&dev).unwrap();
        fs::write(
            entry.join("device/uevent"),
            "HID_ID=0003:0000046D:0000C08B\nHID_NAME=Logitech G502 HERO Gaming Mouse\n",
        )
        .unwrap();
        fs::write(dev.join("hidraw2"), b"").unwrap();

        let devices = discover_devices_in(&sysfs, &dev);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "hidraw2");
        assert_eq!(devices[0].path, dev.join("hidraw2"));
        assert_eq!(devices[0].vendor_id, 0x046D);
        assert_eq!(devices[0].product_id, 0xC08B);
        assert!(devices[0].accessible);

        fs::remove_dir_all(&root).unwrap();
    }
}

//! The declarative TOML device descriptor and its validation logic.

use lxhub_core::{DeviceCapabilities, DpiRange, PollingRate};
use serde::{Deserialize, Serialize};

use crate::DeviceError;

/// How a device is attached when it is matched by a PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    Usb,
    Wireless,
    Receiver,
}

impl ConnectionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            ConnectionKind::Usb => "usb",
            ConnectionKind::Wireless => "wireless",
            ConnectionKind::Receiver => "receiver",
        }
    }
}

const DEFAULT_PROFILE_FORMAT: u8 = 4;
const DEFAULT_SECTOR_SIZE: u16 = 255;

/// A mouse model described declaratively in `devices/*.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MouseDescriptor {
    pub id: String,
    pub name: String,
    pub vendor_id: u16,
    #[serde(default)]
    pub usb_pids: Vec<u16>,
    #[serde(default)]
    pub wireless_pids: Vec<u16>,
    #[serde(default)]
    pub receiver_pids: Vec<u16>,
    pub button_count: u8,
    pub onboard_profiles: u8,
    #[serde(default)]
    pub has_gshift: bool,
    pub dpi: DpiRange,
    #[serde(default)]
    pub polling_rates: Vec<u16>,
    #[serde(default)]
    pub rgb_zones: u8,
    #[serde(default)]
    pub has_battery: bool,
    #[serde(default = "default_profile_format")]
    pub profile_format: u8,
    #[serde(default = "default_sector_size")]
    pub sector_size: u16,
    #[serde(default)]
    pub max_macros: u16,
}

fn default_profile_format() -> u8 {
    DEFAULT_PROFILE_FORMAT
}

fn default_sector_size() -> u16 {
    DEFAULT_SECTOR_SIZE
}

impl MouseDescriptor {
    /// Returns how (or whether) this device matches a `(vendor, product)` pair.
    pub fn matches(&self, vid: u16, pid: u16) -> Option<ConnectionKind> {
        if vid != self.vendor_id {
            return None;
        }
        if self.usb_pids.contains(&pid) {
            return Some(ConnectionKind::Usb);
        }
        if self.wireless_pids.contains(&pid) {
            return Some(ConnectionKind::Wireless);
        }
        if self.receiver_pids.contains(&pid) {
            return Some(ConnectionKind::Receiver);
        }
        None
    }

    /// Validates the descriptor's invariants.
    pub fn validate(&self) -> Result<(), DeviceError> {
        self.require(!self.id.is_empty(), "id must not be empty")?;
        self.require(!self.name.is_empty(), "name must not be empty")?;
        self.require(self.vendor_id != 0, "vendor_id must not be 0")?;
        self.require(self.button_count > 0, "button_count must be greater than 0")?;
        self.require(self.onboard_profiles > 0, "onboard_profiles must be greater than 0")?;
        self.require(
            !self.usb_pids.is_empty()
                || !self.wireless_pids.is_empty()
                || !self.receiver_pids.is_empty(),
            "at least one of usb_pids, wireless_pids, or receiver_pids must be non-empty",
        )?;

        for pid in self
            .usb_pids
            .iter()
            .chain(self.wireless_pids.iter())
            .chain(self.receiver_pids.iter())
        {
            self.require(*pid != 0, "PIDs must not be 0")?;
        }

        self.require(self.dpi.min > 0, "dpi.min must be greater than 0")?;
        self.require(self.dpi.max >= self.dpi.min, "dpi.max must be >= dpi.min")?;
        self.require(self.dpi.step > 0, "dpi.step must be greater than 0")?;

        self.require(!self.polling_rates.is_empty(), "polling_rates must not be empty")?;
        for hz in &self.polling_rates {
            self.require(
                PollingRate::from_hz(*hz).is_some(),
                &format!("unsupported polling rate {hz} Hz"),
            )?;
        }

        Ok(())
    }

    /// Converts this descriptor into resolved [`DeviceCapabilities`].
    pub fn capabilities(&self) -> Result<DeviceCapabilities, DeviceError> {
        let mut polling_rates = Vec::with_capacity(self.polling_rates.len());
        for hz in &self.polling_rates {
            let rate = PollingRate::from_hz(*hz).ok_or_else(|| DeviceError::Invalid {
                id: self.id.clone(),
                message: format!("unsupported polling rate {hz} Hz"),
            })?;
            polling_rates.push(rate);
        }

        Ok(DeviceCapabilities {
            dpi: self.dpi,
            polling_rates,
            rgb_zones: self.rgb_zones,
            has_battery: self.has_battery,
            onboard_profiles: self.onboard_profiles,
            button_count: self.button_count,
            has_gshift: self.has_gshift,
            max_macros: self.max_macros,
        })
    }

    fn require(&self, cond: bool, message: &str) -> Result<(), DeviceError> {
        if cond {
            Ok(())
        } else {
            Err(DeviceError::Invalid {
                id: self.id.clone(),
                message: message.to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> MouseDescriptor {
        MouseDescriptor {
            id: "test-mouse".to_string(),
            name: "Test Mouse".to_string(),
            vendor_id: 0x046d,
            usb_pids: vec![0x1234],
            wireless_pids: vec![],
            receiver_pids: vec![],
            button_count: 11,
            onboard_profiles: 5,
            has_gshift: true,
            dpi: DpiRange::new(100, 25600, 50),
            polling_rates: vec![125, 250, 500, 1000],
            rgb_zones: 1,
            has_battery: false,
            profile_format: 4,
            sector_size: 255,
            max_macros: 0,
        }
    }

    #[test]
    fn valid_descriptor_passes() {
        assert!(valid().validate().is_ok());
    }

    #[test]
    fn empty_id_fails() {
        let mut d = valid();
        d.id.clear();
        assert!(d.validate().is_err());
    }

    #[test]
    fn no_pids_fails() {
        let mut d = valid();
        d.usb_pids.clear();
        assert!(d.validate().is_err());
    }

    #[test]
    fn zero_pid_fails() {
        let mut d = valid();
        d.usb_pids = vec![0];
        assert!(d.validate().is_err());
    }

    #[test]
    fn bad_dpi_range_fails() {
        let mut d = valid();
        d.dpi = DpiRange::new(1000, 100, 50);
        assert!(d.validate().is_err());

        let mut d = valid();
        d.dpi = DpiRange::new(100, 1000, 0);
        assert!(d.validate().is_err());
    }

    #[test]
    fn unsupported_polling_rate_fails() {
        let mut d = valid();
        d.polling_rates = vec![1000, 333];
        assert!(d.validate().is_err());
    }

    #[test]
    fn matches_by_connection_kind() {
        let d = valid();
        assert_eq!(d.matches(0x046d, 0x1234), Some(ConnectionKind::Usb));
        assert_eq!(d.matches(0x046d, 0x9999), None);
        assert_eq!(d.matches(0x0001, 0x1234), None);
    }

    #[test]
    fn capabilities_are_resolved() {
        let caps = valid().capabilities().unwrap();
        assert_eq!(caps.dpi, DpiRange::new(100, 25600, 50));
        assert_eq!(caps.polling_rates.len(), 4);
        assert!(caps.supports_rate(PollingRate::Hz1000));
        assert_eq!(caps.rgb_zones, 1);
        assert!(!caps.has_battery);
        assert_eq!(caps.onboard_profiles, 5);
        assert_eq!(caps.button_count, 11);
        assert!(caps.has_gshift);
    }
}

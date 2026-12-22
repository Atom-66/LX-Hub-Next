//! Device registry: loads and indexes [`MouseDescriptor`]s.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{ConnectionKind, DeviceError, MouseDescriptor};

include!(concat!(env!("OUT_DIR"), "/embedded_devices.rs"));

/// A resolved match between a `(vendor, product)` pair and a device descriptor.
#[derive(Debug, Clone, Copy)]
pub struct Lookup<'a> {
    pub device: &'a MouseDescriptor,
    pub kind: ConnectionKind,
}

/// An in-memory index of device descriptors.
#[derive(Debug, Clone, Default)]
pub struct DeviceRegistry {
    devices: Vec<MouseDescriptor>,
}

impl DeviceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            devices: Vec::with_capacity(capacity),
        }
    }

    pub fn len(&self) -> usize {
        self.devices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    pub fn devices(&self) -> &[MouseDescriptor] {
        &self.devices
    }

    pub fn get(&self, id: &str) -> Option<&MouseDescriptor> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Validates and inserts a descriptor.
    pub fn insert(&mut self, device: MouseDescriptor) -> Result<(), DeviceError> {
        device.validate()?;

        if self.get(&device.id).is_some() {
            return Err(DeviceError::DuplicateId(device.id.clone()));
        }

        for existing in &self.devices {
            for pid in &device.usb_pids {
                if existing.usb_pids.contains(pid) {
                    return Err(DeviceError::DuplicatePid {
                        vid: device.vendor_id,
                        pid: *pid,
                        category: ConnectionKind::Usb.as_str(),
                    });
                }
            }
            for pid in &device.wireless_pids {
                if existing.wireless_pids.contains(pid) {
                    return Err(DeviceError::DuplicatePid {
                        vid: device.vendor_id,
                        pid: *pid,
                        category: ConnectionKind::Wireless.as_str(),
                    });
                }
            }
            // receiver PIDs are intentionally shared across models (a single
            // LIGHTSPEED dongle pairs with several mice), so they are not
            // checked for uniqueness.
        }

        self.devices.push(device);
        Ok(())
    }

    /// Finds every descriptor that matches `(vid, pid)` across all connection
    /// kinds. Receiver PIDs are shared, so this may return multiple entries.
    pub fn lookup(&self, vid: u16, pid: u16) -> Vec<Lookup<'_>> {
        let mut found = Vec::new();
        for device in &self.devices {
            if let Some(kind) = device.matches(vid, pid) {
                found.push(Lookup { device, kind });
            }
        }
        found
    }

    /// Resolves a device to one descriptor, using the HID++ device name to
    /// disambiguate shared receiver PIDs (a single LIGHTSPEED dongle pairs with
    /// several mouse models).
    ///
    /// Returns `None` when several descriptors match and the name does not
    /// uniquely identify one of them, so an unknown model never inherits another
    /// model's graphic or button layout.
    pub fn resolve(&self, vid: u16, pid: u16, device_name: Option<&str>) -> Option<Lookup<'_>> {
        let candidates = self.lookup(vid, pid);
        if candidates.len() == 1 {
            return candidates.into_iter().next();
        }
        if candidates.is_empty() {
            return None;
        }
        let name = normalize_model_name(device_name?)?;
        if let Some(exact) = candidates.iter().find(|candidate| {
            normalize_model_name(&candidate.device.name).as_deref() == Some(&name)
        }) {
            return Some(*exact);
        }
        let loose: Vec<&Lookup<'_>> = candidates
            .iter()
            .filter(|candidate| {
                normalize_model_name(&candidate.device.name).is_some_and(|candidate| {
                    candidate == name
                        || candidate.starts_with(&name)
                        || name.starts_with(&candidate)
                })
            })
            .collect();
        (loose.len() == 1).then(|| *loose[0])
    }

    /// Loads every `*.toml` file in `dir`.
    pub fn load_dir(dir: impl AsRef<Path>) -> Result<Self, DeviceError> {
        let paths = collect_toml(dir.as_ref())?;
        let mut registry = DeviceRegistry::with_capacity(paths.len());
        registry.insert_paths(&paths)?;
        Ok(registry)
    }

    /// Loads and inserts every `*.toml` file in `dir` into this registry.
    ///
    /// PIDs and ids are checked for uniqueness against descriptors already
    /// present, so audio descriptors cannot collide with mouse descriptors.
    pub fn extend_from_dir(&mut self, dir: impl AsRef<Path>) -> Result<(), DeviceError> {
        let paths = collect_toml(dir.as_ref())?;
        self.insert_paths(&paths)
    }

    fn insert_paths(&mut self, paths: &[PathBuf]) -> Result<(), DeviceError> {
        for path in paths {
            let raw = fs::read_to_string(path).map_err(|e| DeviceError::Io {
                path: path.display().to_string(),
                source: e,
            })?;
            let device: MouseDescriptor = toml::from_str(&raw).map_err(|e| DeviceError::Toml {
                path: path.display().to_string(),
                source: e,
            })?;
            self.insert(device)?;
        }
        Ok(())
    }

    /// Loads the default descriptors. `LXHUB_DEVICES_DIR` can override the
    /// descriptor directory (useful for development); otherwise the descriptors
    /// are compiled into the binary so installed packages, AppImages and
    /// relocated builds never depend on the build machine's workspace path.
    pub fn load_default() -> Result<Self, DeviceError> {
        if let Ok(dir) = std::env::var("LXHUB_DEVICES_DIR") {
            return Self::load_dir(dir);
        }
        Self::load_embedded()
    }

    fn load_embedded() -> Result<Self, DeviceError> {
        let mut registry = DeviceRegistry::with_capacity(EMBEDDED_DEVICE_TOML.len());
        for (path, raw) in EMBEDDED_DEVICE_TOML {
            let device: MouseDescriptor = toml::from_str(raw).map_err(|e| DeviceError::Toml {
                path: (*path).to_string(),
                source: e,
            })?;
            registry.insert(device)?;
        }
        Ok(registry)
    }
}

/// Normalizes a product name for matching: lowercase ASCII alphanumerics with
/// generic vendor/category words removed.
fn normalize_model_name(raw: &str) -> Option<String> {
    let lowered = raw.to_ascii_lowercase();
    let stripped = lowered
        .replace("logitech", " ")
        .replace("gaming", " ")
        .replace("mouse", " ");
    let normalized: String = stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    (!normalized.is_empty()).then_some(normalized)
}

/// Collects the sorted `*.toml` paths in `dir`, erroring on missing/empty dirs.
fn collect_toml(dir: &Path) -> Result<Vec<PathBuf>, DeviceError> {
    if !dir.is_dir() {
        return Err(DeviceError::DirNotFound(dir.display().to_string()));
    }
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| DeviceError::Io {
            path: dir.display().to_string(),
            source: e,
        })?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|ext| ext.to_str() == Some("toml"))
        })
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(DeviceError::EmptyDir(dir.display().to_string()));
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::DpiRange;

    fn descriptor(id: &str, usb: &[u16], receiver: &[u16]) -> MouseDescriptor {
        MouseDescriptor {
            id: id.to_string(),
            name: format!("Mouse {id}"),
            vendor_id: 0x046d,
            category: lxhub_core::DeviceCategory::Mouse,
            usb_pids: usb.to_vec(),
            wireless_pids: vec![],
            receiver_pids: receiver.to_vec(),
            button_count: 11,
            onboard_profiles: 5,
            has_gshift: true,
            has_smartshift: false,
            dpi: DpiRange::new(100, 25600, 50),
            polling_rates: vec![125, 250, 500, 1000],
            rgb_zones: 1,
            has_battery: false,
            profile_format: 4,
            sector_size: 255,
            max_macros: 0,
            visual: None,
            buttons: Vec::new(),
            audio: None,
            keyboard: None,
        }
    }

    #[test]
    fn embedded_registry_contains_all_descriptors_without_source_tree() {
        let reg = DeviceRegistry::load_embedded().expect("embedded descriptors should load");
        assert_eq!(reg.len(), 32, "19 mice + 6 audio + 7 keyboards");
        let g502x = reg.get("g502x").expect("g502x descriptor");
        assert_eq!(g502x.button_count, 11);
        assert_eq!(g502x.name, "Logitech G502 X");
        assert!(reg.get("blue-yeti").is_some());
        assert!(reg.get("g915-lightspeed").is_some());
        assert!(!reg.lookup(0x046d, 0xc099).is_empty());
    }

    #[test]
    fn insert_and_get() {
        let mut reg = DeviceRegistry::new();
        reg.insert(descriptor("a", &[0x1111], &[])).unwrap();
        assert_eq!(reg.len(), 1);
        assert!(reg.get("a").is_some());
        assert!(reg.get("b").is_none());
    }

    #[test]
    fn duplicate_id_is_rejected() {
        let mut reg = DeviceRegistry::new();
        reg.insert(descriptor("a", &[0x1111], &[])).unwrap();
        assert!(matches!(
            reg.insert(descriptor("a", &[0x2222], &[])),
            Err(DeviceError::DuplicateId(_))
        ));
    }

    #[test]
    fn duplicate_usb_pid_is_rejected() {
        let mut reg = DeviceRegistry::new();
        reg.insert(descriptor("a", &[0x1111], &[])).unwrap();
        assert!(matches!(
            reg.insert(descriptor("b", &[0x1111], &[])),
            Err(DeviceError::DuplicatePid { .. })
        ));
    }

    #[test]
    fn shared_receiver_pid_is_allowed() {
        let mut reg = DeviceRegistry::new();
        reg.insert(descriptor("a", &[0x1111], &[0x547])).unwrap();
        reg.insert(descriptor("b", &[0x2222], &[0x547])).unwrap();
        assert_eq!(reg.len(), 2);
        assert_eq!(reg.lookup(0x046d, 0x547).len(), 2);
    }

    #[test]
    fn lookup_by_kind() {
        let mut reg = DeviceRegistry::new();
        reg.insert(descriptor("a", &[0x1111], &[0x547])).unwrap();
        reg.insert(descriptor("b", &[0x2222], &[])).unwrap();

        let matches = reg.lookup(0x046d, 0x1111);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].device.id, "a");
        assert_eq!(matches[0].kind, ConnectionKind::Usb);

        let matches = reg.lookup(0x046d, 0x547);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].kind, ConnectionKind::Receiver);

        assert!(reg.lookup(0x046d, 0xdead).is_empty());
        assert!(reg.lookup(0x0000, 0x1111).is_empty());
    }

    #[test]
    fn receiver_pid_is_disambiguated_by_hidpp_device_name() {
        let mut reg = DeviceRegistry::new();
        let mut x = descriptor("g502x", &[0xc099], &[0xc547]);
        x.name = "Logitech G502 X".into();
        let mut xl = descriptor("g502x-lightspeed", &[0xc098], &[0xc547]);
        xl.name = "Logitech G502 X LIGHTSPEED".into();
        let mut xp = descriptor("g502x-plus", &[0xc095], &[0xc547]);
        xp.name = "Logitech G502 X PLUS".into();
        reg.insert(x).unwrap();
        reg.insert(xl).unwrap();
        reg.insert(xp).unwrap();

        assert_eq!(
            reg.resolve(0x046d, 0xc547, Some("G502 X"))
                .map(|l| l.device.id.clone()),
            Some("g502x".to_string())
        );
        assert_eq!(
            reg.resolve(0x046d, 0xc547, Some("G502 X LIGHTSPEED"))
                .map(|l| l.device.id.clone()),
            Some("g502x-lightspeed".to_string())
        );
        assert_eq!(
            reg.resolve(0x046d, 0xc547, Some("G502 X PLUS"))
                .map(|l| l.device.id.clone()),
            Some("g502x-plus".to_string())
        );
        // Unknown or missing names never fall back to another model's descriptor.
        assert!(reg.resolve(0x046d, 0xc547, Some("Unknown Mouse")).is_none());
        assert!(reg.resolve(0x046d, 0xc547, None).is_none());
    }
}

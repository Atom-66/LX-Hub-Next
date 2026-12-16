//! Integration tests that load the real `devices/` directory.

use std::path::PathBuf;

use lxhub_devices::DeviceRegistry;

fn devices_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../devices")
}

#[test]
fn real_devices_directory_loads() {
    let reg = DeviceRegistry::load_dir(devices_dir()).expect("devices dir should load");
    assert!(reg.len() >= 6, "expected at least six device descriptors");

    // Every descriptor resolves to valid capabilities.
    for device in reg.devices() {
        let caps = device.capabilities().expect("capabilities should resolve");
        assert_eq!(caps.button_count, device.button_count);
    }
}

#[test]
fn g502x_plus_matches_usb_and_shared_receiver() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();

    // G502 X PLUS over USB.
    let usb = reg.lookup(0x046d, 0xc095);
    assert_eq!(usb.len(), 1);
    assert_eq!(usb[0].device.id, "g502x-plus");

    // Shared LIGHTSPEED receiver 0xc547 should resolve to both X-series mice.
    let receiver = reg.lookup(0x046d, 0xc547);
    let ids: Vec<&str> = receiver.iter().map(|m| m.device.id.as_str()).collect();
    assert!(ids.contains(&"g502x-lightspeed"));
    assert!(ids.contains(&"g502x-plus"));
}

#[test]
fn g502x_plus_has_rgb_and_battery() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    let device = reg.get("g502x-plus").expect("g502x-plus should exist");
    let caps = device.capabilities().unwrap();
    assert_eq!(caps.rgb_zones, 8);
    assert!(caps.has_battery);
}

#[test]
fn g502x_wired_has_no_rgb() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    let device = reg.get("g502x").expect("g502x should exist");
    let caps = device.capabilities().unwrap();
    assert_eq!(caps.rgb_zones, 0);
    assert!(!caps.has_battery);
}

#[test]
fn missing_directory_errors() {
    let err = DeviceRegistry::load_dir(devices_dir().join("does-not-exist")).unwrap_err();
    assert!(matches!(err, lxhub_devices::DeviceError::DirNotFound(_)));
}

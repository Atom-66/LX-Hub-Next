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
fn no_duplicate_usb_or_wireless_pids_across_descriptors() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    let mut usb_seen: std::collections::HashMap<u16, String> = std::collections::HashMap::new();
    let mut wireless_seen: std::collections::HashMap<u16, String> =
        std::collections::HashMap::new();

    for device in reg.devices() {
        for pid in &device.usb_pids {
            if let Some(other) = usb_seen.insert(*pid, device.id.clone()) {
                panic!("USB PID {pid:#06x} shared by {other} and {}", device.id);
            }
        }
        for pid in &device.wireless_pids {
            if let Some(other) = wireless_seen.insert(*pid, device.id.clone()) {
                panic!("wireless PID {pid:#06x} shared by {other} and {}", device.id);
            }
        }
    }

    assert!(!usb_seen.is_empty(), "expected at least one USB PID");
    assert!(!wireless_seen.is_empty(), "expected at least one wireless PID");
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
fn every_model_exposes_visual_photo_and_spots() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    for device in reg.devices() {
        let visual = device
            .visual
            .as_ref()
            .unwrap_or_else(|| panic!("{} should define [visual]", device.id));
        let url = visual
            .photo_url
            .as_deref()
            .unwrap_or_else(|| panic!("{} should define photo_url", device.id));
        assert!(url.starts_with("https://"), "{} photo_url must be https", device.id);
        assert!(!visual.spots.is_empty(), "{} should define spots", device.id);
        assert_eq!(
            visual.spots.len(),
            usize::from(device.button_count),
            "{} should define one visual spot per physical button",
            device.id
        );

        let defined: Vec<u8> = visual.spots.iter().map(|s| s.button).collect();
        for expected in 1..=device.button_count {
            assert!(
                defined.contains(&expected),
                "{} missing spot for button {expected}",
                device.id
            );
        }

        for spot in &visual.spots {
            assert!(
                (0.0..=100.0).contains(&spot.x),
                "{} spot {} x out of range",
                device.id,
                spot.button
            );
            assert!(
                (0.0..=100.0).contains(&spot.y),
                "{} spot {} y out of range",
                device.id,
                spot.button
            );
            assert!(matches!(spot.side.as_str(), "left" | "right"));
        }
    }
}

#[test]
fn missing_directory_errors() {
    let err = DeviceRegistry::load_dir(devices_dir().join("does-not-exist")).unwrap_err();
    assert!(matches!(err, lxhub_devices::DeviceError::DirNotFound(_)));
}

//! Integration tests that load the real `devices/` directory.

use std::path::PathBuf;

use lxhub_devices::DeviceRegistry;

fn devices_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../devices")
}

fn frontend_public_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../lxhub-gui/frontend/public")
}

fn point_in_polygon(x: f32, y: f32, polygon: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let [xi, yi] = polygon[i];
        let [xj, yj] = polygon[j];
        let crosses = (yi > y) != (yj > y)
            && x < (xj - xi) * (y - yi) / (yj - yi) + xi;
        if crosses {
            inside = !inside;
        }
        j = i;
    }
    inside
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
        assert!(
            url.starts_with("https://") || url.starts_with("/mice/"),
            "{} photo_url must be https or a local /mice/ asset",
            device.id
        );
        if url.starts_with("/mice/") {
            assert!(url.ends_with(".svg"), "{} local photo_url must be svg", device.id);
            let asset = frontend_public_dir().join(url.trim_start_matches('/'));
            assert!(asset.is_file(), "{} missing local preview asset {}", device.id, asset.display());
        }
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
fn local_mouse_previews_are_self_contained_svgs() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    let mut referenced = std::collections::HashSet::new();

    for device in reg.devices() {
        let Some(url) = device
            .visual
            .as_ref()
            .and_then(|visual| visual.photo_url.as_deref())
        else {
            continue;
        };
        if !url.starts_with("/mice/") {
            continue;
        }

        assert!(referenced.insert(url.to_string()), "duplicate preview asset {url}");
        let asset = frontend_public_dir().join(url.trim_start_matches('/'));
        let svg = std::fs::read_to_string(&asset)
            .unwrap_or_else(|err| panic!("{} should be readable: {err}", asset.display()));
        assert!(svg.len() <= 16 * 1024, "{url} should stay lightweight");
        for expected in [
            "<svg",
            "width=\"300\"",
            "height=\"420\"",
            "viewBox=\"0 0 300 420\"",
        ] {
            assert!(svg.contains(expected), "{url} missing {expected}");
        }
        for forbidden in [
            "<image",
            "<script",
            "<foreignObject",
            "@import",
            "xlink:href",
            "href=\"http",
            "href='http",
            "url(http",
            "url(\"http",
            "url('http",
        ] {
            assert!(!svg.contains(forbidden), "{url} must be self-contained, found {forbidden}");
        }
    }

    assert!(!referenced.is_empty(), "expected local mouse preview assets");
    let assets_dir = frontend_public_dir().join("mice");
    let mut disk_count = 0;
    for entry in std::fs::read_dir(&assets_dir).expect("public/mice should exist") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("svg") {
            disk_count += 1;
            let name = path.file_name().unwrap().to_str().unwrap();
            let url = format!("/mice/{name}");
            assert!(referenced.contains(&url), "unreferenced mouse preview asset {name}");
        }
    }
    assert_eq!(
        disk_count,
        referenced.len(),
        "every local mouse preview asset should be referenced exactly once"
    );
}

#[test]
fn local_mouse_visual_spots_are_anchored_and_separated() {
    let reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    let mut local_models = 0;

    for device in reg.devices() {
        let Some(visual) = &device.visual else { continue };
        let Some(url) = visual.photo_url.as_deref() else { continue };
        if !url.starts_with("/mice/") {
            continue;
        }
        local_models += 1;
        assert_eq!(url, format!("/mice/{}.svg", device.id));

        for spot in &visual.spots {
            assert!(
                spot.polygon.len() >= 3,
                "{} spot {} should trace the physical button polygon",
                device.id,
                spot.button
            );
            assert!(
                point_in_polygon(spot.x, spot.y, &spot.polygon),
                "{} spot {} anchor ({}, {}) must lie inside its polygon",
                device.id,
                spot.button,
                spot.x,
                spot.y
            );
            let badge = spot.badge.unwrap_or_else(|| {
                panic!("{} spot {} should define an explicit badge", device.id, spot.button)
            });
            assert!(
                (-21.3..=103.3).contains(&badge[0]) && (2.7..=97.3).contains(&badge[1]),
                "{} spot {} badge {:?} should stay inside the stage bounds",
                device.id,
                spot.button,
                badge
            );
        }

        for (index, spot) in visual.spots.iter().enumerate() {
            let badge = spot.badge.unwrap();
            for other in visual.spots.iter().skip(index + 1) {
                let other_badge = other.badge.unwrap();
                let dx = badge[0] - other_badge[0];
                let dy = (badge[1] - other_badge[1]) * 1.4;
                let distance = (dx * dx + dy * dy).sqrt();
                assert!(
                    distance >= 5.6,
                    "{} spots {} and {} badges overlap (distance {distance:.2})",
                    device.id,
                    spot.button,
                    other.button
                );
            }
        }
    }

    assert!(
        local_models >= 13,
        "expected local preview metadata for placeholder mice"
    );
}

#[test]
fn missing_directory_errors() {
    let err = DeviceRegistry::load_dir(devices_dir().join("does-not-exist")).unwrap_err();
    assert!(matches!(err, lxhub_devices::DeviceError::DirNotFound(_)));
}

#[test]
fn audio_descriptors_load_and_resolve_capabilities() {
    let reg = DeviceRegistry::load_dir(devices_dir().join("audio"))
        .expect("devices/audio dir should load");
    assert!(reg.len() >= 6, "expected six audio descriptors");

    for device in reg.devices() {
        assert!(device.category.is_audio(), "{} should be an audio device", device.id);
        let caps = device.capabilities().expect("capabilities should resolve");
        assert!(caps.supports_audio(), "{} should report audio support", device.id);
        let audio = caps.audio().expect("audio capabilities should be present");
        assert!(
            !audio.has_eq || matches!(audio.eq_bands, 5 | 10),
            "{} eq_bands must be 5 or 10",
            device.id
        );
        // Audio descriptors omit mouse-only fields and must still validate.
        assert_eq!(caps.button_count, 0);
    }
}

#[test]
fn known_audio_pids_resolve_to_audio_devices() {
    let reg = DeviceRegistry::load_dir(devices_dir().join("audio")).unwrap();

    let pro_x = reg.lookup(0x046d, 0x0aaa);
    assert_eq!(pro_x.len(), 1);
    assert_eq!(pro_x[0].device.id, "g-pro-x-headset");
    assert_eq!(pro_x[0].device.category, lxhub_core::DeviceCategory::Headset);
    assert!(!pro_x[0].device.has_battery);

    let yeti = reg.lookup(0x046d, 0x0ab7);
    assert_eq!(yeti.len(), 1);
    assert_eq!(yeti[0].device.id, "blue-yeti");
    assert_eq!(yeti[0].device.category, lxhub_core::DeviceCategory::Microphone);
    let audio = yeti[0].device.capabilities().unwrap().audio().cloned().unwrap();
    assert!(!audio.has_eq);
    assert!(audio.has_mic_gain);
    assert!(audio.has_mic_mute);
}

#[test]
fn keyboard_descriptors_load_and_resolve_capabilities() {
    let reg = DeviceRegistry::load_dir(devices_dir().join("keyboards"))
        .expect("devices/keyboards dir should load");
    assert!(reg.len() >= 6, "expected keyboard descriptors");

    for device in reg.devices() {
        assert!(device.category.is_keyboard(), "{} should be a keyboard", device.id);
        let caps = device.capabilities().expect("capabilities should resolve");
        assert!(caps.supports_keyboard(), "{} should report keyboard support", device.id);
        let keyboard = caps
            .keyboard()
            .expect("keyboard capabilities should be present");
        assert_eq!(caps.button_count, 0);
        assert!(matches!(keyboard.layout.as_str(), "full" | "tkl"));
    }
}

#[test]
fn known_keyboard_pids_resolve_to_keyboards() {
    let reg = DeviceRegistry::load_dir(devices_dir().join("keyboards")).unwrap();

    let g915 = reg.lookup(0x046d, 0xc33e);
    assert_eq!(g915.len(), 1);
    assert_eq!(g915[0].device.id, "g915-lightspeed");
    let kb = g915[0].device.capabilities().unwrap().keyboard().copied().unwrap();
    assert_eq!(kb.g_key_count, 5);
    assert!(kb.supports_game_mode());
    assert!(kb.has_per_key_rgb);

    // The G915 LIGHTSPEED dongle resolves to the same keyboard.
    let dongle = reg.lookup(0x046d, 0xc541);
    assert_eq!(dongle.len(), 1);
    assert_eq!(dongle[0].device.id, "g915-lightspeed");

    let g213 = reg.lookup(0x046d, 0xc336);
    assert_eq!(g213.len(), 1);
    assert_eq!(g213[0].device.id, "g213");
    let kb = g213[0].device.capabilities().unwrap().keyboard().copied().unwrap();
    assert!(!kb.supports_game_mode());
    assert!(!kb.has_per_key_rgb);
}

#[test]
fn combined_mouse_audio_and_keyboard_registries_have_unique_pids() {
    let mut reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    reg.extend_from_dir(devices_dir().join("audio")).unwrap();
    reg.extend_from_dir(devices_dir().join("keyboards")).unwrap();

    let mut seen: std::collections::HashMap<u16, String> = std::collections::HashMap::new();
    for device in reg.devices() {
        for pid in device.usb_pids.iter().chain(device.wireless_pids.iter()) {
            if let Some(other) = seen.insert(*pid, device.id.clone()) {
                panic!("PID {pid:#06x} shared by {other} and {}", device.id);
            }
        }
    }
}

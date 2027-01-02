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
        let crosses = (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi;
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
                panic!(
                    "wireless PID {pid:#06x} shared by {other} and {}",
                    device.id
                );
            }
        }
    }

    assert!(!usb_seen.is_empty(), "expected at least one USB PID");
    assert!(
        !wireless_seen.is_empty(),
        "expected at least one wireless PID"
    );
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

fn all_registries() -> Vec<DeviceRegistry> {
    let dir = devices_dir();
    vec![
        DeviceRegistry::load_dir(&dir).expect("devices dir should load"),
        DeviceRegistry::load_dir(dir.join("keyboards")).expect("keyboards dir should load"),
        DeviceRegistry::load_dir(dir.join("audio")).expect("audio dir should load"),
    ]
}

fn read_u24_le(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16)
}

/// Minimal header parser for the two bundled photo formats (PNG / WebP).
fn image_dimensions(path: &std::path::Path) -> (u32, u32) {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|err| panic!("{} should be readable: {err}", path.display()));
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (width, height);
    }
    assert!(
        bytes.len() > 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "{} is not a PNG or WebP image",
        path.display()
    );
    match &bytes[12..16] {
        b"VP8X" => (
            read_u24_le(&bytes[24..27]) + 1,
            read_u24_le(&bytes[27..30]) + 1,
        ),
        b"VP8 " => (
            u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff),
            u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff),
        ),
        b"VP8L" => {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)
        }
        other => panic!("{} has unsupported WebP chunk {:?}", path.display(), other),
    }
}

fn mask_is_valid(path: &std::path::Path) -> Result<(), String> {
    let raw = std::fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
    if !raw.trim_start().starts_with("<svg") {
        return Err(format!("{} is not an SVG mask", path.display()));
    }
    if !raw.contains("viewBox=\"0 0 100 100\"") {
        return Err(format!("{} must use a 0 0 100 100 viewBox", path.display()));
    }
    if !raw.contains("fill=\"#fff\"") && !raw.contains("fill=\"white\"") {
        return Err(format!(
            "{} must paint opaque white mask shapes",
            path.display()
        ));
    }
    for forbidden in [
        "<script",
        "<image",
        "<foreignObject",
        "href",
        "http://",
        "https://",
        "url(",
        "onload",
    ] {
        if raw.contains(forbidden) {
            return Err(format!(
                "{} must stay self-contained, found {forbidden}",
                path.display()
            ));
        }
    }
    Ok(())
}

#[test]
fn every_device_declares_a_valid_visual_asset_pack() {
    let mut total = 0;
    let mut with_photo = 0;
    let mut missing = 0;
    let public = frontend_public_dir();
    let mut referenced_files: std::collections::HashSet<String> = std::collections::HashSet::new();

    for reg in all_registries() {
        for device in reg.devices() {
            total += 1;
            device
                .validate()
                .unwrap_or_else(|err| panic!("{} should validate: {err}", device.id));
            let visual = device
                .visual
                .as_ref()
                .unwrap_or_else(|| panic!("{} must declare a [visual] section", device.id));
            match visual.status {
                lxhub_devices::VisualStatus::NeedsAsset => {
                    missing += 1;
                    assert!(
                        visual
                            .reason
                            .as_deref()
                            .is_some_and(|reason| !reason.trim().is_empty()),
                        "{} needs_asset must explain what is missing",
                        device.id
                    );
                    assert!(visual.photo_url.is_none(), "{} has no photo yet", device.id);
                    assert!(visual.zones.is_empty() && visual.spots.is_empty());
                }
                lxhub_devices::VisualStatus::Partial | lxhub_devices::VisualStatus::Verified => {
                    with_photo += 1;
                    let photo_url = visual.photo_url.as_deref().unwrap();
                    assert!(
                        !photo_url.contains("://"),
                        "{} photo must be bundled, not remote",
                        device.id
                    );
                    let photo = public.join(photo_url.trim_start_matches('/'));
                    assert!(
                        photo.is_file(),
                        "{} bundled photo missing: {}",
                        device.id,
                        photo.display()
                    );
                    let (width, height) = image_dimensions(&photo);
                    assert_eq!(
                        (width, height),
                        (visual.photo_width, visual.photo_height),
                        "{} photo dimensions must match the descriptor",
                        device.id
                    );
                    assert!(
                        width >= 320 && height >= 320,
                        "{} photo must be high resolution",
                        device.id
                    );
                    referenced_files.insert(photo_url.to_string());
                    let prefix = format!("/devices/{}/", device.id);
                    assert!(photo_url.starts_with(&prefix));

                    let credit = visual
                        .credit
                        .as_ref()
                        .unwrap_or_else(|| panic!("{} must credit the photo", device.id));
                    assert!(
                        lxhub_devices::ALLOWED_VISUAL_LICENSES.contains(&credit.license.as_str()),
                        "{} license {} is not redistributable",
                        device.id,
                        credit.license
                    );
                    assert!(credit.source_url.starts_with("https://"));
                    assert!(visual.zones.len() <= usize::from(device.rgb_zones));
                    if visual.status == lxhub_devices::VisualStatus::Verified {
                        let mut indices: Vec<u8> =
                            visual.zones.iter().map(|zone| zone.zone).collect();
                        indices.sort_unstable();
                        assert_eq!(indices, (0..device.rgb_zones).collect::<Vec<_>>());
                    }
                    for (index, zone) in visual.zones.iter().enumerate() {
                        assert!(zone.mask.starts_with(&prefix));
                        assert!(
                            zone.mask.ends_with(".svg"),
                            "{} zone {index} mask must be an SVG alpha mask",
                            device.id
                        );
                        let mask = public.join(zone.mask.trim_start_matches('/'));
                        assert!(
                            mask.is_file(),
                            "{} zone {index} mask missing: {}",
                            device.id,
                            mask.display()
                        );
                        mask_is_valid(&mask).unwrap_or_else(|err| panic!("{}", err));
                        referenced_files.insert(zone.mask.clone());
                    }
                    if device.category == lxhub_core::DeviceCategory::Mouse {
                        assert_eq!(
                            visual.spots.len(),
                            usize::from(device.button_count),
                            "{} must map every physical button",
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
                            assert!((0.0..=100.0).contains(&spot.x));
                            assert!((0.0..=100.0).contains(&spot.y));
                            assert!(matches!(spot.side.as_str(), "left" | "right"));
                            if !spot.polygon.is_empty() {
                                assert!(spot.polygon.len() >= 3);
                                assert!(
                                    point_in_polygon(spot.x, spot.y, &spot.polygon),
                                    "{} spot {} anchor must lie inside its polygon",
                                    device.id,
                                    spot.button
                                );
                            }
                        }
                        if visual.status == lxhub_devices::VisualStatus::Verified {
                            assert!(visual.buttons_source.is_some());
                            assert!(visual.zones_source.is_some());
                        }
                    }
                }
            }
        }
    }

    // No orphan asset folders or stale fabricated schematics may ship.
    let devices_assets = public.join("devices");
    if devices_assets.is_dir() {
        for entry in walk_files(&devices_assets) {
            let rel = format!("/{}", entry.strip_prefix(&public).unwrap().display());
            assert!(
                referenced_files.contains(&rel),
                "unreferenced visual asset on disk: {rel}"
            );
        }
    }
    let legacy = public.join("mice");
    if legacy.is_dir() {
        let stale: Vec<_> = std::fs::read_dir(&legacy)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            stale.is_empty(),
            "fabricated schematic assets must not ship: {stale:?}"
        );
    }

    assert!(total >= 32, "expected every supported device, got {total}");
    assert_eq!(total, with_photo + missing);
    assert!(
        with_photo > 0,
        "at least one device should carry a licensed real photo"
    );
}

fn walk_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk_files(&path));
        } else {
            out.push(path);
        }
    }
    out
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
        assert!(
            device.category.is_audio(),
            "{} should be an audio device",
            device.id
        );
        let caps = device.capabilities().expect("capabilities should resolve");
        assert!(
            caps.supports_audio(),
            "{} should report audio support",
            device.id
        );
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
    assert_eq!(
        pro_x[0].device.category,
        lxhub_core::DeviceCategory::Headset
    );
    assert!(!pro_x[0].device.has_battery);

    let yeti = reg.lookup(0x046d, 0x0ab7);
    assert_eq!(yeti.len(), 1);
    assert_eq!(yeti[0].device.id, "blue-yeti");
    assert_eq!(
        yeti[0].device.category,
        lxhub_core::DeviceCategory::Microphone
    );
    let audio = yeti[0]
        .device
        .capabilities()
        .unwrap()
        .audio()
        .cloned()
        .unwrap();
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
        assert!(
            device.category.is_keyboard(),
            "{} should be a keyboard",
            device.id
        );
        let caps = device.capabilities().expect("capabilities should resolve");
        assert!(
            caps.supports_keyboard(),
            "{} should report keyboard support",
            device.id
        );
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
    let kb = g915[0]
        .device
        .capabilities()
        .unwrap()
        .keyboard()
        .copied()
        .unwrap();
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
    let kb = g213[0]
        .device
        .capabilities()
        .unwrap()
        .keyboard()
        .copied()
        .unwrap();
    assert!(!kb.supports_game_mode());
    assert!(kb.has_per_key_rgb, "G213 has the legacy 0x8080 per-key stream");
}

#[test]
fn combined_mouse_audio_and_keyboard_registries_have_unique_pids() {
    let mut reg = DeviceRegistry::load_dir(devices_dir()).unwrap();
    reg.extend_from_dir(devices_dir().join("audio")).unwrap();
    reg.extend_from_dir(devices_dir().join("keyboards"))
        .unwrap();

    let mut seen: std::collections::HashMap<u16, String> = std::collections::HashMap::new();
    for device in reg.devices() {
        for pid in device.usb_pids.iter().chain(device.wireless_pids.iter()) {
            if let Some(other) = seen.insert(*pid, device.id.clone()) {
                panic!("PID {pid:#06x} shared by {other} and {}", device.id);
            }
        }
    }
}

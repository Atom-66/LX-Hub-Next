//! Asserts the checked-in `udev/70-lx-hub.rules` matches the daemon renderer
//! byte-for-byte, so future descriptor additions cannot silently drift out of
//! sync with the packaged udev rule.

use std::path::Path;

use lxhub_daemon::{DeviceAcl, render_rules};
use lxhub_devices::DeviceRegistry;

/// Loads the same registry the `gen_udev` example uses (devices/ + devices/audio/
/// + devices/keyboards/), deterministically ignoring the `LXHUB_DEVICES_DIR`
///   override.
fn registry() -> DeviceRegistry {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../devices");
    let mut registry = DeviceRegistry::load_dir(&root).expect("devices/ dir loads");
    registry
        .extend_from_dir(root.join("audio"))
        .expect("devices/audio/ dir loads");
    registry
        .extend_from_dir(root.join("keyboards"))
        .expect("devices/keyboards/ dir loads");
    registry
}

#[test]
fn checked_in_udev_rules_match_renderer_byte_for_byte() {
    let registry = registry();
    let expected = render_rules(&DeviceAcl::default(), registry.devices());
    let on_disk = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../udev/70-lx-hub.rules"),
    )
    .expect("read checked-in udev rules");

    assert_eq!(
        expected, on_disk,
        "udev/70-lx-hub.rules is out of date; regenerate with:\n\
         cargo run -p lxhub-daemon --example gen_udev"
    );
}

/// Extracts the `ATTRS{idProduct}=="..."` alternation and splits it into PIDs.
fn rendered_pids(text: &str) -> Vec<&str> {
    text.split("ATTRS{idProduct}==\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("rendered rules expose an idProduct alternation")
        .split('|')
        .collect()
}

#[test]
fn rendered_rules_cover_the_six_audio_pids() {
    let registry = registry();
    let text = render_rules(&DeviceAcl::default(), registry.devices());
    let pids = rendered_pids(&text);

    for pid in ["0a87", "0aaa", "0ab5", "0ab7", "0ac4", "0af7"] {
        assert!(
            pids.contains(&pid),
            "rendered hidraw rule is missing audio PID {pid}"
        );
    }
    assert!(text.contains(
        "KERNEL==\"uinput\", SUBSYSTEM==\"misc\", TAG+=\"uaccess\", OPTIONS+=\"static_node=uinput\""
    ));
    assert!(!text.contains("GROUP=\"input\""));
    assert!(!text.contains("usermod"));
    // Bluetooth grammar variants (uhid virtual bus has no USB parent, so the
    // rules match the HID kernel name vendor field instead of ATTRS{idVendor}).
    assert!(text.contains(
        "KERNEL==\"hidraw*\", SUBSYSTEM==\"hidraw\", KERNELS==\"*:046D:*\", TAG+=\"uaccess\""
    ));
    assert!(text.contains(
        "KERNEL==\"event*\", SUBSYSTEM==\"input\", KERNELS==\"*:046D:*\", ENV{ID_INPUT_MOUSE}==\"1\", TAG+=\"uaccess\""
    ));
    assert!(text.contains(
        "KERNEL==\"event*\", SUBSYSTEM==\"input\", KERNELS==\"*:046D:*\", ENV{ID_INPUT_KEYBOARD}==\"1\", TAG+=\"uaccess\""
    ));
    let bluetooth_lines = text
        .lines()
        .filter(|line| line.starts_with("KERNEL==") && line.contains("KERNELS=="))
        .collect::<Vec<_>>();
    assert_eq!(bluetooth_lines.len(), 3, "expected 3 Bluetooth rules");
    assert!(
        bluetooth_lines
            .iter()
            .all(|line| line.contains("KERNELS==\"*:046D:*\"")),
        "Bluetooth rules must stay Logitech vendor-scoped"
    );
}

#[test]
fn rendered_rules_only_cover_supported_pids_and_vendors() {
    let registry = registry();
    let text = render_rules(&DeviceAcl::default(), registry.devices());
    let mut supported = std::collections::BTreeSet::new();
    for device in registry.devices() {
        for pid in device
            .usb_pids
            .iter()
            .chain(device.wireless_pids.iter())
            .chain(device.receiver_pids.iter())
        {
            supported.insert(format!("{pid:04x}"));
        }
    }
    for line in text.lines().filter(|line| line.contains("ATTRS{idProduct}")) {
        let list = line
            .split("ATTRS{idProduct}==\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("idProduct list");
        for pid in list.split('|') {
            assert!(supported.contains(pid), "unsupported PID {pid} in {line}");
        }
    }
    for line in text
        .lines()
        .filter(|line| line.starts_with("KERNEL==") && line.contains("KERNELS=="))
    {
        assert!(line.contains("KERNELS==\"*:046D:*\""), "{line}");
    }
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("KERNEL==") && line.contains("KERNELS=="))
            .count(),
        3,
        "expected USB-side 3 Bluetooth rules (hidraw + mouse event + keyboard event)"
    );
}

#[test]
fn rendered_rules_cover_the_keyboard_pids() {
    let registry = registry();
    let text = render_rules(&DeviceAcl::default(), registry.devices());
    let pids = rendered_pids(&text);

    for pid in [
        "c336", "c339", "c33c", "c33e", "c33f", "c342", "c343", "c541", "c545",
    ] {
        assert!(
            pids.contains(&pid),
            "rendered hidraw rule is missing keyboard PID {pid}"
        );
    }
}

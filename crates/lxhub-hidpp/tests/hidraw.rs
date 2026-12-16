//! Integration tests for hidraw discovery and HID++ report-descriptor detection.

#![cfg(target_os = "linux")]

use std::fs;

use lxhub_hidpp::hidraw::{discover_devices_in, is_hidpp_report_descriptor, parse_uevent};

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
fn detects_hidpp_report_descriptor() {
    // Usage Page (Vendor Defined 0xFF00), Usage, Collection,
    // Report ID 0x10, Report ID 0x11, End Collection.
    let descriptor = [
        0x06, 0x00, 0xFF, // Usage Page (0xFF00), 2-byte item
        0x09, 0x02, // Usage (0x02)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x10, // Report ID (0x10)
        0x85, 0x11, // Report ID (0x11)
        0xC0, // End Collection
    ];
    assert!(is_hidpp_report_descriptor(&descriptor));
}

#[test]
fn rejects_plain_mouse_report_descriptor() {
    // Typical boot-style mouse: Usage Page (Generic Desktop) is the 1-byte
    // item `0x05 0x01`; there is no HID++ page or report ID.
    let descriptor = [
        0x05, 0x01, // Usage Page (Generic Desktop) 0x0001
        0x09, 0x02, // Usage (Mouse)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x02, // Report ID (0x02)
        0x09, 0x01, // Usage (Pointer)
        0xA1, 0x00, // Collection (Physical)
        0x05, 0x09, // Usage Page (Button)
        0x19, 0x01, // Usage Minimum (1)
        0x29, 0x03, // Usage Maximum (3)
        0x15, 0x00, // Logical Minimum (0)
        0x25, 0x01, // Logical Maximum (1)
        0x95, 0x03, // Report Count (3)
        0x75, 0x01, // Report Size (1)
        0x81, 0x02, // Input (Data,Variable,Absolute)
        0xC0, // End Collection
        0xC0, // End Collection
    ];
    assert!(!is_hidpp_report_descriptor(&descriptor));
}

#[test]
fn requires_both_hidpp_page_and_report_id() {
    // Vendor page without a HID++ report ID.
    let page_only = [0x06, 0x00, 0xFF, 0xA1, 0x01, 0x85, 0x02, 0xC0];
    assert!(!is_hidpp_report_descriptor(&page_only));

    // HID++ report IDs under the Generic Desktop page.
    let ids_only = [0x05, 0x01, 0xA1, 0x01, 0x85, 0x10, 0xC0];
    assert!(!is_hidpp_report_descriptor(&ids_only));
}

#[test]
fn skips_long_items_and_handles_truncation() {
    // 0xFE marks a long item: data-size byte, tag byte, then payload.
    let with_long = [
        0xFE, 0x02, 0x00, 0xAA, 0xBB, // long item (2 data bytes)
        0x06, 0x00, 0xFF, // Usage Page (0xFF00)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x11, // Report ID (0x11)
        0xC0, // End Collection
    ];
    assert!(is_hidpp_report_descriptor(&with_long));
    assert!(!is_hidpp_report_descriptor(&[]));
    // Truncated Usage Page item must not panic or match.
    assert!(!is_hidpp_report_descriptor(&[0x06, 0x00]));
}

#[test]
fn discovers_devices_from_sysfs_and_dev_dirs() {
    let root = std::env::temp_dir().join(format!("lxhub-hidpp-hidraw-{}", std::process::id()));
    let sysfs = root.join("sys");
    let dev = root.join("dev");
    let hidpp_entry = sysfs.join("hidraw2");
    let mouse_entry = sysfs.join("hidraw3");
    fs::create_dir_all(hidpp_entry.join("device")).unwrap();
    fs::create_dir_all(mouse_entry.join("device")).unwrap();
    fs::create_dir_all(&dev).unwrap();
    fs::write(
        hidpp_entry.join("device/uevent"),
        "HID_ID=0003:0000046D:0000C08B\nHID_NAME=Logitech G502 HERO Gaming Mouse\n",
    )
    .unwrap();
    fs::write(
        hidpp_entry.join("device/report_descriptor"),
        [0x06, 0x00, 0xFF, 0xA1, 0x01, 0x85, 0x10, 0x85, 0x11, 0xC0],
    )
    .unwrap();
    fs::write(
        mouse_entry.join("device/uevent"),
        "HID_ID=0003:0000046D:0000C08B\nHID_NAME=Logitech G502 HERO Gaming Mouse\n",
    )
    .unwrap();
    fs::write(
        mouse_entry.join("device/report_descriptor"),
        [0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, 0xC0],
    )
    .unwrap();
    fs::write(dev.join("hidraw2"), b"").unwrap();
    fs::write(dev.join("hidraw3"), b"").unwrap();

    let devices = discover_devices_in(&sysfs, &dev);
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].name, "hidraw2");
    assert_eq!(devices[0].path, dev.join("hidraw2"));
    assert_eq!(devices[0].vendor_id, 0x046D);
    assert_eq!(devices[0].product_id, 0xC08B);
    assert!(devices[0].is_hidpp);
    assert!(devices[0].accessible);
    assert_eq!(devices[1].name, "hidraw3");
    assert!(!devices[1].is_hidpp);

    fs::remove_dir_all(&root).unwrap();
}

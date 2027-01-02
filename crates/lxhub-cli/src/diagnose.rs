//! Privacy-safe hardware diagnostics.
//!
//! Reports device presence, HID++ feature availability, and onboard profile
//! directory health without printing serial numbers, raw report-descriptor
//! bytes, or udev rule contents.

use std::path::Path;

use lxhub_devices::DeviceRegistry;
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::{LOGITECH_VID, discover_devices};

use crate::device::open_device;

const KNOWN_FEATURES: [(u16, &str); 8] = [
    (0x0003, "DeviceFwVersion"),
    (0x0005, "DeviceName"),
    (0x1004, "UnifiedBattery"),
    (0x1b04, "ReprogrammableControls"),
    (0x2201, "AdjustableDpi"),
    (0x8060, "AdjustableReportRate"),
    (0x8070, "ColorLedEffects"),
    (0x8100, "OnboardProfiles"),
];

pub fn run(device_path: Option<&Path>) -> Result<(), String> {
    println!("LX-Hub-Next diagnose v{}", env!("CARGO_PKG_VERSION"));

    let nodes = discover_devices();
    let hidpp_nodes: Vec<_> = nodes
        .iter()
        .filter(|info| info.vendor_id == LOGITECH_VID && info.is_hidpp)
        .collect();
    println!("hidraw nodes discovered : {}", nodes.len());
    println!("Logitech HID++ nodes    : {}", hidpp_nodes.len());
    for info in &hidpp_nodes {
        println!(
            "  - {}  {:04x}:{:04x}  {}",
            info.path.display(),
            info.vendor_id,
            info.product_id,
            if info.accessible {
                "accessible"
            } else {
                "permission denied"
            }
        );
    }

    match DeviceRegistry::load_default() {
        Ok(registry) => println!("Device descriptors      : {} loaded", registry.len()),
        Err(err) => println!("Device descriptors      : unavailable ({err})"),
    }
    println!();

    let mut opened = match open_device(device_path) {
        Ok(opened) => opened,
        Err(err) => {
            println!("Selected device         : none ({err})");
            return Err(err);
        }
    };

    if let Some(info) = &opened.info {
        println!(
            "Selected device         : {}  {:04x}:{:04x}",
            info.path.display(),
            info.vendor_id,
            info.product_id
        );
        println!(
            "  HID++ report descriptor : {}",
            if info.is_hidpp { "ok" } else { "missing" }
        );
        println!(
            "  node access             : {}",
            if info.accessible { "ok" } else { "denied" }
        );
        println!("  model name              : {}", info.device_name);
    } else {
        println!("Selected device         : (manual path, no sysfs metadata)");
    }
    match &opened.descriptor {
        Some(desc) => println!("  matched model descriptor: {} ({})", desc.id, desc.name),
        None => println!("  matched model descriptor: none"),
    }

    println!(
        "HID++ features cached   : {}",
        opened.device.features().len()
    );
    for (feature_id, name) in KNOWN_FEATURES {
        let present = if opened.device.has_feature(feature_id) {
            "yes"
        } else {
            "no"
        };
        println!("  {present:>3}  0x{feature_id:04x}  {name}");
    }

    match opened.device.battery_capabilities() {
        Ok(caps) => println!(
            "Battery                 : present (percentage {}, rechargeable {})",
            caps.supports_percentage(),
            caps.rechargeable()
        ),
        Err(_) => println!("Battery                 : not advertised"),
    }

    match opened.device.profiles_desc() {
        Ok(desc) => {
            println!(
                "Onboard descriptor      : format {}, sector size {}, profile count {}, sector count {}, buttons {}",
                desc.profile_format,
                desc.sector_size,
                desc.profile_count,
                desc.sector_count,
                desc.button_count
            );
            match OnboardProfiles::profile_sectors(opened.device.client_mut(), desc.sector_size) {
                Ok(sectors) if sectors.is_empty() => println!(
                    "Profile directory       : empty/erased (fallback sectors 0x0001..=0x{:04x})",
                    desc.profile_count
                ),
                Ok(sectors) => {
                    let list = sectors
                        .iter()
                        .map(|s| format!("0x{s:04x}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    println!(
                        "Profile directory       : {} profile sector(s): {list}",
                        sectors.len()
                    );
                }
                Err(err) => println!("Profile directory       : unreadable ({err})"),
            }
        }
        Err(err) => println!("Onboard descriptor      : unavailable ({err})"),
    }

    Ok(())
}

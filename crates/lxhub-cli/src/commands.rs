//! Implementations of the device-facing CLI subcommands.

use std::path::Path;

use lxhub_core::PollingRate;
use lxhub_devices::DeviceRegistry;
use lxhub_hidpp::discover_devices;
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::features::reprog_controls::ReprogControls;
use lxhub_hidpp::profiles;

use crate::device::{OpenDevice, open_device, profile_params, profile_sectors};

fn print_header(opened: &OpenDevice) {
    match &opened.info {
        Some(info) => {
            println!(
                "Device          : {}  {:04x}:{:04x}",
                info.path.display(),
                info.vendor_id,
                info.product_id
            );
            println!("Sysfs node      : {} ({})", info.name, info.device_name);
            println!(
                "HID++ descriptor: {}",
                if info.is_hidpp { "yes" } else { "no" }
            );
        }
        None => println!("Device          : (not discovered in sysfs)"),
    }
    match &opened.descriptor {
        Some(desc) => println!("Matched model   : {} ({})", desc.id, desc.name),
        None => println!("Matched model   : none"),
    }
}

/// Lists all hidraw nodes with HID++ / accessibility / model-match markers.
pub fn devices() -> Result<(), String> {
    let registry = DeviceRegistry::load_default();
    if let Err(err) = &registry {
        eprintln!("warning: device registry unavailable: {err}");
    }

    let nodes = discover_devices();
    if nodes.is_empty() {
        println!("No hidraw devices found.");
        return Ok(());
    }
    for info in nodes {
        let marker = if info.is_hidpp { "HID++" } else { "hid  " };
        let access = if info.accessible {
            "accessible"
        } else {
            "no access "
        };
        let mut line = format!(
            "{}  {:04x}:{:04x}  {marker}  {access}  {}",
            info.path.display(),
            info.vendor_id,
            info.product_id,
            info.device_name
        );
        if let Ok(registry) = &registry
            && let Some(lookup) = registry
                .lookup(info.vendor_id, info.product_id)
                .into_iter()
                .next()
        {
            line.push_str(&format!(
                "  -> {} ({})",
                lookup.device.id,
                lookup.kind.as_str()
            ));
        }
        println!("{line}");
    }
    Ok(())
}

/// Prints device identity, firmware, battery, onboard profile, and LED info.
pub fn info(device_path: Option<&Path>) -> Result<(), String> {
    let mut opened = open_device(device_path)?;
    print_header(&opened);
    let device = &mut opened.device;

    match device.name() {
        Ok(name) if !name.is_empty() => println!("HID++ name      : {name}"),
        Ok(_) => {}
        Err(err) => println!("HID++ name      : unavailable ({err})"),
    }
    match device.device_type() {
        Ok(kind) => println!("Device type     : {kind:?}"),
        Err(err) => println!("Device type     : unavailable ({err})"),
    }
    match device.firmware() {
        Ok(entries) => {
            for fw in entries {
                let name = if fw.name.is_empty() { "-" } else { &fw.name };
                println!(
                    "Firmware        : {:?} {name} {}",
                    fw.kind,
                    fw.version_string()
                );
            }
        }
        Err(err) => println!("Firmware        : unavailable ({err})"),
    }
    match device.battery_capabilities() {
        Ok(caps) => match device.battery_status() {
            Ok(status) => {
                let percent = if caps.supports_percentage() {
                    format!("{}%", status.state_of_charge)
                } else {
                    "n/a".to_string()
                };
                println!(
                    "Battery         : {percent} ({:?}), {:?}, external power {}",
                    status.level, status.charge_state, status.external_power
                );
            }
            Err(err) => println!("Battery         : status unavailable ({err})"),
        },
        Err(err) => println!("Battery         : not supported ({err})"),
    }
    match device.profiles_desc() {
        Ok(desc) => println!(
            "Onboard profiles: {} slots, format {}, sector size {}, {} sectors, {} buttons, G-Shift {}, DPI-Shift {}",
            desc.profile_count,
            desc.profile_format,
            desc.sector_size,
            desc.sector_count,
            desc.button_count,
            desc.has_g_shift(),
            desc.has_dpi_shift()
        ),
        Err(err) => println!("Onboard profiles: unavailable ({err})"),
    }
    match device.led_info() {
        Ok(led) => println!(
            "RGB zones       : {} (NV caps 0x{:04x}, ext caps 0x{:04x})",
            led.zone_count, led.nv_capabilities, led.ext_capabilities
        ),
        Err(err) => println!("RGB zones       : not supported ({err})"),
    }
    Ok(())
}

/// Lists HID++ 0x1b04 controls with CIDs, flags and reporting state.
pub fn controls(device_path: Option<&Path>) -> Result<(), String> {
    let mut opened = open_device(device_path)?;
    print_header(&opened);
    let device = &mut opened.device;
    if !device.has_feature(ReprogControls::FEATURE_ID) {
        println!("HID++ 0x1b04 Reprogrammable Controls: not advertised by this device");
        if device.has_feature(OnboardProfiles::FEATURE_ID) {
            println!(
                "Button bindings use the 0x8100 onboard profile button table instead (see `lxhub profiles`)."
            );
        }
        return Ok(());
    }
    let controls = device
        .reprog_controls()
        .map_err(|err| format!("failed to read 0x1b04 control table: {err}"))?;
    println!("HID++ 0x1b04 controls   : {}", controls.len());
    for (index, info) in controls.iter().enumerate() {
        let reporting = device.reprog_control_reporting(info.cid).ok();
        let name =
            lxhub_hidpp::features::reprog_controls::control_name(info.cid).unwrap_or("unnamed");
        let flag_list = flag_names(info.flags.raw());
        println!(
            "  [{index:02}] CID 0x{:04x}  task 0x{:04x}  flags 0x{:04x} [{}]  pos {} group {}/0x{:02x}  {name}",
            info.cid.0,
            info.task_id.0,
            info.flags.raw(),
            flag_list,
            info.position,
            info.group,
            info.group_mask
        );
        if let Some(reporting) = reporting {
            let mut states = Vec::new();
            if reporting.diverted {
                states.push("diverted");
            }
            if reporting.persistently_diverted {
                states.push("persist-diverted");
            }
            if reporting.raw_xy {
                states.push("raw-xy");
            }
            if reporting.force_raw_xy {
                states.push("force-raw-xy");
            }
            if reporting.analytics_key_events {
                states.push("analytics");
            }
            if reporting.raw_wheel {
                states.push("raw-wheel");
            }
            let remap = reporting
                .remap
                .map(|cid| format!("0x{:04x}", cid.0))
                .unwrap_or_else(|| "none".into());
            let states = if states.is_empty() {
                "idle".to_string()
            } else {
                states.join(", ")
            };
            println!("       reporting={states} remap={remap}");
        }
    }
    Ok(())
}

fn flag_names(raw: u16) -> String {
    let flags = [
        (1 << 0, "MOUSE"),
        (1 << 1, "FKEY"),
        (1 << 2, "HOTKEY"),
        (1 << 3, "FN_TOGGLE"),
        (1 << 4, "REPROG"),
        (1 << 5, "DIVERT"),
        (1 << 6, "PERSIST_DIVERT"),
        (1 << 7, "VIRTUAL"),
        (1 << 8, "RAW_XY"),
        (1 << 9, "FORCE_RAW_XY"),
        (1 << 10, "ANALYTICS"),
        (1 << 11, "RAW_WHEEL"),
    ];
    flags
        .iter()
        .filter(|(bit, _)| raw & bit != 0)
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join("|")
}

/// Lists onboard profiles, or dumps a single sector as JSON/hex.
pub fn profiles(device_path: Option<&Path>, sector: Option<u16>, raw: bool) -> Result<(), String> {
    let mut opened = open_device(device_path)?;
    let (format, sector_size, profile_count) = profile_params(&mut opened)?;

    if let Some(sector) = sector {
        let data = OnboardProfiles::read_sector(opened.device.client_mut(), sector, sector_size)
            .map_err(|err| format!("failed to read sector 0x{sector:04x}: {err}"))?;
        if raw {
            println!("{}", hex_dump(&data));
            return Ok(());
        }
        let profile = profiles::decode_profile(format, &data)
            .map_err(|err| format!("failed to decode sector 0x{sector:04x}: {err}"))?;
        let json = serde_json::to_string_pretty(&profile).map_err(|err| err.to_string())?;
        println!("{json}");
        return Ok(());
    }

    let sectors = profile_sectors(&mut opened, sector_size, profile_count)?;
    println!(
        "Onboard format {format}, sector size {sector_size}, {profile_count} slot(s), {} profile sector(s)",
        sectors.len()
    );
    for sector in sectors {
        let data = OnboardProfiles::read_sector(opened.device.client_mut(), sector, sector_size)
            .map_err(|err| format!("failed to read sector 0x{sector:04x}: {err}"))?;
        match profiles::decode_profile(format, &data) {
            Ok(profile) => {
                let active_dpi = profile.active_dpi_level().map(|level| level.x).unwrap_or(0);
                let name = if profile.name.is_empty() {
                    "-"
                } else {
                    &profile.name
                };
                println!(
                    "Sector 0x{sector:04x}: slot {} '{name}', {} Hz, {} DPI, {} stage(s), {} button(s)",
                    profile.index,
                    profile.polling_rate.as_hz(),
                    active_dpi,
                    profile.dpi_levels.len(),
                    profile.buttons.len()
                );
            }
            Err(err) => println!("Sector 0x{sector:04x}: unreadable ({err})"),
        }
    }
    Ok(())
}

/// Reads/sets sensor DPI or lists supported DPI values.
pub fn dpi(
    device_path: Option<&Path>,
    value: Option<u16>,
    sensor: u8,
    list: bool,
) -> Result<(), String> {
    let mut opened = open_device(device_path)?;
    let device = &mut opened.device;
    if list {
        let values = device.dpi_list(sensor).map_err(|err| err.to_string())?;
        if values.is_empty() {
            println!("Sensor {sensor} reported no DPI values.");
        } else {
            let joined = values
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            println!("{joined}");
        }
        return Ok(());
    }
    match value {
        Some(dpi) => {
            device.set_dpi(sensor, dpi).map_err(|err| err.to_string())?;
            println!("Sensor {sensor} DPI set to {dpi}.");
        }
        None => {
            let current = device.sensor_dpi(sensor).map_err(|err| err.to_string())?;
            match current.default {
                Some(default) => println!(
                    "Sensor {}: current {} DPI, default {} DPI",
                    current.sensor, current.current, default
                ),
                None => println!(
                    "Sensor {}: current {} DPI, default DPI not reported",
                    current.sensor, current.current
                ),
            }
        }
    }
    Ok(())
}

/// Reads or sets the polling rate in Hz.
pub fn rate(device_path: Option<&Path>, hz: Option<u16>) -> Result<(), String> {
    let mut opened = open_device(device_path)?;
    let device = &mut opened.device;
    match hz {
        Some(hz) => {
            let rate = PollingRate::from_hz(hz)
                .ok_or_else(|| format!("unsupported polling rate {hz} Hz"))?;
            device
                .set_report_rate(rate)
                .map_err(|err| err.to_string())?;
            println!("Polling rate set to {} Hz.", rate.as_hz());
        }
        None => {
            let rate = device.report_rate().map_err(|err| err.to_string())?;
            println!("Polling rate: {} Hz", rate.as_hz());
        }
    }
    Ok(())
}

fn hex_dump(data: &[u8]) -> String {
    let mut out = String::new();
    for (index, byte) in data.iter().enumerate() {
        if index % 16 == 0 {
            if index > 0 {
                out.push('\n');
            }
            out.push_str(&format!("{index:04x}: "));
        }
        out.push_str(&format!("{byte:02x} "));
    }
    out
}

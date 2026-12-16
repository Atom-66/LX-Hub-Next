//! Read-only HID++ probes used while opening a session. All functions block and
//! run on the worker thread only.

use lxhub_core::{DeviceCapabilities, Profile};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::features::battery::ChargeState;
use lxhub_hidpp::features::hi_res_wheel::HiResWheelMode;
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::features::smart_shift::SmartShiftState;
use lxhub_hidpp::{HidppDevice, HidrawTransport};

pub(crate) fn read_smartshift(
    device: &mut HidppDevice<HidrawTransport>,
    caps: &DeviceCapabilities,
) -> Option<SmartShiftState> {
    if !caps.has_smartshift {
        return None;
    }
    device.smart_shift().ok()
}

pub(crate) fn read_wheel_mode(
    device: &mut HidppDevice<HidrawTransport>,
    has_hi_res_wheel: bool,
) -> Option<HiResWheelMode> {
    if !has_hi_res_wheel {
        return None;
    }
    device.hi_res_wheel_mode().ok()
}

pub(crate) fn read_battery(
    device: &mut HidppDevice<HidrawTransport>,
    caps: &DeviceCapabilities,
) -> String {
    if !caps.has_battery {
        return String::new();
    }
    let capabilities = match device.battery_capabilities() {
        Ok(capabilities) => capabilities,
        Err(_) => return String::new(),
    };
    let status = match device.battery_status() {
        Ok(status) => status,
        Err(err) => return format!("unavailable ({err})"),
    };
    let percent = (capabilities.supports_percentage() && status.state_of_charge > 0)
        .then_some(status.state_of_charge);
    let state = match status.charge_state {
        ChargeState::Discharging => "",
        ChargeState::Charging => "charging",
        ChargeState::ChargingSlow => "charging slowly",
        ChargeState::Full => "full",
        ChargeState::Error => "error",
        ChargeState::Unknown(_) => "",
    };
    match percent {
        Some(percent) if state.is_empty() => format!("{percent}%"),
        Some(percent) => format!("{percent}% · {state}"),
        None if !state.is_empty() => state.to_string(),
        None => format!("{:?}", status.level),
    }
}

pub(crate) fn read_firmware(device: &mut HidppDevice<HidrawTransport>) -> String {
    let Ok(entries) = device.firmware() else {
        return String::new();
    };
    entries
        .iter()
        .filter_map(|fw| {
            let version = fw.version_string();
            if version.is_empty() {
                return None;
            }
            let name = fw.name.trim();
            Some(if name.is_empty() {
                version
            } else {
                format!("{name} {version}")
            })
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn profile_params(
    device: &mut HidppDevice<HidrawTransport>,
    descriptor: Option<&MouseDescriptor>,
) -> (u8, u16, u8) {
    if let Ok(desc) = device.profiles_desc() {
        return (desc.profile_format, desc.sector_size, desc.profile_count);
    }
    match descriptor {
        Some(desc) => (desc.profile_format, desc.sector_size, desc.onboard_profiles),
        None => (4, 255, 5),
    }
}

pub(crate) fn profile_sectors(
    device: &mut HidppDevice<HidrawTransport>,
    sector_size: u16,
    profile_count: u8,
) -> Vec<u16> {
    match OnboardProfiles::profile_sectors(device.client_mut(), sector_size) {
        Ok(sectors) if !sectors.is_empty() => sectors,
        _ => (1..=profile_count).map(u16::from).collect(),
    }
}

pub(crate) fn pick_sector(sectors: &[u16], slot: u8) -> Option<u16> {
    sectors
        .get(usize::from(slot))
        .copied()
        .or_else(|| sectors.first().copied())
}

pub(crate) fn profile_name(profile: &Profile, slot: u8) -> String {
    if profile.name.trim().is_empty() {
        format!("Profile {}", slot + 1)
    } else {
        profile.name.clone()
    }
}

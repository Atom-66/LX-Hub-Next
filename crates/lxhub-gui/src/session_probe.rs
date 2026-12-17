//! Read-only HID++ probes used while opening a session. All functions block and
//! run on the worker thread only.

use lxhub_core::{DeviceCapabilities, Profile};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::features::hi_res_wheel::{HiResWheel, HiResWheelMode};
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::features::smart_shift::{SmartShift, SmartShiftEnhanced, SmartShiftState};
use lxhub_hidpp::{HidppDevice, HidrawTransport};

/// Whether the device advertises SmartShift (0x2110) or SmartShiftEnhanced
/// (0x2111). HiResWheel (0x2121) must never enable SmartShift controls.
pub(crate) fn smartshift_supported(device: &HidppDevice<HidrawTransport>) -> bool {
    device.has_feature(SmartShift::FEATURE_ID) || device.has_feature(SmartShiftEnhanced::FEATURE_ID)
}

/// Whether the device advertises HiResWheel (0x2121).
pub(crate) fn hires_wheel_supported(device: &HidppDevice<HidrawTransport>) -> bool {
    device.has_feature(HiResWheel::FEATURE_ID)
}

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

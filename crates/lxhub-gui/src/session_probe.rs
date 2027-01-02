//! Read-only HID++ probes used while opening a session. All functions block and
//! run on the worker thread only.

use lxhub_core::{DeviceCapabilities, Profile};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::features::hi_res_wheel::{HiResWheel, HiResWheelMode};
use lxhub_hidpp::features::onboard::{
    CurrentProfile, FACTORY_DIRECTORY_SECTOR, PROFILE_DIRECTORY_END, PROFILE_DIRECTORY_SECTOR,
    ProfileDirectoryEntry, parse_profile_directory,
};
use lxhub_hidpp::features::smart_shift::{SmartShift, SmartShiftEnhanced, SmartShiftState};
use lxhub_hidpp::profiles;
use lxhub_hidpp::profiles::manage::{fallback_directory, parse_valid_directory};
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

/// Result of resolving the active onboard profile, including read-only factory
/// profile fallbacks.
pub(crate) struct ResolvedProfiles {
    /// User profile directory (or the fallback sector list when it is unusable).
    pub directory: Vec<ProfileDirectoryEntry>,
    pub sectors: Vec<u16>,
    /// Read-only factory (ROM) profile directory from sector `0x0100`.
    pub factory_directory: Vec<ProfileDirectoryEntry>,
    /// `true` when sector `0x0000` held a valid CRC-sealed user directory.
    pub user_directory_valid: bool,
    pub active_slot: u8,
    pub active_sector: Option<u16>,
    pub active_profile: Option<Profile>,
    /// `true` when the active profile comes from factory (ROM) memory and the
    /// device must not be written through it.
    pub read_only: bool,
}

fn usable_entries(data: &[u8]) -> Vec<ProfileDirectoryEntry> {
    parse_profile_directory(data)
        .into_iter()
        .filter(|entry| {
            entry.sector_id != PROFILE_DIRECTORY_SECTOR && entry.sector_id != PROFILE_DIRECTORY_END
        })
        .collect()
}

/// Parses a user directory only when its CRC, terminator and entries are
/// coherent. A never-written (blank/erased) or corrupt directory returns `None`.
fn user_directory(raw: Option<&[u8]>, profile_count: u8) -> Option<Vec<ProfileDirectoryEntry>> {
    let raw = raw?;
    parse_valid_directory(raw, profile_count).ok()
}

fn factory_directory(raw: Option<&[u8]>) -> Vec<ProfileDirectoryEntry> {
    raw.map(usable_entries).unwrap_or_default()
}

fn order_indices(len: usize, preferred: usize, enabled: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut order = Vec::with_capacity(len);
    if preferred < len && enabled(preferred) {
        order.push(preferred);
    }
    for index in 0..len {
        if index != preferred && enabled(index) {
            order.push(index);
        }
    }
    order
}

/// Picks the active onboard profile.
///
/// 1. When the user profile directory in sector `0x0000` has a valid CRC, the
///    active user slot is decoded with CRC verification.
/// 2. When the user directory was never written (a mouse configured only by
///    G HUB in host mode, or factory-fresh hardware) the device runs its
///    factory profiles from the ROM directory in sector `0x0100`. Factory
///    sectors on some models carry no CRC, so they are decoded without the CRC
///    check and marked read-only.
/// 3. As a last resort, user sectors `1..=profile_count` are probed without a
///    directory; those stay read-only because writes cannot update a directory
///    that does not exist.
pub(crate) fn resolve_profiles(
    format: u8,
    profile_count: u8,
    current: CurrentProfile,
    mut read_sector: impl FnMut(u16) -> Option<Vec<u8>>,
) -> ResolvedProfiles {
    let user = user_directory(read_sector(PROFILE_DIRECTORY_SECTOR).as_deref(), profile_count);
    let user_directory_valid = user.is_some();
    let factory = factory_directory(read_sector(FACTORY_DIRECTORY_SECTOR).as_deref());
    let directory = user
        .clone()
        .unwrap_or_else(|| fallback_directory(profile_count));
    let sectors: Vec<u16> = directory.iter().map(|entry| entry.sector_id).collect();
    let preferred = usize::from(current.number.saturating_sub(1));

    let mut active: Option<(u8, u16, Profile, bool)> = None;

    if current.bank == 0
        && let Some(user) = &user
    {
        for index in order_indices(user.len(), preferred, |idx| user[idx].enabled) {
            let sector = user[index].sector_id;
            let Some(raw) = read_sector(sector) else {
                continue;
            };
            if let Ok(profile) = profiles::decode_profile(format, &raw) {
                active = Some((index as u8, sector, profile, false));
                break;
            }
        }
    }

    if active.is_none() && !factory.is_empty() {
        for index in order_indices(factory.len(), preferred, |_| true) {
            let sector = factory[index].sector_id;
            let Some(raw) = read_sector(sector) else {
                continue;
            };
            if let Ok(profile) = profiles::decode_profile_checked(format, &raw, false) {
                active = Some((index as u8, sector, profile, true));
                break;
            }
        }
    }

    if active.is_none() && user.is_none() {
        for sector in 1..=u16::from(profile_count.max(1)) {
            let Some(raw) = read_sector(sector) else {
                continue;
            };
            if let Ok(profile) = profiles::decode_profile(format, &raw) {
                active = Some(((sector - 1) as u8, sector, profile, true));
                break;
            }
        }
    }

    match active {
        Some((slot, sector, profile, read_only)) => ResolvedProfiles {
            directory,
            sectors,
            factory_directory: factory,
            user_directory_valid,
            active_slot: slot,
            active_sector: Some(sector),
            active_profile: Some(profile),
            read_only,
        },
        None => ResolvedProfiles {
            directory,
            sectors,
            factory_directory: factory,
            user_directory_valid,
            active_slot: preferred.min(u8::MAX as usize) as u8,
            active_sector: None,
            active_profile: None,
            read_only: false,
        },
    }
}

pub(crate) fn profile_name(profile: &Profile, slot: u8) -> String {
    if profile.name.trim().is_empty() {
        format!("Profile {}", slot + 1)
    } else {
        profile.name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::ButtonAction;
    use lxhub_hidpp::crc16::append_crc16;

    fn sector_with_crc(mut body: Vec<u8>, size: usize) -> Vec<u8> {
        body.resize(size - 2, 0xFF);
        append_crc16(&mut body);
        body
    }

    fn valid_user_profile(format: u8) -> Vec<u8> {
        let profile = Profile {
            buttons: vec![
                lxhub_core::ButtonAssignment::new(
                    1,
                    ButtonAction::Mouse(lxhub_core::MouseAction::Left),
                ),
                lxhub_core::ButtonAssignment::new(
                    2,
                    ButtonAction::Mouse(lxhub_core::MouseAction::Right),
                ),
            ],
            dpi_levels: vec![lxhub_core::DpiLevel::uniform(1600)],
            ..Profile::default()
        };
        profiles::encode_profile(format, &profile, 255).unwrap()
    }

    fn directory_sector(entries: &[(u16, u8)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (sector, enabled) in entries {
            body.extend_from_slice(&sector.to_be_bytes());
            body.push(*enabled);
            body.push(0xFF);
        }
        body.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
        sector_with_crc(body, 255)
    }

    #[test]
    fn valid_user_directory_reads_writable_user_profile() {
        let user_dir = directory_sector(&[(1, 1)]);
        let profile = valid_user_profile(4);
        let resolved =
            resolve_profiles(
                4,
                5,
                CurrentProfile { bank: 0, number: 1 },
                |sector| match sector {
                    0x0000 => Some(user_dir.clone()),
                    0x0001 => Some(profile.clone()),
                    _ => None,
                },
            );
        assert!(!resolved.read_only);
        assert_eq!(resolved.active_slot, 0);
        assert_eq!(resolved.active_sector, Some(1));
        assert_eq!(resolved.active_profile.unwrap().buttons.len(), 2);
    }

    #[test]
    fn blank_user_directory_falls_back_to_read_only_factory_profile() {
        let factory_dir = directory_sector(&[(0x0101, 1), (0x0102, 1)]);
        let profile = valid_user_profile(5);
        let resolved =
            resolve_profiles(
                5,
                5,
                CurrentProfile { bank: 0, number: 1 },
                |sector| match sector {
                    0x0000 => Some(vec![0xFF; 255]),
                    0x0100 => Some(factory_dir.clone()),
                    0x0101 => Some(profile.clone()),
                    _ => None,
                },
            );
        assert!(resolved.read_only);
        assert_eq!(resolved.active_sector, Some(0x0101));
        let active = resolved.active_profile.expect("factory profile decodes");
        assert_eq!(active.buttons.len(), 2);
    }

    #[test]
    fn factory_profiles_decode_without_a_crc() {
        let mut profile = valid_user_profile(4);
        profile[253] = 0;
        profile[254] = 0;
        let factory_dir = directory_sector(&[(0x0101, 1)]);
        let resolved =
            resolve_profiles(
                4,
                5,
                CurrentProfile { bank: 0, number: 1 },
                |sector| match sector {
                    0x0000 => Some(vec![0xFF; 255]),
                    0x0100 => Some(factory_dir.clone()),
                    0x0101 => Some(profile.clone()),
                    _ => None,
                },
            );
        assert!(resolved.read_only);
        assert!(resolved.active_profile.is_some());
    }

    #[test]
    fn factory_bank_selects_factory_profile_directly() {
        let factory_dir = directory_sector(&[(0x0101, 1), (0x0102, 1)]);
        let profile = valid_user_profile(4);
        let resolved =
            resolve_profiles(
                4,
                5,
                CurrentProfile { bank: 1, number: 2 },
                |sector| match sector {
                    0x0100 => Some(factory_dir.clone()),
                    0x0102 => Some(profile.clone()),
                    _ => None,
                },
            );
        assert!(resolved.read_only);
        assert_eq!(resolved.active_sector, Some(0x0102));
        assert!(resolved.active_profile.is_some());
    }

    #[test]
    fn unsupported_profile_format_resolves_without_a_profile() {
        let user_dir = directory_sector(&[(1, 1)]);
        let profile = valid_user_profile(4);
        let resolved =
            resolve_profiles(
                99,
                5,
                CurrentProfile { bank: 0, number: 1 },
                |sector| match sector {
                    0x0000 => Some(user_dir.clone()),
                    0x0001 => Some(profile.clone()),
                    _ => None,
                },
            );
        assert!(resolved.active_profile.is_none());
        assert!(!resolved.read_only);
    }
}

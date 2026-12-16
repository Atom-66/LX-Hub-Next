//! A live HID++ device session: opening/probing and every mutating operation the
//! worker exposes. All methods block and are only ever called on the worker thread.

use lxhub_core::{DeviceCapabilities, DpiRange, PollingRate, Profile};
use lxhub_devices::{DeviceRegistry, MouseDescriptor};
use lxhub_hidpp::features::battery::ChargeState;
use lxhub_hidpp::features::hi_res_wheel::{HiResWheel, HiResWheelMode};
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::features::report_rate::ReportRate;
use lxhub_hidpp::features::rgb_effects::RgbEffects;
use lxhub_hidpp::features::smart_shift::{SmartShift, SmartShiftEnhanced, SmartShiftState};
use lxhub_hidpp::{
    DEVICE_INDEX_DIRECT, HidppDevice, HidrawTransport, discover_devices,
};

use crate::messages::DeviceSnapshot;

/// An open device plus cached capability/profile metadata.
pub struct Session {
    pub device: HidppDevice<HidrawTransport>,
    pub snapshot: DeviceSnapshot,
    pub profile_format: u8,
    pub sector_size: u16,
    pub profile_count: u8,
    pub sectors: Vec<u16>,
    pub active_sector: Option<u16>,
    pub active_profile: Option<Profile>,
    pub profiles: Vec<Profile>,
}

impl Session {
    /// Opens a hidraw node, performs HID++ discovery, and probes capabilities.
    pub fn open(path: &str, registry: Option<&DeviceRegistry>) -> Result<Self, String> {
        let info = discover_devices()
            .into_iter()
            .find(|node| node.path.display().to_string() == path);
        let (descriptor, connection) = match info.as_ref().and_then(|node| {
            registry?.lookup(node.vendor_id, node.product_id).into_iter().next()
        }) {
            Some(lookup) => (Some(lookup.device.clone()), lookup.kind.as_str().to_string()),
            None => (None, String::new()),
        };

        let transport = HidrawTransport::open(path).map_err(|err| format!("open {path}: {err}"))?;
        let mut device = HidppDevice::open(transport, DEVICE_INDEX_DIRECT)
            .map_err(|err| format!("HID++ handshake on {path}: {err}"))?;

        let capabilities = probe_capabilities(&mut device, descriptor.as_ref());
        let led_zones = capabilities.rgb_zones;
        let smartshift = read_smartshift(&mut device, &capabilities);
        let has_hi_res_wheel = device.has_feature(HiResWheel::FEATURE_ID);
        let wheel_mode = read_wheel_mode(&mut device, has_hi_res_wheel);
        let device_name = device
            .name()
            .ok()
            .filter(|name| !name.is_empty())
            .or_else(|| descriptor.as_ref().map(|d| d.name.clone()))
            .or_else(|| info.as_ref().map(|node| node.device_name.clone()))
            .unwrap_or_else(|| "Unknown device".into());
        let firmware = read_firmware(&mut device);
        let sensor = device.sensor_dpi(0).ok();
        let current_dpi = sensor.map(|value| value.current).unwrap_or(800);
        let current_rate = device.report_rate().unwrap_or(PollingRate::Hz1000);
        let battery_text = read_battery(&mut device, &capabilities);

        let (profile_format, sector_size, profile_count) =
            profile_params(&mut device, descriptor.as_ref());
        let sectors = profile_sectors(&mut device, sector_size, profile_count);
        let active_slot = OnboardProfiles::get_current_profile(device.client_mut())
            .ok()
            .map(|current| current.number.saturating_sub(1))
            .unwrap_or(0);
        let active_sector = pick_sector(&sectors, active_slot);
        let active_profile = active_sector
            .and_then(|sector| device.read_profile(profile_format, sector, sector_size).ok())
            .map(|mut profile| {
                profile.index = active_slot;
                profile
            });

        let (photo_url, spots) = descriptor
            .as_ref()
            .and_then(|d| d.visual.as_ref())
            .map(|visual| (visual.photo_url.clone(), visual.spots.clone()))
            .unwrap_or((None, Vec::new()));

        let mut snapshot = DeviceSnapshot {
            path: path.to_string(),
            device_name,
            model_id: descriptor.as_ref().map(|d| d.id.clone()).unwrap_or_default(),
            model_name: descriptor.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
            connection,
            firmware,
            capabilities,
            current_dpi,
            current_rate,
            active_stage: 0,
            active_profile_slot: active_slot,
            active_profile_name: String::new(),
            battery_text,
            led_zones,
            dpi_stages: Vec::new(),
            buttons: Vec::new(),
            gshift_buttons: Vec::new(),
            photo_url,
            spots,
            smartshift_mode: smartshift.map(|state| state.mode.as_byte()).unwrap_or(0),
            smartshift_threshold: smartshift.map(|state| state.threshold).unwrap_or(0),
            has_hi_res_wheel,
            wheel_hi_res: wheel_mode.map(|mode| mode.hi_res).unwrap_or(false),
            wheel_inverted: wheel_mode.map(|mode| mode.inverted).unwrap_or(false),
        };
        if let Some(profile) = &active_profile {
            snapshot.active_stage = profile.active_dpi;
            snapshot.dpi_stages = profile.dpi_levels.clone();
            snapshot.buttons = profile.buttons.clone();
            snapshot.gshift_buttons = profile.gshift_buttons.clone();
            snapshot.active_profile_name = profile_name(profile, active_slot);
            if sensor.is_none() {
                if let Some(level) = profile.dpi_levels.get(usize::from(profile.active_dpi)) {
                    snapshot.current_dpi = level.x;
                }
            }
        }

        Ok(Self {
            device,
            snapshot,
            profile_format,
            sector_size,
            profile_count,
            sectors,
            active_sector,
            active_profile,
            profiles: Vec::new(),
        })
    }
}

fn probe_capabilities(
    device: &mut HidppDevice<HidrawTransport>,
    descriptor: Option<&MouseDescriptor>,
) -> DeviceCapabilities {
    let mut caps = descriptor.and_then(|d| d.capabilities().ok()).unwrap_or_default();

    if let Ok(rates) = ReportRate::supported_rates(device.client_mut()) {
        if !rates.is_empty() {
            caps.polling_rates = rates;
        }
    }
    caps.rgb_zones = if device.has_feature(RgbEffects::FEATURE_ID) {
        device.rgb_zone_count().unwrap_or(0)
    } else {
        match device.led_info() {
            Ok(info) => info.zone_count,
            Err(_) => 0,
        }
    };
    caps.has_battery = device.battery_capabilities().is_ok();
    caps.has_smartshift = device.has_feature(SmartShift::FEATURE_ID)
        || device.has_feature(SmartShiftEnhanced::FEATURE_ID)
        || device.has_feature(HiResWheel::FEATURE_ID);
    if let Ok(desc) = device.profiles_desc() {
        caps.onboard_profiles = desc.profile_count;
        caps.button_count = desc.button_count;
        caps.has_gshift = desc.has_g_shift();
    }
    if descriptor.is_none() {
        if let Ok(values) = device.dpi_list(0) {
            if let (Some(min), Some(max)) = (values.iter().min(), values.iter().max()) {
                caps.dpi = DpiRange::new(*min, *max, derive_step(&values));
            }
        }
    }
    caps
}

fn derive_step(values: &[u16]) -> u16 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
        .windows(2)
        .filter_map(|pair| pair[1].checked_sub(pair[0]))
        .filter(|step| *step > 0)
        .min()
        .unwrap_or(50)
}

fn read_smartshift(
    device: &mut HidppDevice<HidrawTransport>,
    caps: &DeviceCapabilities,
) -> Option<SmartShiftState> {
    if !caps.has_smartshift {
        return None;
    }
    device.smart_shift().ok()
}

fn read_wheel_mode(
    device: &mut HidppDevice<HidrawTransport>,
    has_hi_res_wheel: bool,
) -> Option<HiResWheelMode> {
    if !has_hi_res_wheel {
        return None;
    }
    device.hi_res_wheel_mode().ok()
}

fn read_battery(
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

fn read_firmware(device: &mut HidppDevice<HidrawTransport>) -> String {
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
            Some(if name.is_empty() { version } else { format!("{name} {version}") })
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn profile_params(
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

fn profile_sectors(
    device: &mut HidppDevice<HidrawTransport>,
    sector_size: u16,
    profile_count: u8,
) -> Vec<u16> {
    match OnboardProfiles::profile_sectors(device.client_mut(), sector_size) {
        Ok(sectors) if !sectors.is_empty() => sectors,
        _ => (1..=profile_count).map(u16::from).collect(),
    }
}

fn pick_sector(sectors: &[u16], slot: u8) -> Option<u16> {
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

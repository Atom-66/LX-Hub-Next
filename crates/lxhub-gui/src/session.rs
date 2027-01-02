//! A live device session: opening/probing and every mutating operation the
//! worker exposes. All methods block and are only ever called on the worker thread.
//!
//! Sessions are category-aware: mice require a HID++ handshake, while headsets
//! and microphones can also operate through the system audio mixer when the
//! node exposes no HID++ interface (for example the Blue Yeti).

use std::collections::HashMap;

use lxhub_core::{DeviceCapabilities, DeviceCategory, DpiRange, PollingRate, Profile};
use lxhub_devices::{DeviceRegistry, MouseDescriptor};
use lxhub_hidpp::features::onboard::{
    CurrentProfile, OnboardOperatingMode, OnboardProfiles, ProfileDirectoryEntry,
};
use lxhub_hidpp::features::report_rate::{ExtendedReportRate, ReportRate};
use lxhub_hidpp::features::reprog_controls::{ControlRow, ReportingState, ControlNumber, ReprogControls};
use lxhub_hidpp::features::rgb_effects::RgbEffects;
use lxhub_hidpp::{CancelToken, HidppDevice, HidrawTransport, discover_devices};

use crate::audio::AudioControl;
use crate::messages::DeviceSnapshot;
use crate::session_keyboard::{
    open_keyboard, probe_keyboard_capabilities, read_hardware_brightness,
};
use crate::session_open::{OpenFailure, open_audio, open_hidpp};
use crate::session_probe::{
    hires_wheel_supported, profile_name, profile_params, read_firmware, read_smartshift,
    read_wheel_mode, resolve_profiles, smartshift_supported,
};

/// One 0x1b04 control row plus its current reporting/remapping state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReprogControlState {
    pub info: ControlRow,
    pub reporting: Option<ReportingState>,
}

/// Which per-key RGB path this keyboard exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PerKeyMode {
    #[default]
    None,
    /// Modern 0x8081 zone-addressed illumination.
    V2,
    /// Legacy 0x8080 whole-keyboard raw report stream.
    Legacy,
}

/// An open device plus cached capability/profile/audio metadata.
pub struct Session {
    /// HID++ handle; `None` for mixer-only devices (e.g. a HID++-less mic).
    pub device: Option<HidppDevice<HidrawTransport>>,
    pub(crate) battery_caps: Option<lxhub_hidpp::features::BatteryCapabilities>,
    pub snapshot: DeviceSnapshot,
    pub profile_format: u8,
    pub sector_size: u16,
    pub profile_count: u8,
    /// Sector IDs of every profile directory entry (kept in place, even disabled).
    pub sectors: Vec<u16>,
    /// Profile directory entries; disabled entries mark deleted profile slots.
    pub directory: Vec<ProfileDirectoryEntry>,
    /// Read-only factory (ROM) profile directory from sector `0x0100`.
    pub factory_directory: Vec<ProfileDirectoryEntry>,
    /// `true` when the device had a valid CRC-sealed user directory when the
    /// session opened (or after a successful migration).
    pub user_directory_present: bool,
    pub active_sector: Option<u16>,
    pub active_profile: Option<Profile>,
    /// `true` when the active profile is a read-only factory profile: mutation
    /// commands are refused so user flash and ROM memory are never written.
    pub active_read_only: bool,
    pub profiles: Vec<Profile>,
    /// Audio control state for headsets and microphones.
    pub audio: Option<AudioControl>,
    /// Reprogrammable controls (0x1b04) reported by this device, if any.
    pub reprog_controls: Vec<ReprogControlState>,
    /// Physical source CID selected for a `(layer, button)` remap through 0x1b04.
    pub(crate) reprog_button_sources: HashMap<(u8, u8), ControlNumber>,
    /// Discovered RGB zones and advertised effects (0x8070/0x8071).
    pub(crate) lighting_info: Option<lxhub_hidpp::lighting::LightingInfo>,
    /// Held `RgbEffects` software-control claim, restored when the session ends.
    pub(crate) lighting_lease: Option<lxhub_hidpp::lighting::RgbControlLease>,
    /// Exact DPI values the sensor reported through `0x2201`/`0x2202`.
    pub supported_dpi: Vec<u16>,
    /// Which per-key lighting protocol the keyboard exposes.
    pub(crate) per_key_mode: PerKeyMode,
}

impl Session {
    /// Opens a hidraw node, performs category-appropriate discovery, and probes
    /// capabilities.
    #[allow(dead_code)]
    pub fn open(path: &str, registry: Option<&DeviceRegistry>) -> Result<Self, String> {
        let device_index = lxhub_hidpp::parse_device_selector(path).1;
        Self::open_with_audio_index(path, device_index, registry, &mut None, None, None)
            .map_err(|err| err.message)
    }

    /// Opens a device (direct node or receiver slot selector) with an explicit
    /// HID++ device index. `info_override` lets tests supply hidraw metadata for
    /// a PTY-backed emulator node that does not exist under `/sys/class/hidraw`.
    pub(crate) fn open_with_audio_index(
        path: &str,
        device_index: u8,
        registry: Option<&DeviceRegistry>,
        preserved_audio: &mut Option<AudioControl>,
        cancel: Option<CancelToken>,
        info_override: Option<lxhub_hidpp::HidrawDeviceInfo>,
    ) -> Result<Self, OpenFailure> {
        let mut session = Self::open_device(
            path,
            device_index,
            registry,
            preserved_audio,
            cancel,
            info_override,
        )?;
        session.refresh_battery();
        Ok(session)
    }

    pub fn refresh_battery(&mut self) -> bool {
        let Some(device) = self.device.as_mut() else {
            return false;
        };
        let battery = lxhub_hidpp::features::UnifiedBattery::reading(
            device.client_mut(),
            &mut self.battery_caps,
        );
        if self.snapshot.battery == battery {
            return false;
        }
        self.snapshot.battery = battery;
        if self.audio.is_none() {
            self.snapshot.battery_text = battery
                .map(|b| {
                    match b.percent {
                        Some(percent) => format!("{percent}% · {:?}", b.status),
                        None => format!("{:?}", b.status),
                    }
                    .to_lowercase()
                })
                .unwrap_or_default();
        }
        true
    }

    fn open_device(
        path: &str,
        requested_index: u8,
        registry: Option<&DeviceRegistry>,
        preserved_audio: &mut Option<AudioControl>,
        cancel: Option<CancelToken>,
        info_override: Option<lxhub_hidpp::HidrawDeviceInfo>,
    ) -> Result<Self, OpenFailure> {
        let (node_path, parsed_index) = lxhub_hidpp::parse_device_selector(path);
        let device_index = if requested_index != lxhub_hidpp::DEVICE_INDEX_DIRECT {
            requested_index
        } else {
            parsed_index
        };
        let is_receiver_slot = device_index != lxhub_hidpp::DEVICE_INDEX_DIRECT;
        let selector = if is_receiver_slot && parsed_index != device_index {
            lxhub_hidpp::receiver_selector(node_path, device_index)
        } else {
            path.to_string()
        };
        let info = info_override.or_else(|| {
            discover_devices()
                .into_iter()
                .find(|node| node.path.display().to_string() == node_path)
        });
        let candidates = info
            .as_ref()
            .and_then(|node| registry.map(|reg| reg.lookup(node.vendor_id, node.product_id)))
            .unwrap_or_default();
        let initial = if !is_receiver_slot && candidates.len() == 1 {
            candidates.first().copied()
        } else {
            None
        };
        let initial_category = candidates
            .first()
            .map(|lookup| lookup.device.category)
            .unwrap_or_default();
        let open_category = if is_receiver_slot {
            DeviceCategory::Mouse
        } else {
            initial_category
        };
        let pid = info.as_ref().map(|node| node.product_id).unwrap_or(0);
        let device_label = initial
            .map(|lookup| lookup.device.name.clone())
            .or_else(|| info.as_ref().map(|node| node.device_name.clone()))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Unknown device".into());
        let mut device = open_hidpp(
            node_path,
            open_category,
            &device_label,
            cancel,
            device_index,
        )?;

        // Shared LIGHTSPEED receiver PIDs match several models, and a receiver
        // slot has no single descriptor for the dongle PID: use the HID++ device
        // name addressed at the slot's device index to pick the right
        // descriptor, and stay model-less (generic fallback, never another
        // mouse's graphic) when the name is ambiguous.
        let lookup = if is_receiver_slot || candidates.len() > 1 {
            let device_name = device.as_mut().and_then(|dev| dev.name().ok());
            info.as_ref().and_then(|node| {
                registry.and_then(|reg| {
                    reg.resolve(node.vendor_id, node.product_id, device_name.as_deref())
                })
            })
        } else {
            initial
        };
        let descriptor = lookup.map(|lookup| lookup.device.clone());
        let category = descriptor
            .as_ref()
            .map(|descriptor| descriptor.category)
            .unwrap_or(open_category);
        let connection = if is_receiver_slot {
            "receiver".to_string()
        } else {
            lookup
                .map(|lookup| lookup.kind.as_str().to_string())
                .unwrap_or_default()
        };

        let capabilities = match device.as_mut() {
            Some(dev) => probe_capabilities(dev, descriptor.as_ref()),
            None => {
                let mut caps = descriptor
                    .as_ref()
                    .and_then(|d| d.capabilities().ok())
                    .unwrap_or_default();
                // Without a HID++ interface there is no SmartShift hardware.
                caps.has_smartshift = false;
                caps
            }
        };
        let model_id = descriptor
            .as_ref()
            .map(|d| d.id.clone())
            .unwrap_or_default();
        let model_name = descriptor
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_default();

        if category.is_audio() {
            return Ok(open_audio(
                &selector,
                pid,
                device,
                capabilities,
                descriptor.as_ref(),
                info.as_ref(),
                connection,
                model_id,
                model_name,
                preserved_audio,
            ));
        }
        if category.is_keyboard() {
            return Ok(open_keyboard(
                &selector,
                device,
                capabilities,
                descriptor.as_ref(),
                info.as_ref(),
                connection,
                model_id,
                model_name,
            ));
        }

        let Some(dev) = device.as_mut() else {
            return Err(OpenFailure {
                message: format!("{selector} did not open a HID++ interface"),
                cancelled: false,
            });
        };
        let smartshift = read_smartshift(dev, &capabilities);
        let has_hi_res_wheel = hires_wheel_supported(dev);
        let has_dpi = dev.has_dpi();
        let has_report_rate = dev.has_feature(ReportRate::FEATURE_ID)
            || dev.has_feature(ExtendedReportRate::FEATURE_ID);
        let has_onboard_profiles = dev.has_feature(OnboardProfiles::FEATURE_ID);
        if has_onboard_profiles {
            // A mouse left in host mode (for example by a previous G HUB
            // session) ignores onboard-profile button tables. Claim onboard
            // ownership on open; mode switches are volatile.
            let _ = OnboardProfiles::set_mode(dev.client_mut(), OnboardOperatingMode::Onboard);
        }
        let wheel_mode = read_wheel_mode(dev, has_hi_res_wheel);
        let device_name = dev
            .name()
            .ok()
            .filter(|name| !name.is_empty())
            .or_else(|| descriptor.as_ref().map(|d| d.name.clone()))
            .or_else(|| info.as_ref().map(|node| node.device_name.clone()))
            .unwrap_or_else(|| "Unknown device".into());
        let firmware = read_firmware(dev);
        let sensor = dev.sensor_dpi(0).ok();
        let current_dpi = sensor.map(|value| value.current).unwrap_or(800);
        let supported_dpi = dev.dpi_list(0).unwrap_or_default();
        let current_rate = dev.report_rate().unwrap_or(PollingRate::Hz1000);

        let (profile_format, sector_size, profile_count) = profile_params(dev, descriptor.as_ref());
        let current = OnboardProfiles::get_current_profile(dev.client_mut())
            .unwrap_or(CurrentProfile { bank: 0, number: 1 });
        let resolved = resolve_profiles(profile_format, profile_count, current, |sector| {
            OnboardProfiles::read_sector(dev.client_mut(), sector, sector_size).ok()
        });
        let active_slot = resolved.active_slot;
        let active_sector = resolved.active_sector;
        let read_only = resolved.read_only;
        let active_profile_data = resolved.active_profile.clone();
        let active_profile_data = match active_profile_data {
            Some(mut profile) => {
                if !model_id.is_empty() {
                    let store = crate::macro_bindings::MacroBindingStore::load_default();
                    crate::macro_bindings::apply_macro_bindings(
                        &mut profile,
                        &store,
                        &model_id,
                        active_slot,
                    );
                }
                Some(profile)
            }
            None => None,
        };
        let directory = resolved.directory;
        let sectors = resolved.sectors;
        let factory_directory = resolved.factory_directory;
        let user_directory_present = resolved.user_directory_valid;
        // Keep the factory profile loaded so a writable user profile can be
        // seeded from it on the first mutation (read-only writes stay gated by
        // `active_read_only` / `ensure_writable`).
        let active_profile = active_profile_data.clone();
        let mut reprog_controls = Vec::new();
        if dev.has_feature(ReprogControls::FEATURE_ID)
            && let Ok(infos) = dev.reprog_controls()
        {
            for info in infos {
                let reporting = dev.reprog_control_reporting(info.cid).ok();
                reprog_controls.push(ReprogControlState { info, reporting });
            }
        }
        let control_summaries = reprog_controls
            .iter()
            .map(|state| crate::messages::ReprogControlSummary {
                cid: state.info.cid.0,
                task_id: state.info.task_id.0,
                flags: state.info.flags.raw(),
                position: state.info.position,
                group: state.info.group,
                group_mask: state.info.group_mask,
                diverted: state.reporting.is_some_and(|r| r.diverted),
                persistently_diverted: state.reporting.is_some_and(|r| r.persistently_diverted),
                raw_xy: state.reporting.is_some_and(|r| r.raw_xy),
                force_raw_xy: state.reporting.is_some_and(|r| r.force_raw_xy),
                remap: state.reporting.and_then(|r| r.remap).map(|cid| cid.0),
                analytics_key_events: state.reporting.is_some_and(|r| r.analytics_key_events),
                raw_wheel: state.reporting.is_some_and(|r| r.raw_wheel),
            })
            .collect::<Vec<_>>();

        let mut snapshot = DeviceSnapshot {
            path: selector,
            device_name,
            model_id,
            model_name,
            connection,
            firmware,
            capabilities,
            current_dpi,
            current_rate,
            active_stage: 0,
            active_profile_slot: active_slot,
            active_profile_name: String::new(),
            dpi_stages: Vec::new(),
            buttons: Vec::new(),
            gshift_buttons: Vec::new(),
            photo_url: None,
            spots: Vec::new(),
            visual: None,
            button_defs: Vec::new(),
            smartshift_mode: smartshift.map(|state| state.mode.as_byte()).unwrap_or(0),
            smartshift_threshold: smartshift.map(|state| state.threshold).unwrap_or(0),
            has_hi_res_wheel,
            has_dpi,
            has_report_rate,
            has_onboard_profiles,
            supports_profile_auto_init: matches!(profile_format, 2..=5),
            wheel_hi_res: wheel_mode.map(|mode| mode.hi_res).unwrap_or(false),
            wheel_inverted: wheel_mode.map(|mode| mode.inverted).unwrap_or(false),
            reprog_controls: control_summaries,
            ..DeviceSnapshot::default()
        };
        if let Some(descriptor) = descriptor.as_ref() {
            apply_descriptor_visual(&mut snapshot, descriptor);
        }
        let hardware_stage = OnboardProfiles::get_current_dpi_index(dev.client_mut()).ok();
        if let Some(profile) = &active_profile_data {
            let stage = hardware_stage
                .map(usize::from)
                .filter(|index| *index < profile.dpi_levels.len())
                .unwrap_or(usize::from(profile.active_dpi));
            snapshot.active_stage = stage.min(u8::MAX as usize) as u8;
            snapshot.dpi_stages = profile.dpi_levels.clone();
            snapshot.buttons = profile.buttons.clone();
            snapshot.gshift_buttons = profile.gshift_buttons.clone();
            snapshot.active_profile_name = profile_name(profile, active_slot);
            if sensor.is_none()
                && let Some(level) = profile.dpi_levels.get(stage)
            {
                snapshot.current_dpi = level.x;
            }
        }

        snapshot.hardware_brightness = read_hardware_brightness(dev);

        let mut session = Self {
            battery_caps: None,
            device,
            snapshot,
            profile_format,
            sector_size,
            profile_count,
            sectors,
            directory,
            factory_directory,
            user_directory_present,
            active_sector,
            active_profile,
            active_read_only: read_only,
            profiles: Vec::new(),
            audio: None,
            reprog_controls,
            reprog_button_sources: HashMap::new(),
            lighting_info: None,
            lighting_lease: None,
            supported_dpi,
            per_key_mode: PerKeyMode::None,
        };
        session.init_lighting();
        Ok(session)
    }
}

/// Recomputes the descriptor-backed visual metadata (runtime cache first, then
/// bundled pack) and physical button inventory for `snapshot`.
pub(crate) fn apply_descriptor_visual(snapshot: &mut DeviceSnapshot, descriptor: &MouseDescriptor) {
    let visual = crate::assets::effective_visual(descriptor);
    let photo_url = visual
        .as_ref()
        .filter(|visual| visual.has_photo())
        .and_then(|visual| visual.photo_url.clone());
    let spots = visual
        .as_ref()
        .filter(|visual| visual.has_photo())
        .map(|visual| {
            let mut all = visual.spots.clone();
            all.extend(visual.side_spots.iter().cloned());
            all
        })
        .unwrap_or_default();
    snapshot.photo_url = photo_url;
    snapshot.spots = spots;
    snapshot.visual = visual;
    snapshot.button_defs = descriptor.buttons.clone();
}

fn probe_capabilities(
    device: &mut HidppDevice<HidrawTransport>,
    descriptor: Option<&MouseDescriptor>,
) -> DeviceCapabilities {
    let has_smartshift = smartshift_supported(device);
    // Audio categories trust their desktop-probed descriptor capabilities and
    // only OR in a live unified-battery probe; mouse-specific probing would
    // otherwise advertise surfaces the headset does not implement.
    if let Some(descriptor) = descriptor.filter(|d| d.category.is_audio()) {
        let mut caps = descriptor.capabilities().unwrap_or_default();
        if device.has_feature(lxhub_hidpp::features::UnifiedBattery::FEATURE_ID) {
            caps.has_battery = true;
        }
        caps.has_smartshift = has_smartshift;
        caps.has_brightness_control = device.has_brightness_control();
        return caps;
    }
    if let Some(descriptor) = descriptor.filter(|d| d.category.is_keyboard()) {
        let mut caps = descriptor.capabilities().unwrap_or_default();
        caps.has_smartshift = has_smartshift;
        probe_keyboard_capabilities(device, &mut caps);
        return caps;
    }

    let mut caps = descriptor
        .and_then(|d| d.capabilities().ok())
        .unwrap_or_default();

    caps.polling_rates = if device.has_feature(ReportRate::FEATURE_ID)
        || device.has_feature(ExtendedReportRate::FEATURE_ID)
    {
        device.supported_report_rates().unwrap_or_default()
    } else {
        Vec::new()
    };
    caps.rgb_zones = if device.has_feature(RgbEffects::FEATURE_ID) {
        device.rgb_zone_count().unwrap_or(0)
    } else {
        match device.led_info() {
            Ok(info) => info.zone_count,
            Err(_) => 0,
        }
    };
    caps.has_battery = device.has_feature(lxhub_hidpp::features::UnifiedBattery::FEATURE_ID);
    caps.has_smartshift = has_smartshift;
    caps.has_brightness_control = device.has_brightness_control();
    if device.has_feature(OnboardProfiles::FEATURE_ID) {
        if let Ok(desc) = device.profiles_desc() {
            caps.onboard_profiles = desc.profile_count;
            caps.button_count = desc.button_count;
            caps.has_gshift = desc.has_g_shift();
        } else {
            caps.onboard_profiles = 0;
            caps.has_gshift = false;
        }
    } else {
        caps.onboard_profiles = 0;
        caps.has_gshift = false;
    }
    if let Ok(values) = device.dpi_list(0)
        && !values.is_empty()
    {
        if let (Some(min), Some(max)) = (values.iter().min(), values.iter().max()) {
            caps.dpi = DpiRange::new(*min, *max, derive_step(&values));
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
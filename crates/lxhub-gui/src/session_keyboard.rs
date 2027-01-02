//! Keyboard-specific probing and session builder. Split from `session.rs` to
//! keep modules focused; all functions block and run on the worker thread only.

use lxhub_core::{DeviceCapabilities, KeyboardCapabilities};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::features::backlight::{Backlight, BacklightState};
use lxhub_hidpp::features::brightness_control::BrightnessControl;
use lxhub_hidpp::features::color_led::ColorLedEffects;
use lxhub_hidpp::features::g_keys::GKey;
use lxhub_hidpp::features::game_mode::GameMode;
use lxhub_hidpp::features::m_keys::MKey;
use lxhub_hidpp::features::per_key_illumination::PerKeyIllumination;
use lxhub_hidpp::features::per_key_legacy::PerKeyLegacy;
use lxhub_hidpp::features::rgb_effects::RgbEffects;
use lxhub_hidpp::{HidppDevice, HidrawDeviceInfo, HidrawTransport};

use crate::messages::DeviceSnapshot;
use crate::session::{PerKeyMode, Session};
use crate::session_probe::read_firmware;

/// Feature 0x8081 – PerKeyIllumination (zone-addressed per-key RGB lighting).
pub(crate) const FEATURE_PER_KEY_ILLUMINATION: u16 = PerKeyIllumination::FEATURE_ID;
/// Feature 0x8080 – legacy PerKeyLighting (64-byte raw report stream).
pub(crate) const FEATURE_PER_KEY_LEGACY: u16 = PerKeyLegacy::FEATURE_ID;

/// Resolves which per-key path the device supports and its present zones.
///
/// 0x8081 wins when it reports zones; when it reports none (or is absent) but
/// the device advertises 0x8080, the legacy whole-keyboard path is used and
/// exposes the synthetic zone `0`.
pub(crate) fn probe_per_key_mode(
    device: &mut HidppDevice<HidrawTransport>,
) -> (PerKeyMode, Vec<u8>) {
    let has_v2 = device.has_feature(FEATURE_PER_KEY_ILLUMINATION);
    let has_legacy = device.has_feature(FEATURE_PER_KEY_LEGACY);
    if has_v2 {
        let zones = device.per_key_present_zones().unwrap_or_default();
        if !zones.is_empty() {
            return (PerKeyMode::V2, zones);
        }
        if has_legacy {
            return (PerKeyMode::Legacy, vec![0]);
        }
        return (PerKeyMode::V2, Vec::new());
    }
    if has_legacy {
        return (PerKeyMode::Legacy, vec![0]);
    }
    (PerKeyMode::None, Vec::new())
}

/// Merges live keyboard probes into descriptor-derived capabilities.
pub(crate) fn probe_keyboard_capabilities(
    device: &mut HidppDevice<HidrawTransport>,
    caps: &mut DeviceCapabilities,
) {
    let has_per_key_v2 = device.has_feature(FEATURE_PER_KEY_ILLUMINATION);
    let has_per_key_legacy = device.has_feature(FEATURE_PER_KEY_LEGACY);
    let has_game_mode = device.has_feature(GameMode::FEATURE_ID);
    let has_g_keys = device.has_feature(GKey::FEATURE_ID);
    let has_led = device.has_feature(ColorLedEffects::FEATURE_ID);
    let has_rgb_effects = device.has_feature(RgbEffects::FEATURE_ID);
    let has_backlight = device.has_feature(Backlight::FEATURE_ID);

    let rgb_zones = if has_rgb_effects {
        device.rgb_zone_count().ok().filter(|count| *count > 0)
    } else if has_led {
        device
            .led_info()
            .ok()
            .map(|info| info.zone_count)
            .filter(|count| *count > 0)
    } else {
        None
    };
    let g_keys = if has_g_keys {
        device.g_key_capabilities().ok()
    } else {
        None
    };
    let has_battery = device.has_feature(lxhub_hidpp::features::UnifiedBattery::FEATURE_ID);

    // HID++ keyboards must reflect live feature presence; descriptors only
    // supply static layout metadata (and remain authoritative for non-HID++
    // boards that expose no feature table to probe).
    caps.rgb_zones = rgb_zones.unwrap_or(0);
    caps.has_battery = has_battery;
    caps.has_brightness_control = device.has_feature(BrightnessControl::FEATURE_ID);
    let keyboard = caps
        .keyboard
        .get_or_insert_with(KeyboardCapabilities::default);
    keyboard.has_per_key_rgb = has_per_key_v2 || has_per_key_legacy;
    keyboard.has_game_mode = has_game_mode;
    keyboard.g_key_count = g_keys.map(|keys| keys.key_count).unwrap_or(0);
    keyboard.has_backlight = has_backlight;
}

/// Probes live keyboard state (Game Mode, G-key states, brightness) into `snapshot`.
pub(crate) fn apply_keyboard_state(
    device: &mut HidppDevice<HidrawTransport>,
    snapshot: &mut DeviceSnapshot,
) {
    let has_game_mode = device.has_feature(GameMode::FEATURE_ID);
    let g_key_count = snapshot
        .capabilities
        .keyboard()
        .map(|keyboard| keyboard.g_key_count)
        .unwrap_or(0);

    let game_mode = if has_game_mode {
        device
            .game_mode()
            .ok()
            .map(|state| state.enabled)
            .unwrap_or(false)
    } else {
        false
    };
    let backlight = if device.has_feature(Backlight::FEATURE_ID) {
        device.keyboard_backlight_state().ok().flatten()
    } else {
        None
    };
    let brightness = backlight
        .as_ref()
        .map(|state| backlight_percentage(state.current_level, state.nb_levels))
        .unwrap_or_else(|| device.keyboard_brightness().ok().flatten().unwrap_or(0));
    let backlight_snapshot = backlight.as_ref().map(backlight_state_snapshot);
    let g_key_states = (0..g_key_count)
        .map(|key| device.g_key_state(key).unwrap_or(false))
        .collect();
    let m_key_count = if device.has_feature(MKey::FEATURE_ID) {
        device
            .m_key_capabilities()
            .map(|caps| caps.key_count)
            .unwrap_or(0)
    } else {
        0
    };
    let m_key_states = (0..m_key_count)
        .map(|key| device.m_key_state(key).unwrap_or(false))
        .collect();

    snapshot.game_mode = game_mode;
    snapshot.keyboard_brightness = brightness;
    snapshot.keyboard_backlight = backlight_snapshot;
    snapshot.hardware_brightness = device.hardware_brightness().ok().flatten().unwrap_or(0);
    snapshot.g_key_states = g_key_states;
    snapshot.m_key_count = m_key_count;
    snapshot.m_key_states = m_key_states;
}

/// Reads hardware brightness (0x8040) as a 0..=100 percentage, or `0` when
/// the device does not expose the feature or the read fails.
pub(crate) fn read_hardware_brightness(device: &mut HidppDevice<HidrawTransport>) -> u8 {
    device.hardware_brightness().ok().flatten().unwrap_or(0)
}

/// Projects a 0x1982 [`BacklightState`] into the snapshot DTO.
pub(crate) fn backlight_state_snapshot(state: &BacklightState) -> crate::messages::KeyboardBacklightState {
    crate::messages::KeyboardBacklightState {
        enabled: state.enabled,
        mode: state.mode.as_u8(),
        status: state.status,
        nb_levels: state.nb_levels,
        level: state.current_level,
        power_save: state.power_save,
        supports_automatic: state.supports_automatic,
        supports_level: state.supports_level,
        supports_power_save: state.supports_power_save,
        supports_duration: state.supports_duration,
        duration_seconds: state.duration_seconds.unwrap_or(0),
    }
}

fn backlight_percentage(level: u8, nb_levels: u8) -> u8 {
    lxhub_hidpp::features::backlight::level_to_percentage(level, nb_levels)
}

/// Builds a keyboard session from the opened device (if any) and resolved capabilities.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_keyboard(
    path: &str,
    mut device: Option<HidppDevice<HidrawTransport>>,
    capabilities: DeviceCapabilities,
    descriptor: Option<&MouseDescriptor>,
    info: Option<&HidrawDeviceInfo>,
    connection: String,
    model_id: String,
    model_name: String,
) -> Session {
    let device_name = descriptor
        .map(|d| d.name.clone())
        .or_else(|| info.map(|node| node.device_name.clone()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unknown keyboard".into());
    let firmware = device.as_mut().map(read_firmware).unwrap_or_default();
    let mut snapshot = DeviceSnapshot {
        path: path.to_string(),
        device_name,
        model_id,
        model_name,
        connection,
        firmware,
        capabilities,
        ..DeviceSnapshot::default()
    };
    if let Some(dev) = device.as_mut() {
        apply_keyboard_state(dev, &mut snapshot);
    }
    let mut session = Session {
        battery_caps: None,
        device,
        snapshot,
        profile_format: 0,
        sector_size: 0,
        profile_count: 0,
        sectors: Vec::new(),
        directory: Vec::new(),
        factory_directory: Vec::new(),
        user_directory_present: false,
        active_sector: None,
        active_profile: None,
        active_read_only: false,
        profiles: Vec::new(),
        audio: None,
        reprog_controls: Vec::new(),
        reprog_button_sources: std::collections::HashMap::new(),
        lighting_info: None,
        lighting_lease: None,
        supported_dpi: Vec::new(),
        per_key_mode: PerKeyMode::None,
    };
    if let Some(dev) = session.device.as_mut() {
        let (mode, zones) = probe_per_key_mode(dev);
        session.per_key_mode = mode;
        session.snapshot.per_key_zones = zones;
    }
    session.init_lighting();
    session
}

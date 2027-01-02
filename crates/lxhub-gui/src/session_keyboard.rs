//! Keyboard-specific probing and session builder. Split from `session.rs` to
//! keep modules focused; all functions block and run on the worker thread only.

use lxhub_core::{DeviceCapabilities, KeyboardCapabilities};
use lxhub_devices::MouseDescriptor;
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
    let has_backlight = device.has_backlight_control();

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
    let has_led = device.has_feature(ColorLedEffects::FEATURE_ID);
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
    let brightness = if has_led || device.has_feature(lxhub_hidpp::features::Backlight::FEATURE_ID)
    {
        device.keyboard_brightness().ok().flatten().unwrap_or(0)
    } else {
        0
    };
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
    snapshot.g_key_states = g_key_states;
    snapshot.m_key_count = m_key_count;
    snapshot.m_key_states = m_key_states;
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

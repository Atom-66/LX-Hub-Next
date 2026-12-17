//! Keyboard-specific probing and session builder. Split from `session.rs` to
//! keep modules focused; all functions block and run on the worker thread only.

use lxhub_core::{DeviceCapabilities, KeyboardCapabilities};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::features::color_led::ColorLedEffects;
use lxhub_hidpp::features::game_mode::GameMode;
use lxhub_hidpp::features::g_keys::GKey;
use lxhub_hidpp::features::rgb_effects::RgbEffects;
use lxhub_hidpp::{HidppDevice, HidrawDeviceInfo, HidrawTransport};

use crate::messages::DeviceSnapshot;
use crate::session::Session;
use crate::session_probe::{read_battery, read_firmware};

/// Feature 0x8081 – PerKeyIllumination (per-key RGB lighting).
pub(crate) const FEATURE_PER_KEY_ILLUMINATION: u16 = 0x8081;

/// Merges live keyboard probes into descriptor-derived capabilities.
pub(crate) fn probe_keyboard_capabilities(
    device: &mut HidppDevice<HidrawTransport>,
    caps: &mut DeviceCapabilities,
) {
    let has_per_key = device.has_feature(FEATURE_PER_KEY_ILLUMINATION);
    let has_game_mode = device.has_feature(GameMode::FEATURE_ID);
    let has_g_keys = device.has_feature(GKey::FEATURE_ID);
    let has_led = device.has_feature(ColorLedEffects::FEATURE_ID);
    let has_rgb_effects = device.has_feature(RgbEffects::FEATURE_ID);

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
    let has_battery = device.battery_capabilities().is_ok();

    if let Some(zones) = rgb_zones {
        caps.rgb_zones = zones;
    }
    if has_battery {
        caps.has_battery = true;
    }
    let keyboard = caps
        .keyboard
        .get_or_insert_with(KeyboardCapabilities::default);
    if has_per_key {
        keyboard.has_per_key_rgb = true;
    }
    if has_game_mode {
        keyboard.has_game_mode = true;
    }
    if let Some(g_keys) = g_keys {
        keyboard.g_key_count = g_keys.key_count;
    }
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
    let brightness = if has_led {
        device.led_brightness().unwrap_or(0)
    } else {
        0
    };
    let g_key_states = (0..g_key_count)
        .map(|key| device.g_key_state(key).unwrap_or(false))
        .collect();

    snapshot.game_mode = game_mode;
    snapshot.keyboard_brightness = brightness;
    snapshot.g_key_states = g_key_states;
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
    let led_zones = capabilities.rgb_zones;
    let device_name = descriptor
        .map(|d| d.name.clone())
        .or_else(|| info.map(|node| node.device_name.clone()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unknown keyboard".into());
    let firmware = device.as_mut().map(read_firmware).unwrap_or_default();
    let battery_text = device
        .as_mut()
        .map(|dev| read_battery(dev, &capabilities))
        .unwrap_or_default();
    let mut snapshot = DeviceSnapshot {
        path: path.to_string(),
        device_name,
        model_id,
        model_name,
        connection,
        firmware,
        capabilities,
        battery_text,
        led_zones,
        ..DeviceSnapshot::default()
    };
    if let Some(dev) = device.as_mut() {
        apply_keyboard_state(dev, &mut snapshot);
    }
    Session {
        device,
        snapshot,
        profile_format: 0,
        sector_size: 0,
        profile_count: 0,
        sectors: Vec::new(),
        active_sector: None,
        active_profile: None,
        profiles: Vec::new(),
        audio: None,
    }
}

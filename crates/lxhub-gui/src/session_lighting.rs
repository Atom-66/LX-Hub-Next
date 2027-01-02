//! Session-level RGB lighting: device discovery cache, persisted settings and
//! safe hardware writes through `lxhub_hidpp::lighting`.

use std::time::Duration;

use lxhub_core::{LightingEffect, RgbColor, ZoneLightingSetting};
use lxhub_hidpp::features::per_key_legacy::PerKeyLegacy;
use lxhub_hidpp::lighting::{LightingFeature, LightingInfo};

use crate::lighting_store;
use crate::messages::{LightingZoneState, PerKeyColorState};
use crate::session::{PerKeyMode, Session};

/// Spacing between staged lighting frames; the controller drops closely
/// spaced reports (matches OpenLogi's `FRAME_GAP`).
pub(crate) const FRAME_GAP: Duration = Duration::from_millis(8);

impl Session {
    pub(crate) fn lighting_key(&self) -> String {
        lighting_store::lighting_key(&self.snapshot.model_id, &self.snapshot.device_name)
    }

    /// Probes the device's RGB effect lists, loads saved zone and per-key
    /// settings, and re-applies them so the device state survives an app
    /// restart or reconnect.
    pub(crate) fn init_lighting(&mut self) {
        self.init_zone_lighting();
        self.init_per_key_colors();
    }

    fn init_zone_lighting(&mut self) {
        let zones = self.snapshot.capabilities.rgb_zones;
        if zones == 0 {
            self.snapshot.lighting.clear();
            return;
        }
        let info = self
            .device
            .as_mut()
            .and_then(|device| device.lighting_info().ok().flatten());
        if let Some(info) = info.as_ref()
            && !info.zones.is_empty()
        {
            self.snapshot.capabilities.rgb_zones = info.zones.len().min(usize::from(u8::MAX)) as u8;
        }
        self.lighting_info = info.clone();
        let zone_count = usize::from(self.snapshot.capabilities.rgb_zones);
        let key = self.lighting_key();
        let saved = lighting_store::load_for(&key);
        let had_saved = !saved.is_empty();
        // Devices with HID++ 0x8040 BrightnessControl take brightness as a
        // hardware value; colour is written unscaled. Without the feature the
        // brightness is folded into the RGB colour as before.
        let hw_brightness = self.snapshot.capabilities.has_brightness_control;
        let mut states = Vec::with_capacity(zone_count);
        for index in 0..zone_count {
            let zone = index as u8;
            let supported = info
                .as_ref()
                .and_then(|info| info.zone(zone))
                .map(|entry| entry.supported_effects.clone())
                .unwrap_or_default();
            let mut setting = saved
                .get(index)
                .map(|setting| setting.clamped())
                .unwrap_or_else(ZoneLightingSetting::default_static);
            if !supported.is_empty() && !supported.contains(&setting.effect) {
                // The stored effect is not advertised by this device: fall
                // back to static instead of sending an unknown effect id.
                setting = ZoneLightingSetting::default_static();
            }
            states.push(LightingZoneState {
                setting,
                supported_effects: supported.clone(),
            });
        }
        if had_saved && hw_brightness {
            let percent = states
                .first()
                .map(|state| state.setting.brightness)
                .unwrap_or(100);
            if let Ok(actual) = self.apply_hardware_brightness(percent) {
                self.snapshot.hardware_brightness = actual;
            }
        }
        for (index, state) in states.iter_mut().enumerate() {
            let zone = index as u8;
            if had_saved && !state.supported_effects.is_empty() {
                let effect = if hw_brightness {
                    state.setting.effect_value()
                } else {
                    state.setting.hardware_effect()
                };
                let _ = self.apply_hardware_effect(zone, &effect);
                if zone_count > 1 {
                    std::thread::sleep(FRAME_GAP);
                }
            }
        }
        self.snapshot.lighting = states;
    }

    /// Loads saved per-key colours and re-applies them to the hardware. Saved
    /// zones the device no longer reports are skipped.
    fn init_per_key_colors(&mut self) {
        if self.per_key_mode == PerKeyMode::None {
            self.snapshot.per_key_colors.clear();
            return;
        }
        let present = self.snapshot.per_key_zones.clone();
        let key = self.lighting_key();
        let saved = lighting_store::load_per_key_for(&key);
        let mut states = Vec::new();
        for (zone, color) in saved {
            if !present.contains(&zone) {
                continue;
            }
            let _ = self.apply_per_key_color_hardware(zone, color);
            states.push(PerKeyColorState { zone, color });
        }
        self.snapshot.per_key_colors = states;
    }

    /// Writes one hardware effect using the discovered layout, without
    /// touching the saved settings or snapshot.
    fn apply_hardware_effect(&mut self, zone: u8, effect: &LightingEffect) -> Result<(), String> {
        let info: LightingInfo = self
            .lighting_info
            .clone()
            .ok_or_else(|| "this device does not expose controllable RGB lighting".to_string())?;
        let Some(device) = self.device.as_mut() else {
            return Err("no HID++ device is open".into());
        };
        device
            .apply_lighting_zone(&info, &mut self.lighting_lease, zone, effect)
            .map(|_| ())
            .map_err(|err| err.to_string())
    }

    /// Writes hardware brightness through 0x8040 and returns the verified
    /// percentage the device reports.
    pub(crate) fn apply_hardware_brightness(&mut self, percent: u8) -> Result<u8, String> {
        let device = self.hidpp()?;
        device
            .set_brightness_percent(percent.min(100))
            .map_err(|err| err.to_string())
    }

    /// Writes one per-key colour to the hardware using the session's protocol:
    ///
    /// - `0x8081`: when the keyboard also exposes `0x8071` (`RgbEffects`), the
    ///   `ALL_CLUSTERS` software-control lease is claimed first (kept for the
    ///   session and released on drop), a volatile Static base colour is written
    ///   to every cluster that advertises it, then the per-key frame is sent
    ///   with 8 ms pacing. A freshly claimed lease replays the per-key frame
    ///   once because the first frame can land before the firmware leaves
    ///   onboard mode. `Busy` retries live in the feature wrapper.
    /// - `0x8080`: streams the 64-byte raw `0x12` reports and commits.
    pub(crate) fn apply_per_key_color_hardware(
        &mut self,
        zone: u8,
        color: RgbColor,
    ) -> Result<(), String> {
        match self.per_key_mode {
            PerKeyMode::None => Err("this keyboard has no per-key RGB controller".into()),
            PerKeyMode::Legacy => {
                let Some(device) = self.device.as_mut() else {
                    return Err("no HID++ device is open".into());
                };
                PerKeyLegacy::set_all_keys_color(device.client_mut(), color)
                    .map_err(|err| err.to_string())
            }
            PerKeyMode::V2 => {
                let info = self
                    .lighting_info
                    .clone()
                    .filter(|info| info.feature == LightingFeature::RgbEffects);
                let lease_was_held = self.lighting_lease.is_some();
                let Some(device) = self.device.as_mut() else {
                    return Err("no HID++ device is open".into());
                };
                let mut uses_control = false;
                if let Some(info) = info.as_ref() {
                    uses_control = info.zones.iter().any(|entry| entry.target_for(1).is_some());
                }
                if let (true, Some(info)) = (uses_control, info.as_ref()) {
                    for entry in &info.zones {
                        if entry.target_for(1).is_none() {
                            continue;
                        }
                        device
                            .apply_lighting_zone(
                                info,
                                &mut self.lighting_lease,
                                entry.zone,
                                &LightingEffect::Static(color),
                            )
                            .map_err(|err| err.to_string())?;
                        std::thread::sleep(FRAME_GAP);
                    }
                }
                device
                    .set_per_key_zones_color(&[zone], color)
                    .map_err(|err| err.to_string())?;
                std::thread::sleep(FRAME_GAP);
                if uses_control && !lease_was_held {
                    // The first frame after a fresh 0x8071 claim can race the
                    // firmware's mode switch; replay it once.
                    device
                        .set_per_key_zones_color(&[zone], color)
                        .map_err(|err| err.to_string())?;
                    std::thread::sleep(FRAME_GAP);
                }
                Ok(())
            }
        }
    }

    /// Applies a user-saved lighting setting to one zone, validates that the
    /// zone and effect are advertised, updates the snapshot and persists the
    /// complete zone configuration to `lighting.json`.
    pub fn apply_lighting(
        &mut self,
        zone: u8,
        kind: u8,
        rgb: (u8, u8, u8),
        brightness: u8,
        period_ms: u16,
    ) -> Result<(), String> {
        let zones = self.snapshot.capabilities.rgb_zones;
        if zones == 0 {
            return Err("this device has no RGB lighting".into());
        }
        if zone >= zones {
            return Err(format!(
                "lighting zone {} is not present on this device",
                zone + 1
            ));
        }
        let setting = ZoneLightingSetting::new(
            kind.min(4),
            RgbColor::new(rgb.0, rgb.1, rgb.2),
            brightness.min(100),
            period_ms,
        )
        .clamped();
        let info = self
            .lighting_info
            .clone()
            .ok_or_else(|| "this device does not expose controllable RGB lighting".to_string())?;
        let supported = info
            .zone(zone)
            .map(|entry| entry.supported_effects.clone())
            .unwrap_or_default();
        if !supported.contains(&setting.effect) {
            return Err(format!(
                "lighting mode {} is not supported by zone {} on this device",
                setting.effect,
                zone + 1
            ));
        }
        let hw_brightness = self.snapshot.capabilities.has_brightness_control;
        let actual_brightness = if hw_brightness {
            Some(self.apply_hardware_brightness(setting.brightness)?)
        } else {
            None
        };
        let effect = if hw_brightness {
            setting.effect_value()
        } else {
            setting.hardware_effect()
        };
        self.apply_hardware_effect(zone, &effect)?;
        if let Some(actual) = actual_brightness {
            self.snapshot.hardware_brightness = actual;
        }

        if self.snapshot.lighting.len() != usize::from(zones) {
            self.snapshot.lighting = (0..zones)
                .map(|index| {
                    let supported = info
                        .zone(index)
                        .map(|entry| entry.supported_effects.clone())
                        .unwrap_or_default();
                    LightingZoneState {
                        setting: ZoneLightingSetting::default_static(),
                        supported_effects: supported,
                    }
                })
                .collect();
        }
        let zone_index = usize::from(zone);
        self.snapshot.lighting[zone_index].setting = setting;
        self.snapshot.lighting[zone_index].supported_effects = supported;
        let settings: Vec<ZoneLightingSetting> = self
            .snapshot
            .lighting
            .iter()
            .map(|state| state.setting)
            .collect();
        let key = self.lighting_key();
        lighting_store::save_for(&key, &settings)
            .map_err(|err| format!("lighting applied, but saving settings failed: {err}"))
    }

    /// Applies one live automation colour frame directly to the hardware,
    /// bypassing the saved per-zone settings.
    pub fn apply_live_effect(&mut self, zone: u8, effect: &LightingEffect) -> Result<(), String> {
        if zone >= self.snapshot.capabilities.rgb_zones {
            return Err(format!(
                "lighting zone {} is not present on this device",
                zone + 1
            ));
        }
        self.apply_hardware_effect(zone, effect)
    }

    /// Hands `RgbEffects` cluster control back to the firmware (clears only
    /// the `ALL_CLUSTERS` bit, preserving the original flags/events).
    pub fn release_lighting_control(&mut self) {
        if let Some(device) = self.device.as_mut() {
            let _ = device.release_lighting_control(&mut self.lighting_lease);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.release_lighting_control();
    }
}

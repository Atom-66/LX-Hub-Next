//! Session-level RGB lighting: device discovery cache, persisted settings and
//! safe hardware writes through `lxhub_hidpp::lighting`.

use lxhub_core::{LightingEffect, RgbColor, ZoneLightingSetting};
use lxhub_hidpp::lighting::LightingInfo;

use crate::lighting_store;
use crate::messages::LightingZoneState;
use crate::session::Session;

impl Session {
    fn lighting_key(&self) -> String {
        lighting_store::lighting_key(&self.snapshot.model_id, &self.snapshot.device_name)
    }

    /// Probes the device's RGB effect lists, loads saved zone settings, and
    /// re-applies them so the device state survives an app restart.
    pub(crate) fn init_lighting(&mut self) {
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
            if had_saved && !supported.is_empty() {
                let effect = setting.hardware_effect();
                let _ = self.apply_hardware_effect(zone, &effect);
            }
        }
        self.snapshot.lighting = states;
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
        self.apply_hardware_effect(zone, &setting.hardware_effect())?;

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

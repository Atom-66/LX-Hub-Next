//! Audio control state for the active session: HID++ sidetone/auto-sleep and
//! battery probes, equalizer curve state, and the `pactl` mixer fallback.
//!
//! Every method blocks and is only ever called on the worker thread.

use std::path::PathBuf;

use lxhub_audio::PactlMixer;
use lxhub_audio::eq::EqState;
use lxhub_audio::hidpp::{self, AudioHidppProfile};
use lxhub_audio::profiles::EqProfileStore;
use lxhub_core::{AudioCapabilities, EqPreset};
use lxhub_hidpp::{HidppDevice, HidrawTransport};

use crate::messages::DeviceSnapshot;

/// Live audio state for one headset or microphone session.
pub struct AudioControl {
    pid: u16,
    profile: Option<AudioHidppProfile>,
    pub mixer: PactlMixer,
    pub eq: EqState,
    /// Factory presets plus user custom EQ profiles for this device.
    pub profiles: EqProfileStore,
    profile_key: String,
    pub caps: AudioCapabilities,
    /// Battery reporting capability (shared with the mouse/device capabilities).
    pub has_battery: bool,
    pub config_dir: Option<PathBuf>,
    pub sidetone: u8,
    pub mic_gain: u8,
    pub mic_muted: bool,
    pub auto_sleep_minutes: u8,
    pub battery_text: String,
}

impl AudioControl {
    /// Builds audio state for `pid`, sized from the descriptor's capabilities.
    /// Does not touch the filesystem; [`AudioControl::load_profiles`] loads
    /// persisted custom profiles when a session is opened.
    pub fn new(pid: u16, caps: AudioCapabilities, has_battery: bool) -> Self {
        let bands = caps.eq_band_count() as u8;
        Self {
            pid,
            profile: hidpp::profile_for_pid(pid),
            mixer: PactlMixer::new(),
            eq: EqState::new(bands),
            profiles: EqProfileStore::new(bands),
            profile_key: format!("audio-{pid:04x}-eq"),
            caps,
            has_battery,
            config_dir: config_dir(),
            sidetone: 0,
            mic_gain: 100,
            mic_muted: false,
            auto_sleep_minutes: 0,
            battery_text: String::new(),
        }
    }

    /// Loads persisted custom EQ profiles for this device and applies the
    /// active profile's curve. A missing/invalid file keeps factory defaults.
    pub fn load_profiles(&mut self, model_id: &str) {
        if !self.caps.supports_eq() {
            return;
        }
        if !model_id.trim().is_empty() {
            self.profile_key = sanitize_key(&format!("{model_id}-audio-eq"));
        }
        let Some(path) = self.profile_path() else {
            return;
        };
        if let Ok(store) = EqProfileStore::load_file(&path, self.eq.bands()) {
            self.profiles = store;
            self.sync_active_curve();
        }
    }

    /// Reads the headset battery voltage over HID++, if available.
    pub fn probe_battery(&mut self, device: &mut HidppDevice<HidrawTransport>) {
        if !self.has_battery {
            return;
        }
        let Some(profile) = self.profile else { return };
        if let Ok(battery) = hidpp::read_battery(device.client_mut(), &profile) {
            let state = if battery.full {
                " · full"
            } else if battery.charging {
                " · charging"
            } else {
                ""
            };
            self.battery_text = format!("{} mV{state}", battery.voltage_mv);
        }
    }

    /// Sets the sidetone level (`0..=100`) over HID++.
    pub fn set_sidetone(
        &mut self,
        device: Option<&mut HidppDevice<HidrawTransport>>,
        level: u8,
    ) -> Result<(), String> {
        if !self.caps.has_sidetone {
            return Err("this device does not expose sidetone".to_string());
        }
        let profile = self
            .profile
            .ok_or_else(|| "sidetone is not exposed over HID++ for this device".to_string())?;
        let device = device.ok_or_else(|| "device is not connected over HID++".to_string())?;
        self.sidetone =
            hidpp::set_sidetone(device.client_mut(), &profile, level).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Sets the inactivity auto-sleep timer in minutes over HID++.
    pub fn set_auto_sleep(
        &mut self,
        device: Option<&mut HidppDevice<HidrawTransport>>,
        minutes: u8,
    ) -> Result<(), String> {
        if !self.caps.has_auto_sleep {
            return Err("this device does not expose auto-sleep".to_string());
        }
        let profile = self
            .profile
            .ok_or_else(|| "auto-sleep is not exposed over HID++ for this device".to_string())?;
        let device = device.ok_or_else(|| "device is not connected over HID++".to_string())?;
        self.auto_sleep_minutes =
            hidpp::set_inactive_time(device.client_mut(), self.pid, &profile, minutes)
                .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Updates one equalizer band and rewrites the PipeWire filter-chain config.
    pub fn set_eq_band(&mut self, band: u8, gain_db: i8) -> Result<i8, String> {
        let clamped = self
            .eq
            .set_band(usize::from(band), gain_db)
            .map_err(|e| e.to_string())?;
        self.persist_eq();
        Ok(clamped)
    }

    /// Applies a built-in EQ preset and rewrites the filter-chain config.
    pub fn apply_preset(&mut self, name: &str) -> Result<(), String> {
        let preset = EqPreset::from_name(name)
            .ok_or_else(|| format!("unknown equalizer preset '{name}'"))?;
        let _ = self.profiles.set_active(preset.as_str());
        self.eq.apply_preset(preset);
        self.persist_eq();
        self.persist_profiles();
        Ok(())
    }

    /// Saves the curve as a custom profile (overwriting a same-named custom)
    /// and activates it.
    pub fn save_eq_profile(&mut self, name: &str, bands: &[i8]) -> Result<String, String> {
        self.require_eq()?;
        let profile = self
            .profiles
            .save_profile(name, bands)
            .map_err(|err| err.to_string())?;
        let id = profile.id.clone();
        self.capture_metadata(&id);
        self.profiles
            .set_active(&id)
            .map_err(|err| err.to_string())?;
        self.sync_active_curve();
        self.persist_profiles();
        Ok(id)
    }

    /// Renames and/or updates the bands of an existing custom profile.
    pub fn update_eq_profile(
        &mut self,
        id: &str,
        name: &str,
        bands: &[i8],
    ) -> Result<(), String> {
        self.require_eq()?;
        self.profiles
            .rename_or_update_profile(id, name, bands)
            .map_err(|err| err.to_string())?;
        self.capture_metadata(id);
        if self.profiles.active_id() == id {
            self.sync_active_curve();
        }
        self.persist_profiles();
        Ok(())
    }

    /// Deletes a custom profile (built-ins are rejected by the store).
    pub fn delete_eq_profile(&mut self, id: &str) -> Result<(), String> {
        self.require_eq()?;
        let was_active = self.profiles.active_id() == id;
        self.profiles
            .delete_profile(id)
            .map_err(|err| err.to_string())?;
        if was_active {
            self.sync_active_curve();
        }
        self.persist_profiles();
        Ok(())
    }

    /// Applies an existing profile (built-in or custom) by id.
    pub fn apply_eq_profile(&mut self, id: &str) -> Result<(), String> {
        self.require_eq()?;
        self.profiles
            .set_active(id)
            .map_err(|err| err.to_string())?;
        self.sync_active_curve();
        self.persist_profiles();
        Ok(())
    }

    /// Resets a profile (built-in: factory curve; custom: flat 0 dB curve).
    pub fn reset_eq_profile(&mut self, id: &str) -> Result<(), String> {
        self.require_eq()?;
        self.profiles
            .reset_profile(id)
            .map_err(|err| err.to_string())?;
        self.sync_active_curve();
        self.persist_profiles();
        Ok(())
    }

    /// Drops every custom profile and restores the factory presets.
    pub fn restore_default_eq_profiles(&mut self) -> Result<(), String> {
        self.require_eq()?;
        self.profiles.restore_defaults();
        self.sync_active_curve();
        self.persist_profiles();
        Ok(())
    }

    /// Sets microphone gain through the system mixer.
    pub fn set_mic_gain(&mut self, percent: u8) -> Result<(), String> {
        let percent = percent.min(100);
        self.mixer
            .set_mic_gain(percent)
            .map_err(|e| e.to_string())?;
        self.mic_gain = percent;
        Ok(())
    }

    /// Mutes or unmutes the microphone through the system mixer.
    pub fn set_mic_mute(&mut self, muted: bool) -> Result<(), String> {
        self.mixer.set_mic_mute(muted).map_err(|e| e.to_string())?;
        self.mic_muted = muted;
        Ok(())
    }

    /// Copies audio state into the device snapshot shown by the UI.
    pub fn apply_snapshot(&self, snapshot: &mut DeviceSnapshot) {
        snapshot.eq_gains = self.eq.gains().to_vec();
        if self.caps.supports_eq() {
            snapshot.eq_profiles = self.profiles.profiles().to_vec();
            snapshot.eq_active_profile_id = self.profiles.active_id().to_string();
        } else {
            snapshot.eq_profiles = Vec::new();
            snapshot.eq_active_profile_id = String::new();
        }
        snapshot.sidetone = self.sidetone;
        snapshot.mic_gain = self.mic_gain;
        snapshot.mic_muted = self.mic_muted;
        snapshot.auto_sleep_minutes = self.auto_sleep_minutes;
        if !self.battery_text.is_empty() {
            snapshot.battery_text = self.battery_text.clone();
        }
    }

    fn require_eq(&self) -> Result<(), String> {
        if self.eq.bands() == 0 {
            Err("this device has no equalizer".to_string())
        } else {
            Ok(())
        }
    }

    /// Copies the active profile's stored curve into the live EQ state.
    fn sync_active_curve(&mut self) {
        let gains = self
            .profiles
            .active_profile()
            .map(|profile| profile.bands.clone())
            .unwrap_or_default();
        self.eq.apply_gains(&gains);
        self.persist_eq();
    }

    /// Records the live mixer/headset metadata on a custom profile when supported.
    fn capture_metadata(&mut self, id: &str) {
        let sidetone = self.caps.has_sidetone.then_some(self.sidetone);
        let mic_gain = self.caps.has_mic_gain.then_some(self.mic_gain);
        let auto_sleep = self.caps.has_auto_sleep.then_some(self.auto_sleep_minutes);
        self.profiles
            .set_metadata(id, sidetone, mic_gain, auto_sleep);
    }

    fn profile_path(&self) -> Option<PathBuf> {
        self.config_dir
            .as_ref()
            .map(|dir| dir.join("profiles").join(format!("{}.json", self.profile_key)))
    }

    fn persist_profiles(&self) {
        if let Some(path) = self.profile_path() {
            let _ = self.profiles.save_file(&path);
        }
    }

    /// Persists the equalizer curve when a config directory is available.
    fn persist_eq(&self) {
        if let Some(dir) = &self.config_dir {
            let _ = self.eq.save_filter_chain(dir);
        }
    }
}

/// Sanitizes a device key into a filesystem-safe profile file stem.
fn sanitize_key(raw: &str) -> String {
    raw.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// Resolves the LX-Hub config directory (`LXHUB_CONFIG_DIR`, `$XDG_CONFIG_HOME`,
/// or `$HOME/.config/lx-hub`).
pub fn config_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("LXHUB_CONFIG_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("lx-hub"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".config").join("lx-hub"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> AudioCapabilities {
        AudioCapabilities {
            has_eq: true,
            eq_bands: 5,
            has_sidetone: true,
            has_mic_gain: true,
            has_mic_mute: true,
            has_auto_sleep: true,
            has_surround: false,
        }
    }

    #[test]
    fn new_control_sizes_equalizer_from_capabilities() {
        let control = AudioControl::new(0x0aaa, caps(), true);
        assert_eq!(control.eq.bands(), 5);
        assert_eq!(control.mic_gain, 100);
        assert!(control.profile.is_some());
        let yeti = AudioControl::new(0x0ab7, AudioCapabilities::default(), false);
        assert_eq!(yeti.eq.bands(), 0);
        assert!(yeti.profile.is_none());
    }

    #[test]
    fn eq_band_and_preset_update_state_without_device() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = None;
        assert_eq!(control.set_eq_band(0, 40).unwrap(), 12);
        assert_eq!(control.eq.gains()[0], 12);
        control.apply_preset("bass").unwrap();
        assert_eq!(control.eq.gains(), &[8, 5, 1, 0, 0]);
        assert!(control.apply_preset("nope").is_err());
    }

    #[test]
    fn apply_snapshot_mirrors_audio_fields() {
        let mut control = AudioControl::new(0x0ab7, AudioCapabilities::default(), false);
        control.config_dir = None;
        control.sidetone = 40;
        control.mic_gain = 75;
        control.mic_muted = true;
        control.auto_sleep_minutes = 10;
        control.battery_text = "4100 mV · charging".into();
        let mut snapshot = DeviceSnapshot::default();
        control.apply_snapshot(&mut snapshot);
        assert_eq!(snapshot.sidetone, 40);
        assert_eq!(snapshot.mic_gain, 75);
        assert!(snapshot.mic_muted);
        assert_eq!(snapshot.auto_sleep_minutes, 10);
        assert_eq!(snapshot.battery_text, "4100 mV · charging");
        assert!(snapshot.eq_gains.is_empty());
    }

    #[test]
    fn sidetone_and_auto_sleep_require_hidpp_device() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = None;
        assert!(control.set_sidetone(None, 50).is_err());
        assert!(control.set_auto_sleep(None, 15).is_err());
        let mut yeti = AudioControl::new(0x0ab7, AudioCapabilities::default(), false);
        yeti.config_dir = None;
        assert!(yeti.set_sidetone(None, 50).is_err());
    }

    fn temp_config(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "lxhub-gui-audio-test-{}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn eq_profiles_persist_reload_update_and_delete() {
        let dir = temp_config("persist");
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = Some(dir.clone());
        let id = control.save_eq_profile("Game", &[4, 3, 2, 1, 0]).unwrap();
        assert_eq!(id, "custom-game");
        assert_eq!(control.eq.gains(), &[4, 3, 2, 1, 0]);
        assert!(dir.join("profiles").join("audio-0aaa-eq.json").exists());

        let mut reloaded = AudioControl::new(0x0aaa, caps(), true);
        reloaded.config_dir = Some(dir.clone());
        reloaded.load_profiles("");
        assert_eq!(reloaded.profiles.active_id(), "custom-game");
        assert_eq!(reloaded.eq.gains(), &[4, 3, 2, 1, 0]);
        assert_eq!(reloaded.profiles.profiles().len(), 5);

        reloaded
            .update_eq_profile("custom-game", "Game 2", &[1, 1, 1, 1, 1])
            .unwrap();
        assert_eq!(reloaded.eq.gains(), &[1, 1, 1, 1, 1]);
        assert_eq!(
            reloaded.profiles.profile("custom-game").unwrap().name,
            "Game 2"
        );

        reloaded.delete_eq_profile("custom-game").unwrap();
        assert_eq!(reloaded.profiles.active_id(), "flat");
        assert_eq!(reloaded.eq.gains(), &[0, 0, 0, 0, 0]);

        let mut check = AudioControl::new(0x0aaa, caps(), true);
        check.config_dir = Some(dir.clone());
        check.load_profiles("");
        assert_eq!(check.profiles.profiles().len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_and_edit_builtin_eq_profiles_are_rejected() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = None;
        for id in ["flat", "fps", "bass", "voice"] {
            let err = control.delete_eq_profile(id).unwrap_err();
            assert!(err.contains("built-in"), "{err}");
            let err = control.update_eq_profile(id, "Nope", &[9; 5]).unwrap_err();
            assert!(err.contains("read-only"), "{err}");
        }
        assert_eq!(control.profiles.profiles().len(), 4);
        assert_eq!(control.eq.gains(), &[0, 0, 0, 0, 0]);
    }

    #[test]
    fn reset_modified_curve_and_restore_defaults_return_factory_values() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = None;
        control.apply_eq_profile("bass").unwrap();
        assert_eq!(control.eq.gains(), &[8, 5, 1, 0, 0]);
        control.set_eq_band(0, -12).unwrap();
        assert_eq!(control.eq.gains()[0], -12);
        control.reset_eq_profile("bass").unwrap();
        assert_eq!(control.eq.gains(), &[8, 5, 1, 0, 0]);

        let id = control.save_eq_profile("Mine", &[2, 2, 2, 2, 2]).unwrap();
        control.set_eq_band(0, 9).unwrap();
        control.reset_eq_profile(&id).unwrap();
        assert_eq!(control.eq.gains(), &[0, 0, 0, 0, 0]);

        control.save_eq_profile("Another", &[1, 1, 1, 1, 1]).unwrap();
        control.restore_default_eq_profiles().unwrap();
        assert_eq!(control.eq.gains(), &[0, 0, 0, 0, 0]);
        assert_eq!(control.profiles.profiles().len(), 4);
        assert_eq!(control.profiles.active_id(), "flat");
    }

    #[test]
    fn apply_snapshot_mirrors_eq_profiles_and_active_id() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = None;
        control.save_eq_profile("Snap", &[3, 2, 1, 0, -1]).unwrap();
        let mut snapshot = DeviceSnapshot::default();
        control.apply_snapshot(&mut snapshot);
        assert_eq!(snapshot.eq_active_profile_id, "custom-snap");
        assert_eq!(snapshot.eq_profiles.len(), 5);
        assert!(
            snapshot
                .eq_profiles
                .iter()
                .any(|profile| profile.id == "custom-snap" && !profile.is_builtin)
        );
    }

    #[test]
    fn eq_profile_operations_require_an_equalizer() {
        let mut control = AudioControl::new(0x0ab7, AudioCapabilities::default(), false);
        control.config_dir = None;
        assert_eq!(
            control.apply_eq_profile("flat").unwrap_err(),
            "this device has no equalizer"
        );
        assert!(control.save_eq_profile("X", &[]).is_err());
        assert!(control.restore_default_eq_profiles().is_err());
    }
}

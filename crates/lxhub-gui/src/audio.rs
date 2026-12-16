//! Audio control state for the active session: HID++ sidetone/auto-sleep and
//! battery probes, equalizer curve state, and the `pactl` mixer fallback.
//!
//! Every method blocks and is only ever called on the worker thread.

use std::path::PathBuf;

use lxhub_audio::PactlMixer;
use lxhub_audio::eq::EqState;
use lxhub_audio::hidpp::{self, AudioHidppProfile};
use lxhub_core::{AudioCapabilities, EqPreset};
use lxhub_hidpp::{HidppDevice, HidrawTransport};

use crate::messages::DeviceSnapshot;

/// Live audio state for one headset or microphone session.
pub struct AudioControl {
    pid: u16,
    profile: Option<AudioHidppProfile>,
    pub mixer: PactlMixer,
    pub eq: EqState,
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
    pub fn new(pid: u16, caps: AudioCapabilities, has_battery: bool) -> Self {
        Self {
            pid,
            profile: hidpp::profile_for_pid(pid),
            mixer: PactlMixer::new(),
            eq: EqState::new(caps.eq_band_count() as u8),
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
        self.eq.apply_preset(preset);
        self.persist_eq();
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
        snapshot.sidetone = self.sidetone;
        snapshot.mic_gain = self.mic_gain;
        snapshot.mic_muted = self.mic_muted;
        snapshot.auto_sleep_minutes = self.auto_sleep_minutes;
        if !self.battery_text.is_empty() {
            snapshot.battery_text = self.battery_text.clone();
        }
    }

    /// Persists the equalizer curve when a config directory is available.
    fn persist_eq(&self) {
        if let Some(dir) = &self.config_dir {
            let _ = self.eq.save_filter_chain(dir);
        }
    }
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
}

//! Audio mutating operations on a live session (equalizer, sidetone, mixer).
//! Split from `session_ops` to keep each module focused; all methods block and
//! run on the worker thread only.

use crate::audio::restore_profile_metadata;
use crate::messages::DeviceSnapshot;
use crate::session::Session;

impl Session {
    pub fn set_sidetone(&mut self, level: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        let result = audio
            .set_sidetone(self.device.as_mut(), level)
            .map_err(|err| err.to_string());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_auto_sleep(&mut self, minutes: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        let result = audio
            .set_auto_sleep(self.device.as_mut(), minutes)
            .map_err(|err| err.to_string());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_eq_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.set_eq_enabled(enabled);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_eq_band(&mut self, band: u8, gain_db: i8) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.set_eq_band(band, gain_db).map(|_| ());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_eq_preamp(&mut self, preamp_db: f32, auto_preamp: bool) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.set_eq_preamp(preamp_db, auto_preamp);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn apply_eq_preset(&mut self, name: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.apply_preset(name);
        restore_profile_metadata(audio, self.device.as_mut());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn save_eq_profile(&mut self, name: &str, bands: &[i8]) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.save_eq_profile(name, bands).map(|_| ());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn update_eq_profile(&mut self, id: &str, name: &str, bands: &[i8]) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.update_eq_profile(id, name, bands);
        restore_profile_metadata(audio, self.device.as_mut());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn delete_eq_profile(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.delete_eq_profile(id);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn apply_eq_profile(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.apply_eq_profile(id);
        restore_profile_metadata(audio, self.device.as_mut());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn reset_eq_profile(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.reset_eq_profile(id);
        restore_profile_metadata(audio, self.device.as_mut());
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn restore_default_eq_profiles(&mut self) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        let result = audio.restore_default_eq_profiles();
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_mic_gain(&mut self, percent: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no microphone control")?;
        let result = audio.set_mic_gain(percent);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_mic_mute(&mut self, muted: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no microphone control")?;
        let result = audio.set_mic_mute(muted);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_output_volume(&mut self, percent: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no playback control")?;
        let result = audio.set_output_volume(percent);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_output_mute(&mut self, muted: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no playback control")?;
        let result = audio.set_output_mute(muted);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn set_surround(&mut self, enabled: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no surround control")?;
        let result = audio.set_surround(enabled);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn refresh_audio_nodes(&mut self) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        let result = audio.refresh_audio_nodes();
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn select_audio_node(&mut self, kind: &str, node_name: &str) -> Result<(), String> {
        let kind = lxhub_audio::AudioNodeKind::from_str(kind)
            .ok_or_else(|| "audio node kind must be 'sink' or 'source'".to_string())?;
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        let result = audio.select_audio_node(kind, node_name);
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn reload_eq_graph(&mut self) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        let result = audio.reload_eq_graph();
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    pub fn refresh_audio(&mut self) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        let result = audio.refresh_audio_nodes();
        if let Some(device) = self.device.as_mut() {
            audio.probe_battery(device);
        }
        audio.apply_snapshot(&mut self.snapshot);
        result
    }

    /// Periodic audio maintenance: re-discovers PipeWire nodes, detects
    /// device disconnect/reconnect, keeps the EQ graph routed and moves new
    /// playback streams of the selected device through the equalizer.
    /// Returns `true` when the visible audio state changed.
    pub fn tick_audio(&mut self) -> bool {
        if self.audio.is_none() {
            return false;
        }
        let before = self.snapshot.clone();
        if let Some(audio) = self.audio.as_mut() {
            let _ = audio.refresh_audio_nodes();
            audio.apply_snapshot(&mut self.snapshot);
        }
        audio_changed(&before, &self.snapshot)
    }
}

fn audio_changed(before: &DeviceSnapshot, after: &DeviceSnapshot) -> bool {
    before.eq_active != after.eq_active
        || before.eq_enabled != after.eq_enabled
        || before.eq_gains != after.eq_gains
        || (before.eq_preamp_db - after.eq_preamp_db).abs() > 0.01
        || before.eq_auto_preamp != after.eq_auto_preamp
        || before.eq_profiles != after.eq_profiles
        || before.eq_active_profile_id != after.eq_active_profile_id
        || before.sidetone != after.sidetone
        || before.mic_gain != after.mic_gain
        || before.mic_muted != after.mic_muted
        || before.auto_sleep_minutes != after.auto_sleep_minutes
        || before.output_volume != after.output_volume
        || before.output_muted != after.output_muted
        || before.surround_enabled != after.surround_enabled
        || before.audio_sinks != after.audio_sinks
        || before.audio_sources != after.audio_sources
        || before.selected_sink != after.selected_sink
        || before.selected_source != after.selected_source
        || before.node_error != after.node_error
        || before.eq_error != after.eq_error
        || before.battery_text != after.battery_text
}

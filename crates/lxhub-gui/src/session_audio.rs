//! Audio mutating operations on a live session (equalizer, sidetone, mixer).
//! Split from `session_ops` to keep each module focused; all methods block and
//! run on the worker thread only.

use crate::session::Session;

impl Session {
    pub fn set_sidetone(&mut self, level: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        audio.set_sidetone(self.device.as_mut(), level)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_auto_sleep(&mut self, minutes: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no audio controls")?;
        audio.set_auto_sleep(self.device.as_mut(), minutes)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_eq_band(&mut self, band: u8, gain_db: i8) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.set_eq_band(band, gain_db)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn apply_eq_preset(&mut self, name: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.apply_preset(name)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn save_eq_profile(&mut self, name: &str, bands: &[i8]) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.save_eq_profile(name, bands)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn update_eq_profile(&mut self, id: &str, name: &str, bands: &[i8]) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.update_eq_profile(id, name, bands)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn delete_eq_profile(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.delete_eq_profile(id)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn apply_eq_profile(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.apply_eq_profile(id)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn reset_eq_profile(&mut self, id: &str) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.reset_eq_profile(id)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn restore_default_eq_profiles(&mut self) -> Result<(), String> {
        let audio = self.audio.as_mut().ok_or("this device has no equalizer")?;
        audio.restore_default_eq_profiles()?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_mic_gain(&mut self, percent: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no microphone control")?;
        audio.set_mic_gain(percent)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_mic_mute(&mut self, muted: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no microphone control")?;
        audio.set_mic_mute(muted)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_output_volume(&mut self, percent: u8) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no playback control")?;
        audio.set_output_volume(percent)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_output_mute(&mut self, muted: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no playback control")?;
        audio.set_output_mute(muted)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
    }

    pub fn set_surround(&mut self, enabled: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or("this device has no surround control")?;
        audio.set_surround(enabled)?;
        audio.apply_snapshot(&mut self.snapshot);
        Ok(())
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
}

//! Audio control state for the active session: HID++ sidetone/auto-sleep and
//! battery probes, equalizer curve state, and the `pactl` mixer fallback.
//!
//! Every method blocks and is only ever called on the worker thread.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use lxhub_audio::eq::EqState;
use lxhub_audio::hidpp::{self, AudioHidppProfile};
use lxhub_audio::mixer::{
    run_pactl, set_sink_mute_args, set_sink_volume_args, set_source_mute_args,
    set_source_volume_args,
};
use lxhub_audio::pipewire::{
    AudioNode, AudioNodeKind, DeviceIdentity, discover_audio_nodes_with, matching_nodes,
};
use lxhub_audio::profiles::EqProfileStore;
use lxhub_audio::{AudioError, PactlMixer};
use lxhub_core::{AudioCapabilities, EqPreset};
use lxhub_hidpp::{HidppDevice, HidrawTransport};

use crate::messages::DeviceSnapshot;

type CommandRunner = Box<dyn Fn(&[String]) -> Result<String, AudioError> + Send>;

struct FilterChainProcess {
    child: Child,
    log_path: PathBuf,
}

impl FilterChainProcess {
    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn log_tail(&self) -> String {
        std::fs::read_to_string(&self.log_path)
            .map(|text| {
                let mut lines: Vec<&str> = text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .collect();
                if lines.len() > 8 {
                    lines = lines.split_off(lines.len() - 8);
                }
                lines.join(" | ")
            })
            .unwrap_or_default()
    }
}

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
    pub output_volume: u8,
    pub output_muted: bool,
    pub surround_enabled: bool,
    pub sinks: Vec<AudioNode>,
    pub sources: Vec<AudioNode>,
    pub selected_sink: Option<String>,
    pub selected_source: Option<String>,
    pub node_error: Option<String>,
    pub eq_error: Option<String>,
    identity: Option<DeviceIdentity>,
    graph: Option<FilterChainProcess>,
    runner: Option<CommandRunner>,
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
            output_volume: 100,
            output_muted: false,
            surround_enabled: false,
            sinks: Vec::new(),
            sources: Vec::new(),
            selected_sink: None,
            selected_source: None,
            node_error: None,
            eq_error: None,
            identity: None,
            graph: None,
            runner: None,
        }
    }

    /// Associates this session with the exact Logitech device identity used to
    /// match PipeWire sinks and sources.
    pub fn set_identity(&mut self, identity: DeviceIdentity) {
        self.identity = Some(identity);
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
            if let Err(err) = self.sync_active_curve() {
                self.eq_error = Some(err);
            }
        }
    }

    /// Rediscovers PipeWire nodes and refreshes the matching sink/source lists.
    pub fn refresh_audio_nodes(&mut self) -> Result<(), String> {
        let Some(identity) = self.identity.clone() else {
            return Ok(());
        };
        let result = {
            let runner = self.runner.as_ref();
            discover_audio_nodes_with(|args| match runner {
                Some(run) => run(args),
                None => run_pactl(args),
            })
        };
        match result {
            Ok(nodes) => {
                self.apply_audio_nodes(&identity, &nodes);
                self.node_error = None;
                self.check_graph_health();
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                self.node_error = Some(message.clone());
                Err(message)
            }
        }
    }

    fn apply_audio_nodes(&mut self, identity: &DeviceIdentity, nodes: &[AudioNode]) {
        let previous_sink = self.selected_sink.clone();
        self.sinks = matching_nodes(nodes, identity, AudioNodeKind::Sink);
        self.sources = matching_nodes(nodes, identity, AudioNodeKind::Source);
        self.selected_sink = reconcile_selection(&self.sinks, self.selected_sink.take());
        self.selected_source = reconcile_selection(&self.sources, self.selected_source.take());
        self.bind_mixer();
        self.seed_mixer_state();
        if previous_sink.is_some() && previous_sink != self.selected_sink {
            self.stop_graph();
            if self.selected_sink.is_none() {
                self.eq_error =
                    Some("no matching PipeWire playback sink for this device".to_string());
            } else if self.eq.bands() > 0 {
                let _ = self.reload_eq_graph();
            }
        }
    }

    /// Binds the mixer to a discovered candidate of the requested direction.
    pub fn select_audio_node(
        &mut self,
        kind: AudioNodeKind,
        node_name: &str,
    ) -> Result<(), String> {
        let candidates = match kind {
            AudioNodeKind::Sink => &self.sinks,
            AudioNodeKind::Source => &self.sources,
        };
        if !candidates.iter().any(|node| node.name == node_name) {
            return Err(format!(
                "'{node_name}' is not a matching {} for this device",
                kind.as_str()
            ));
        }
        let previous_sink = self.selected_sink.clone();
        match kind {
            AudioNodeKind::Sink => self.selected_sink = Some(node_name.to_string()),
            AudioNodeKind::Source => self.selected_source = Some(node_name.to_string()),
        }
        self.bind_mixer();
        self.seed_mixer_state();
        if kind == AudioNodeKind::Sink && previous_sink.as_deref() != Some(node_name) {
            self.reload_eq_graph()?;
        }
        Ok(())
    }

    fn bind_mixer(&mut self) {
        self.mixer = PactlMixer::with_targets(
            self.selected_sink.clone().unwrap_or_default(),
            self.selected_source.clone().unwrap_or_default(),
        );
    }

    fn seed_mixer_state(&mut self) {
        if let Some(node) = self
            .selected_sink
            .as_deref()
            .and_then(|name| self.sinks.iter().find(|node| node.name == name))
        {
            if let Some(volume) = node.volume_percent {
                self.output_volume = volume;
            }
            if let Some(muted) = node.muted {
                self.output_muted = muted;
            }
        }
        if let Some(node) = self
            .selected_source
            .as_deref()
            .and_then(|name| self.sources.iter().find(|node| node.name == name))
        {
            if let Some(volume) = node.volume_percent {
                self.mic_gain = volume;
            }
            if let Some(muted) = node.muted {
                self.mic_muted = muted;
            }
        }
    }

    fn run_command(&self, args: &[String]) -> Result<String, AudioError> {
        match &self.runner {
            Some(run) => run(args),
            None => run_pactl(args),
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
        self.persist_eq()?;
        Ok(clamped)
    }

    /// Applies a built-in EQ preset and rewrites the filter-chain config.
    pub fn apply_preset(&mut self, name: &str) -> Result<(), String> {
        let preset = EqPreset::from_name(name)
            .ok_or_else(|| format!("unknown equalizer preset '{name}'"))?;
        let _ = self.profiles.set_active(preset.as_str());
        self.eq.apply_preset(preset);
        let result = self.persist_eq();
        self.persist_profiles();
        result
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
        self.sync_active_curve()?;
        self.persist_profiles();
        Ok(id)
    }

    /// Renames and/or updates the bands of an existing custom profile.
    pub fn update_eq_profile(&mut self, id: &str, name: &str, bands: &[i8]) -> Result<(), String> {
        self.require_eq()?;
        self.profiles
            .rename_or_update_profile(id, name, bands)
            .map_err(|err| err.to_string())?;
        self.capture_metadata(id);
        let result = if self.profiles.active_id() == id {
            self.sync_active_curve()
        } else {
            Ok(())
        };
        self.persist_profiles();
        result
    }

    /// Deletes a custom profile (built-ins are rejected by the store).
    pub fn delete_eq_profile(&mut self, id: &str) -> Result<(), String> {
        self.require_eq()?;
        let was_active = self.profiles.active_id() == id;
        self.profiles
            .delete_profile(id)
            .map_err(|err| err.to_string())?;
        let result = if was_active {
            self.sync_active_curve()
        } else {
            Ok(())
        };
        self.persist_profiles();
        result
    }

    /// Applies an existing profile (built-in or custom) by id.
    pub fn apply_eq_profile(&mut self, id: &str) -> Result<(), String> {
        self.require_eq()?;
        self.profiles
            .set_active(id)
            .map_err(|err| err.to_string())?;
        let result = self.sync_active_curve();
        self.persist_profiles();
        result
    }

    /// Resets a profile (built-in: factory curve; custom: flat 0 dB curve).
    pub fn reset_eq_profile(&mut self, id: &str) -> Result<(), String> {
        self.require_eq()?;
        self.profiles
            .reset_profile(id)
            .map_err(|err| err.to_string())?;
        let result = self.sync_active_curve();
        self.persist_profiles();
        result
    }

    /// Drops every custom profile and restores the factory presets.
    pub fn restore_default_eq_profiles(&mut self) -> Result<(), String> {
        self.require_eq()?;
        self.profiles.restore_defaults();
        let result = self.sync_active_curve();
        self.persist_profiles();
        result
    }

    /// Sets microphone gain through the selected capture source.
    pub fn set_mic_gain(&mut self, percent: u8) -> Result<(), String> {
        let percent = percent.min(100);
        let target = self
            .selected_source
            .clone()
            .ok_or_else(|| "no matching PipeWire capture source for this device".to_string())?;
        self.run_command(&set_source_volume_args(&target, percent))
            .map_err(|e| e.to_string())?;
        self.mic_gain = percent;
        Ok(())
    }

    /// Mutes or unmutes the microphone through the selected capture source.
    pub fn set_mic_mute(&mut self, muted: bool) -> Result<(), String> {
        let target = self
            .selected_source
            .clone()
            .ok_or_else(|| "no matching PipeWire capture source for this device".to_string())?;
        self.run_command(&set_source_mute_args(&target, muted))
            .map_err(|e| e.to_string())?;
        self.mic_muted = muted;
        Ok(())
    }

    /// Sets playback volume through the selected output sink.
    pub fn set_output_volume(&mut self, percent: u8) -> Result<(), String> {
        let percent = percent.min(100);
        let target = self
            .selected_sink
            .clone()
            .ok_or_else(|| "no matching PipeWire playback sink for this device".to_string())?;
        self.run_command(&set_sink_volume_args(&target, percent))
            .map_err(|e| e.to_string())?;
        self.output_volume = percent;
        Ok(())
    }

    /// Mutes or unmutes playback through the selected output sink.
    pub fn set_output_mute(&mut self, muted: bool) -> Result<(), String> {
        let target = self
            .selected_sink
            .clone()
            .ok_or_else(|| "no matching PipeWire playback sink for this device".to_string())?;
        self.run_command(&set_sink_mute_args(&target, muted))
            .map_err(|e| e.to_string())?;
        self.output_muted = muted;
        Ok(())
    }

    /// Enables or disables virtual surround when the device advertises it.
    pub fn set_surround(&mut self, enabled: bool) -> Result<(), String> {
        if !self.caps.has_surround {
            return Err("this device does not expose surround".to_string());
        }
        self.surround_enabled = enabled;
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
        snapshot.output_volume = self.output_volume;
        snapshot.output_muted = self.output_muted;
        snapshot.surround_enabled = self.surround_enabled;
        snapshot.audio_sinks = self.sinks.clone();
        snapshot.audio_sources = self.sources.clone();
        snapshot.selected_sink = self.selected_sink.clone().unwrap_or_default();
        snapshot.selected_source = self.selected_source.clone().unwrap_or_default();
        snapshot.node_error = self.node_error.clone().unwrap_or_default();
        snapshot.eq_error = self.eq_error.clone().unwrap_or_default();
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
    fn sync_active_curve(&mut self) -> Result<(), String> {
        let gains = self
            .profiles
            .active_profile()
            .map(|profile| profile.bands.clone())
            .unwrap_or_default();
        self.eq.apply_gains(&gains);
        self.persist_eq()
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
        self.config_dir.as_ref().map(|dir| {
            dir.join("profiles")
                .join(format!("{}.json", self.profile_key))
        })
    }

    fn persist_profiles(&self) {
        if let Some(path) = self.profile_path() {
            let _ = self.profiles.save_file(&path);
        }
    }

    /// Persists the equalizer curve and reloads its filter-chain graph when a
    /// config directory is available.
    fn persist_eq(&mut self) -> Result<(), String> {
        let result = self.try_persist_eq();
        match &result {
            Ok(()) => self.eq_error = None,
            Err(err) => self.eq_error = Some(err.clone()),
        }
        result
    }

    fn try_persist_eq(&mut self) -> Result<(), String> {
        let Some(dir) = self.config_dir.clone() else {
            return Ok(());
        };
        if self.identity.is_none() {
            self.eq
                .save_filter_chain(&dir)
                .map_err(|err| format!("failed to write eq-chain.conf: {err}"))?;
            return Ok(());
        }
        let Some(target) = self.selected_sink.clone() else {
            self.stop_graph();
            return Err("no matching PipeWire playback sink for this device".to_string());
        };
        let path = self
            .eq
            .save_filter_chain_for_sink(&dir, "lxhub_eq_sink", &target)
            .map_err(|err| format!("failed to write eq-chain.conf: {err}"))?;
        self.reload_graph(&path)
    }

    /// Rewrites the current EQ graph and restarts its PipeWire process.
    pub fn reload_eq_graph(&mut self) -> Result<(), String> {
        self.persist_eq()
    }

    fn reload_graph(&mut self, path: &Path) -> Result<(), String> {
        self.stop_graph();
        let log_path = path.with_file_name("eq-chain.log");
        let log = File::create(&log_path)
            .map_err(|err| format!("failed to create {}: {err}", log_path.display()))?;
        let child = Command::new("pipewire")
            .arg("-c")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .spawn()
            .map_err(|err| format!("failed to start PipeWire filter-chain: {err}"))?;
        let mut process = FilterChainProcess { child, log_path };
        std::thread::sleep(Duration::from_millis(80));
        match process.child.try_wait() {
            Ok(Some(status)) => {
                let tail = process.log_tail();
                let log_note = if tail.is_empty() {
                    String::new()
                } else {
                    format!(": {tail}")
                };
                Err(format!(
                    "PipeWire filter-chain exited during startup ({status}){log_note}"
                ))
            }
            Ok(None) => {
                self.graph = Some(process);
                Ok(())
            }
            Err(err) => {
                process.stop();
                Err(format!("failed to check PipeWire filter-chain: {err}"))
            }
        }
    }

    fn stop_graph(&mut self) {
        if let Some(process) = self.graph.take() {
            process.stop();
        }
    }

    fn check_graph_health(&mut self) {
        let exited = match self.graph.as_mut() {
            Some(process) => match process.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = process.log_tail();
                    let suffix = if tail.is_empty() {
                        String::new()
                    } else {
                        format!(": {tail}")
                    };
                    Some(format!("PipeWire filter-chain stopped ({status}){suffix}"))
                }
                Ok(None) => None,
                Err(err) => Some(format!("failed to check PipeWire filter-chain: {err}")),
            },
            None => None,
        };
        if let Some(message) = exited {
            self.graph = None;
            self.eq_error = Some(message);
        }
    }
}

impl Drop for AudioControl {
    fn drop(&mut self) {
        self.stop_graph();
    }
}

fn reconcile_selection(candidates: &[AudioNode], current: Option<String>) -> Option<String> {
    if let Some(name) = current
        && candidates.iter().any(|node| node.name == name)
    {
        return Some(name);
    }
    if candidates.len() == 1 {
        candidates.first().map(|node| node.name.clone())
    } else {
        None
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
    if let Ok(dir) = std::env::var("LXHUB_CONFIG_DIR")
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("lx-hub"));
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".config").join("lx-hub"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use lxhub_audio::pipewire::parse_nodes_json;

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

        control
            .save_eq_profile("Another", &[1, 1, 1, 1, 1])
            .unwrap();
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

    fn identity() -> DeviceIdentity {
        DeviceIdentity::new(Some(0x046d), Some(0x0aaa), vec!["G PRO X Headset".into()])
    }

    fn nodes(sinks: &str, sources: &str) -> Vec<AudioNode> {
        let mut all = parse_nodes_json(sinks, AudioNodeKind::Sink).unwrap();
        all.extend(parse_nodes_json(sources, AudioNodeKind::Source).unwrap());
        all
    }

    fn bind_nodes(control: &mut AudioControl, sinks: &str, sources: &str) {
        let identity = identity();
        control.set_identity(identity.clone());
        control.apply_audio_nodes(&identity, &nodes(sinks, sources));
    }

    fn single_sink() -> &'static str {
        r#"[{"name":"sink0","description":"G PRO X Sink","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}}]"#
    }

    fn single_source() -> &'static str {
        r#"[{"name":"source0","description":"G PRO X Mic","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}}]"#
    }

    fn recording_runner(
        calls: Arc<Mutex<Vec<Vec<String>>>>,
        result: Result<String, AudioError>,
    ) -> CommandRunner {
        Box::new(move |args| {
            calls.lock().unwrap().push(args.to_vec());
            result.clone()
        })
    }

    #[test]
    fn ambiguous_nodes_require_explicit_selection_and_reject_unknown() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = None;
        let identity = identity();
        control.set_identity(identity.clone());
        let mut all = nodes(
            r#"[
              {"name":"sink-a","description":"G PRO X A","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}},
              {"name":"sink-b","description":"G PRO X B","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}}
            ]"#,
            single_source(),
        );
        control.apply_audio_nodes(&identity, &all);
        assert_eq!(control.sinks.len(), 2);
        assert!(control.selected_sink.is_none());
        assert_eq!(control.selected_source.as_deref(), Some("source0"));

        assert!(
            control
                .select_audio_node(AudioNodeKind::Sink, "unrelated")
                .is_err()
        );
        assert!(control.selected_sink.is_none());
        control
            .select_audio_node(AudioNodeKind::Sink, "sink-b")
            .unwrap();
        assert_eq!(control.selected_sink.as_deref(), Some("sink-b"));

        all.retain(|node| node.name != "sink-a");
        control.apply_audio_nodes(&identity, &all);
        assert_eq!(control.selected_sink.as_deref(), Some("sink-b"));
    }

    #[test]
    fn output_and_mic_mixer_use_selected_targets_and_clamp() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        bind_nodes(&mut control, single_sink(), single_source());
        let calls = Arc::new(Mutex::new(Vec::new()));
        control.runner = Some(recording_runner(calls.clone(), Ok(String::new())));

        control.set_output_volume(150).unwrap();
        assert_eq!(control.output_volume, 100);
        control.set_output_mute(true).unwrap();
        assert!(control.output_muted);
        control.set_mic_gain(35).unwrap();
        control.set_mic_mute(true).unwrap();

        let calls = calls.lock().unwrap();
        assert_eq!(calls[0], vec!["set-sink-volume", "sink0", "100%"]);
        assert_eq!(calls[1], vec!["set-sink-mute", "sink0", "1"]);
        assert_eq!(calls[2], vec!["set-source-volume", "source0", "35%"]);
        assert_eq!(calls[3], vec!["set-source-mute", "source0", "1"]);
    }

    #[test]
    fn mixer_operations_without_targets_or_with_runner_errors_do_not_mutate_state() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        let calls = Arc::new(Mutex::new(Vec::new()));
        control.runner = Some(recording_runner(calls.clone(), Ok(String::new())));
        assert!(control.set_output_volume(50).is_err());
        assert!(control.set_output_mute(true).is_err());
        assert!(control.set_mic_gain(20).is_err());
        assert!(control.set_mic_mute(true).is_err());
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(control.output_volume, 100);
        assert!(!control.output_muted);
        assert_eq!(control.mic_gain, 100);
        assert!(!control.mic_muted);

        bind_nodes(&mut control, single_sink(), single_source());
        control.runner = Some(recording_runner(
            calls,
            Err(AudioError::Mixer("pactl failed".into())),
        ));
        let err = control.set_output_volume(40).unwrap_err();
        assert!(err.contains("pactl failed"), "{err}");
        assert_eq!(control.output_volume, 100);
        let err = control.set_mic_mute(true).unwrap_err();
        assert!(err.contains("pactl failed"), "{err}");
        assert!(!control.mic_muted);
    }

    #[test]
    fn surround_is_capability_gated() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        let err = control.set_surround(true).unwrap_err();
        assert!(err.contains("does not expose surround"), "{err}");
        assert!(!control.surround_enabled);

        let mut surround_caps = caps();
        surround_caps.has_surround = true;
        let mut control = AudioControl::new(0x0aaa, surround_caps, true);
        control.set_surround(true).unwrap();
        assert!(control.surround_enabled);
        let mut snapshot = DeviceSnapshot::default();
        control.apply_snapshot(&mut snapshot);
        assert!(snapshot.surround_enabled);
    }

    #[test]
    fn eq_chain_failures_are_surfaced_in_state() {
        let dir = temp_config("eq-target-missing");
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = Some(dir.clone());
        control.set_identity(identity());
        let err = control.set_eq_band(0, 6).unwrap_err();
        assert!(err.contains("no matching PipeWire playback sink"), "{err}");
        assert!(
            control
                .eq_error
                .as_deref()
                .unwrap_or_default()
                .contains("no matching")
        );
        assert!(!dir.join("eq-chain.conf").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_snapshot_exposes_routing_playback_and_errors() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        bind_nodes(&mut control, single_sink(), single_source());
        control.output_volume = 55;
        control.output_muted = true;
        control.node_error = Some("discovery failed".into());
        control.eq_error = Some("load failed".into());
        let mut snapshot = DeviceSnapshot::default();
        control.apply_snapshot(&mut snapshot);
        assert_eq!(snapshot.selected_sink, "sink0");
        assert_eq!(snapshot.selected_source, "source0");
        assert_eq!(snapshot.audio_sinks.len(), 1);
        assert_eq!(snapshot.audio_sources.len(), 1);
        assert_eq!(snapshot.output_volume, 55);
        assert!(snapshot.output_muted);
        assert_eq!(snapshot.node_error, "discovery failed");
        assert_eq!(snapshot.eq_error, "load failed");
    }
}

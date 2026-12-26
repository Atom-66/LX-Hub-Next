//! Audio control state for the active session: HID++ sidetone/auto-sleep and
//! battery probes, equalizer curve state, the PipeWire filter-chain runtime
//! (loaded live into the running PipeWire daemon through `pw-cli`) and the
//! `pactl` mixer fallback.
//!
//! Every method blocks and is only ever called on the worker thread.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lxhub_audio::eq::{
    EQ_SINK_DESCRIPTION, EqState, eq_node_names, sanitize_node_key as eq_key,
};
use lxhub_audio::hidpp::{self, AudioHidppProfile};
use lxhub_audio::mixer::{
    run_pactl, set_sink_mute_args, set_sink_volume_args, set_source_mute_args,
    set_source_volume_args,
};
use lxhub_audio::pipewire::{
    AudioNode, AudioNodeKind, DeviceIdentity, discover_audio_nodes_with, matching_nodes,
};
use lxhub_audio::profiles::EqProfileStore;
use lxhub_audio::runtime::{
    default_sink_args, move_sink_input_args, output_tail, parse_default_sink_output,
    pactl_sink_index, pw_dump_has_link, pw_dump_node_id, pw_link_args, set_props_args,
    sink_inputs_to_reroute,
};
use lxhub_audio::{AudioError, PactlMixer};
use lxhub_core::{AudioCapabilities, EqPreset};
use lxhub_hidpp::{HidppDevice, HidrawTransport};
use serde::{Deserialize, Serialize};

use crate::messages::DeviceSnapshot;

type CommandRunner = Box<dyn Fn(&[String]) -> Result<String, AudioError> + Send>;

const PW_HELPER_START_TIMEOUT: Duration = Duration::from_secs(3);
const PW_LINK_TIMEOUT: Duration = Duration::from_millis(1500);
const GRAPH_RETRY_BACKOFF: Duration = Duration::from_secs(5);

/// Long-lived `pw-cli` helper that loads one filter-chain module into the
/// running PipeWire session and keeps it alive until the stdin pipe closes.
struct PwCliHelper {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    output: Arc<Mutex<String>>,
}

impl PwCliHelper {
    fn spawn(log_path: Option<&Path>) -> Result<Self, String> {
        let mut command = Command::new("pw-cli");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| {
                // Kill the helper if the GUI process dies unexpectedly so no
                // orphan virtual sink can survive an app crash/restart.
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        if let Some(path) = log_path
            && let Some(parent) = path.parent()
        {
            let _ = fs::create_dir_all(parent);
        }
        if let Some(path) = log_path {
            let _ = fs::write(path, b"");
        }
        let mut child = command.spawn().map_err(|err| {
            format!(
                "failed to start PipeWire CLI (pw-cli): {err}; install the PipeWire utilities (pipewire / pipewire-bin)"
            )
        })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let output = Arc::new(Mutex::new(String::new()));
        let readers: Vec<Box<dyn Read + Send>> = [
            stdout.map(|s| Box::new(s) as Box<dyn Read + Send>),
            stderr.map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .collect();
        for reader in readers {
            let buffer = output.clone();
            let log = log_path.map(Path::to_path_buf);
            let _ = thread::Builder::new()
                .name("lxhub-pw-cli".into())
                .spawn(move || drain_pw_cli_output(reader, buffer, log));
        }
        Ok(Self {
            child,
            stdin,
            output,
        })
    }

    fn send(&mut self, line: &str) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("pw-cli stdin is closed".to_string());
        };
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.flush())
            .map_err(|err| format!("failed to send command to pw-cli: {err}"))
    }

    fn output_tail(&self, max_lines: usize) -> String {
        self.output
            .lock()
            .map(|buffer| output_tail(&buffer, max_lines))
            .unwrap_or_default()
    }

    fn terminate(&mut self) {
        self.stdin.take();
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

impl Drop for PwCliHelper {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn drain_pw_cli_output<R: Read>(
    reader: R,
    buffer: Arc<Mutex<String>>,
    log_path: Option<PathBuf>,
) {
    use std::io::BufRead;
    let mut log_file = log_path.as_ref().and_then(|path| {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    let lines = std::io::BufReader::new(reader);
    for line in lines.lines().map_while(Result::ok) {
        if let Ok(mut buffer) = buffer.lock()
            && buffer.len() < 64 * 1024
        {
            buffer.push_str(&line);
            buffer.push('\n');
        }
        if let Some(file) = log_file.as_mut() {
            let _ = writeln!(file, "{line}");
        }
    }
}

fn run_external(binary: &str, args: &[String]) -> Result<String, String> {
    let output = Command::new(binary)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("failed to run {binary}: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        let tail = output_tail(&detail, 4);
        Err(if tail.is_empty() {
            format!("{binary} exited with {}", output.status)
        } else {
            format!("{binary} exited with {}: {tail}", output.status)
        })
    }
}

fn json_list_args(kind: &str) -> Vec<String> {
    vec![
        "--format=json".to_string(),
        "list".to_string(),
        kind.to_string(),
    ]
}

const EQ_STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredEqState {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    gains: Vec<i8>,
    #[serde(default = "default_auto_preamp")]
    auto_preamp: bool,
    #[serde(default)]
    preamp_db: f32,
    #[serde(default = "default_eq_enabled")]
    enabled: bool,
}

fn default_auto_preamp() -> bool {
    true
}

fn default_eq_enabled() -> bool {
    true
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
    default_sink: Option<String>,
    eq_enabled: bool,
    pub node_error: Option<String>,
    pub eq_error: Option<String>,
    model_id: String,
    identity: Option<DeviceIdentity>,
    graph_helper: Option<PwCliHelper>,
    graph_node_id: Option<u32>,
    graph_sink_name: String,
    graph_out_name: String,
    graph_target: Option<String>,
    graph_link_ok: bool,
    graph_key: String,
    graph_retry_after: Option<Instant>,
    runner: Option<CommandRunner>,
}

impl AudioControl {
    /// Builds audio state for `pid`, sized from the descriptor's capabilities.
    /// Does not touch the filesystem; [`AudioControl::load_profiles`] loads
    /// persisted custom profiles when a session is opened.
    pub fn new(pid: u16, caps: AudioCapabilities, has_battery: bool) -> Self {
        let bands = caps.eq_band_count() as u8;
        let graph_key = format!("{pid:04x}");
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
            default_sink: None,
            eq_enabled: true,
            node_error: None,
            eq_error: None,
            model_id: String::new(),
            identity: None,
            graph_helper: None,
            graph_node_id: None,
            graph_sink_name: String::new(),
            graph_out_name: String::new(),
            graph_target: None,
            graph_link_ok: false,
            graph_key,
            graph_retry_after: None,
            runner: None,
        }
    }

    /// Associates this session with the exact Logitech device identity used to
    /// match PipeWire sinks and sources.
    pub fn set_identity(&mut self, identity: DeviceIdentity) {
        self.identity = Some(identity);
    }

    /// Loads persisted custom EQ profiles for this device and applies the
    /// active profile's curve. A missing file keeps factory defaults; an
    /// invalid file is reported without crashing the session.
    pub fn load_profiles(&mut self, model_id: &str) {
        if !self.caps.supports_eq() {
            return;
        }
        if !model_id.trim().is_empty() {
            self.profile_key = sanitize_key(&format!("{model_id}-audio-eq"));
            self.graph_key = eq_key(&format!("{model_id}-{:04x}", self.pid));
        }
        self.model_id = model_id.to_string();
        let Some(path) = self.profile_path() else {
            return;
        };
        match EqProfileStore::load_file(&path, self.eq.bands()) {
            Ok(store) => {
                self.profiles = store;
                let restored = match self.load_eq_state() {
                    Ok(restored) => restored,
                    Err(err) => {
                        self.eq_error = Some(err);
                        false
                    }
                };
                let result = if restored {
                    self.persist_eq()
                } else {
                    self.sync_active_curve()
                };
                if let Err(err) = result {
                    self.eq_error = Some(err);
                }
            }
            Err(err) => {
                self.eq_error = Some(format!("failed to load equalizer profiles: {err}"));
            }
        }
    }

    /// Whether this control was loaded for the given descriptor model id.
    pub(crate) fn matches_model(&self, model_id: &str) -> bool {
        self.model_id == model_id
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
                let default_sink = self.query_default_sink();
                self.apply_audio_nodes_with_default(&identity, &nodes, default_sink);
                self.node_error = None;
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                self.node_error = Some(message.clone());
                Err(message)
            }
        }
    }

    fn query_default_sink(&self) -> Option<String> {
        let output = self.run_command(&default_sink_args()).ok()?;
        parse_default_sink_output(&output)
    }

    fn target_is_system_default(&self, target: &str) -> bool {
        self.default_sink.as_deref() == Some(target)
    }

    #[cfg(test)]
    fn apply_audio_nodes(&mut self, identity: &DeviceIdentity, nodes: &[AudioNode]) {
        let default_sink = self.query_default_sink();
        self.apply_audio_nodes_with_default(identity, nodes, default_sink);
    }

    fn apply_audio_nodes_with_default(
        &mut self,
        identity: &DeviceIdentity,
        nodes: &[AudioNode],
        default_sink: Option<String>,
    ) {
        self.default_sink = default_sink;
        let previous_sink = self.selected_sink.clone();
        self.sinks = matching_nodes(nodes, identity, AudioNodeKind::Sink);
        self.sources = matching_nodes(nodes, identity, AudioNodeKind::Source);
        self.selected_sink = reconcile_selection(&self.sinks, self.selected_sink.take());
        self.selected_source = reconcile_selection(&self.sources, self.selected_source.take());
        self.bind_mixer();
        self.seed_mixer_state();
        if self.config_dir.is_none() || !self.caps.supports_eq() {
            return;
        }
        let sink_changed = previous_sink != self.selected_sink;
        if !self.eq_enabled || self.eq.is_bypassed() {
            if self.graph_active() || self.graph_helper.is_some() {
                self.stop_graph();
            }
            self.eq_error = None;
            return;
        }
        if self.selected_sink.is_none() {
            if self.graph_active() || self.graph_helper.is_some() {
                self.stop_graph();
            }
            self.eq_error =
                Some("no matching PipeWire playback sink for this device".to_string());
            return;
        }
        let target = self
            .selected_sink
            .clone()
            .expect("selected sink checked above");
        // Never hijack playback when the user switched the system default
        // output to another device (for example speakers or a second headset).
        if !self.target_is_system_default(&target) {
            if self.graph_active()
                || self.graph_helper.is_some()
                || !self.graph_sink_name.is_empty()
            {
                self.stop_graph();
            }
            self.eq_error = None;
            return;
        }
        let health_changed = self.refresh_graph_health();
        if health_changed {
            self.graph_retry_after = None;
        }
        let target_matches = self.graph_target == self.selected_sink;
        if sink_changed || health_changed || !self.graph_active() || !target_matches {
            let cooling_down = self
                .graph_retry_after
                .is_some_and(|deadline| Instant::now() < deadline);
            if cooling_down && !sink_changed && !health_changed {
                return;
            }
            if let Err(err) = self.sync_eq_graph(false) {
                self.eq_error = Some(err);
            }
        } else {
            self.reconcile_routing_best_effort();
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
            self.persist_eq()?;
        }
        Ok(())
    }

    /// Whether the live filter-chain graph is loaded and linked to a sink.
    pub fn eq_active(&self) -> bool {
        self.graph_active() && self.graph_link_ok
    }

    /// Test hook: simulate a loaded, linked filter-chain without PipeWire.
    #[cfg(test)]
    pub(crate) fn mark_graph_active_for_test(&mut self, node_id: u32) {
        self.graph_node_id = Some(node_id);
        self.graph_sink_name = "lxhub_eq_sink_test".to_string();
        self.graph_out_name = "lxhub_eq_out_test".to_string();
        self.graph_target = Some("sink0".to_string());
        self.graph_link_ok = true;
        self.runner = Some(Box::new(|_| {
            Err(AudioError::Mixer("test runner disabled".into()))
        }));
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

    /// Enables or disables the equalizer. Disabling tears down the virtual
    /// sink (terminating its `pw-cli` helper) and moves affected streams back
    /// to the current system default output.
    pub fn set_eq_enabled(&mut self, enabled: bool) -> Result<(), String> {
        self.require_eq()?;
        self.eq_enabled = enabled;
        if enabled {
            self.graph_retry_after = None;
        }
        let result = self.persist_eq();
        self.persist_profiles();
        result
    }

    /// Updates equalizer preamp mode (auto headroom vs. manual gain in dB)
    /// and keeps the live PipeWire filter-chain in sync.
    pub fn set_eq_preamp(&mut self, preamp_db: f32, auto_preamp: bool) -> Result<(), String> {
        self.require_eq()?;
        self.eq.set_auto_preamp(auto_preamp);
        if !auto_preamp {
            self.eq.set_preamp_db(preamp_db);
        }
        self.persist_eq()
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
        snapshot.eq_active = self.eq_active();
        snapshot.eq_enabled = self.eq_enabled;
        snapshot.eq_gains = self.eq.gains().to_vec();
        snapshot.eq_preamp_db = self.eq.effective_preamp_db();
        snapshot.eq_auto_preamp = self.eq.auto_preamp();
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

    /// Captured mixer/headset metadata of the active custom profile.
    pub fn active_profile_metadata(&self) -> (Option<u8>, Option<u8>, Option<u8>) {
        match self.profiles.active_profile() {
            Some(profile) => (profile.sidetone, profile.mic_gain, profile.auto_sleep),
            None => (None, None, None),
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

    /// Persists the equalizer curve (diagnostic snapshot under the app config
    /// directory) and keeps the live PipeWire graph in sync.
    fn persist_eq(&mut self) -> Result<(), String> {
        let result = self.save_eq_state().and_then(|()| self.try_persist_eq());
        match &result {
            Ok(()) => self.eq_error = None,
            Err(err) => self.eq_error = Some(err.clone()),
        }
        result
    }

    fn eq_state_path(&self) -> Option<PathBuf> {
        self.config_dir.as_ref().map(|dir| {
            dir.join("profiles")
                .join(format!("{}-state.json", self.profile_key))
        })
    }

    /// Persists the live EQ curve and preamp mode independently from the
    /// selected profile so restarts restore the exact active settings.
    fn save_eq_state(&self) -> Result<(), String> {
        let Some(path) = self.eq_state_path() else {
            return Ok(());
        };
        if self.eq.bands() == 0 {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create equalizer state directory: {err}"))?;
        }
        let stored = StoredEqState {
            version: EQ_STATE_VERSION,
            gains: self.eq.gains().to_vec(),
            auto_preamp: self.eq.auto_preamp(),
            preamp_db: self.eq.manual_preamp_db(),
            enabled: self.eq_enabled,
        };
        let json = serde_json::to_string_pretty(&stored)
            .map_err(|err| format!("failed to encode equalizer state: {err}"))?;
        fs::write(&path, json)
            .map_err(|err| format!("failed to write equalizer state: {err}"))?;
        Ok(())
    }

    /// Restores persisted live EQ state. Returns `false` when no usable state
    /// file exists so callers can fall back to the active profile curve.
    fn load_eq_state(&mut self) -> Result<bool, String> {
        let Some(path) = self.eq_state_path() else {
            return Ok(false);
        };
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(format!("failed to read equalizer state: {err}")),
        };
        let stored: StoredEqState = serde_json::from_str(&text)
            .map_err(|err| format!("invalid equalizer state file: {err}"))?;
        self.eq.apply_gains(&stored.gains);
        self.eq.set_auto_preamp(stored.auto_preamp);
        self.eq.set_preamp_db(stored.preamp_db);
        self.eq_enabled = stored.enabled;
        Ok(true)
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
        let (sink, out) = eq_node_names(&self.graph_key);
        if !self.eq_enabled || self.eq.is_bypassed() {
            self.stop_graph();
            let target = self.selected_sink.clone().unwrap_or_default();
            self.eq
                .save_filter_chain_for_sink(&dir, &sink, &out, &target)
                .map_err(|err| format!("failed to write eq-chain.conf: {err}"))?;
            return Ok(());
        }
        let Some(target) = self.selected_sink.clone() else {
            self.stop_graph();
            return Err("no matching PipeWire playback sink for this device".to_string());
        };
        self.eq
            .save_filter_chain_for_sink(&dir, &sink, &out, &target)
            .map_err(|err| format!("failed to write eq-chain.conf: {err}"))?;
        self.sync_eq_graph(false)
    }

    /// Re-applies the current EQ: restarts the PipeWire graph when active and
    /// returns an error when the device has no matching sink.
    pub fn reload_eq_graph(&mut self) -> Result<(), String> {
        let result = if !self.eq_enabled
            || self.eq.is_bypassed()
            || self.config_dir.is_none()
            || self.identity.is_none()
        {
            self.try_persist_eq()
        } else {
            self.graph_retry_after = None;
            self.stop_graph();
            self.try_persist_eq()
        };
        match &result {
            Ok(()) => self.eq_error = None,
            Err(err) => self.eq_error = Some(err.clone()),
        }
        result
    }

    fn graph_active(&self) -> bool {
        self.graph_node_id.is_some()
    }

    fn pw_dump(&self) -> Result<String, String> {
        run_external("pw-dump", &[])
    }

    fn refresh_graph_health(&mut self) -> bool {
        let exited = if let Some(helper) = self.graph_helper.as_mut() {
            match helper.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = helper.output_tail(6);
                    Some((status.to_string(), tail))
                }
                Ok(None) => None,
                Err(err) => Some(("error".to_string(), err.to_string())),
            }
        } else {
            None
        };
        let Some((status, tail)) = exited else {
            return false;
        };
        self.graph_helper = None;
        self.graph_node_id = None;
        self.graph_sink_name.clear();
        self.graph_out_name.clear();
        self.graph_target = None;
        self.graph_link_ok = false;
        let suffix = if tail.is_empty() {
            String::new()
        } else {
            format!(": {tail}")
        };
        self.eq_error = Some(format!("PipeWire filter-chain stopped ({status}){suffix}"));
        true
    }

    fn sync_eq_graph(&mut self, restart: bool) -> Result<(), String> {
        if self.config_dir.is_none() || self.identity.is_none() || !self.caps.supports_eq() {
            return Ok(());
        }
        if !self.eq_enabled || self.eq.is_bypassed() {
            if self.graph_active() || self.graph_helper.is_some() {
                self.stop_graph();
            }
            self.eq_error = None;
            return Ok(());
        }
        let Some(target) = self.selected_sink.clone() else {
            if self.graph_active() || self.graph_helper.is_some() {
                self.stop_graph();
            }
            let err = "no matching PipeWire playback sink for this device".to_string();
            self.eq_error = Some(err.clone());
            return Err(err);
        };
        if !self.target_is_system_default(&target) {
            if self.graph_active()
                || self.graph_helper.is_some()
                || !self.graph_sink_name.is_empty()
            {
                self.stop_graph();
            }
            self.eq_error = None;
            return Ok(());
        }
        let (sink, out) = eq_node_names(&self.graph_key);
        if restart {
            self.stop_graph();
        } else {
            self.refresh_graph_health();
            if self
                .graph_retry_after
                .is_some_and(|deadline| Instant::now() < deadline)
            {
                let err = self
                    .eq_error
                    .clone()
                    .unwrap_or_else(|| "equalizer graph unavailable".to_string());
                return Err(err);
            }
        }
        if self.graph_active()
            && self.graph_target.as_deref() == Some(target.as_str())
            && self.graph_sink_name == sink
            && self.graph_out_name == out
        {
            if !self.graph_link_ok {
                self.ensure_link(&sink, &out, &target)?;
                self.graph_link_ok = true;
            }
            if let Err(err) = self.update_live_gains() {
                self.graph_retry_after = Some(Instant::now() + GRAPH_RETRY_BACKOFF);
                self.eq_error = Some(err.clone());
                return Err(err);
            }
            self.reconcile_routing_best_effort();
            self.graph_retry_after = None;
            self.eq_error = None;
            return Ok(());
        }
        if self.graph_active() || self.graph_helper.is_some() {
            self.stop_graph();
        }
        match self.start_graph(&sink, &out, &target) {
            Ok(()) => {
                self.graph_retry_after = None;
                self.eq_error = None;
                self.reconcile_routing_best_effort();
                Ok(())
            }
            Err(err) => {
                self.stop_graph();
                self.graph_retry_after = Some(Instant::now() + GRAPH_RETRY_BACKOFF);
                self.eq_error = Some(err.clone());
                Err(err)
            }
        }
    }

    fn start_graph(&mut self, sink: &str, out: &str, target: &str) -> Result<(), String> {
        // Never create a second virtual sink for the same device: a leftover
        // sink is either still being torn down or belongs to another instance.
        if let Ok(dump) = self.pw_dump()
            && pw_dump_node_id(&dump, sink).is_some()
        {
            let deadline = Instant::now() + Duration::from_millis(600);
            loop {
                thread::sleep(Duration::from_millis(60));
                let still_present = self
                    .pw_dump()
                    .ok()
                    .and_then(|dump| pw_dump_node_id(&dump, sink))
                    .is_some();
                if !still_present {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "PipeWire sink '{sink}' already exists; refusing to create a duplicate equalizer sink (close any other LX-Hub-Next instance)"
                    ));
                }
            }
        }
        let log_path = self.config_dir.as_ref().map(|dir| dir.join("eq-chain.log"));
        let mut helper = PwCliHelper::spawn(log_path.as_deref())?;
        let args = self
            .eq
            .filter_chain_module_args(sink, out, target, EQ_SINK_DESCRIPTION);
        helper.send(&format!(
            "load-module libpipewire-module-filter-chain {args}\n"
        ))?;
        let deadline = Instant::now() + PW_HELPER_START_TIMEOUT;
        let mut node_id = None;
        let mut out_seen = false;
        loop {
            match helper.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = helper.output_tail(8);
                    let note = if tail.is_empty() {
                        String::new()
                    } else {
                        format!(": {tail}")
                    };
                    return Err(format!(
                        "PipeWire filter-chain helper exited during startup ({status}){note}"
                    ));
                }
                Ok(None) => {}
                Err(err) => {
                    return Err(format!(
                        "failed to check PipeWire filter-chain helper: {err}"
                    ));
                }
            }
            if let Ok(dump) = self.pw_dump() {
                if node_id.is_none() {
                    node_id = pw_dump_node_id(&dump, sink);
                }
                out_seen = pw_dump_node_id(&dump, out).is_some();
                if node_id.is_some() && out_seen {
                    break;
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(80));
        }
        let Some(node_id) = node_id else {
            let tail = helper.output_tail(8);
            let note = if tail.is_empty() {
                String::new()
            } else {
                format!(": {tail}")
            };
            return Err(format!(
                "PipeWire filter-chain did not expose virtual sink '{sink}'{note}"
            ));
        };
        if !out_seen {
            let tail = helper.output_tail(8);
            let note = if tail.is_empty() {
                String::new()
            } else {
                format!(": {tail}")
            };
            return Err(format!(
                "PipeWire filter-chain did not expose playback node '{out}'{note}"
            ));
        }
        self.ensure_link(sink, out, target)?;
        self.graph_helper = Some(helper);
        self.graph_node_id = Some(node_id);
        self.graph_sink_name = sink.to_string();
        self.graph_out_name = out.to_string();
        self.graph_target = Some(target.to_string());
        self.graph_link_ok = true;
        Ok(())
    }

    fn ensure_link(&mut self, _sink: &str, out: &str, target: &str) -> Result<(), String> {
        // WirePlumber normally links the passive playback stream to
        // `node.target` automatically; give it a moment, then link explicitly.
        let deadline = Instant::now() + PW_LINK_TIMEOUT;
        loop {
            if let Ok(dump) = self.pw_dump()
                && pw_dump_has_link(&dump, out, target)
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let mut last_error = String::new();
        for (channel, target_channel) in [("FL", "playback_FL"), ("FR", "playback_FR")] {
            if let Err(err) = run_external(
                "pw-link",
                &pw_link_args(out, channel, target, target_channel),
            ) {
                last_error = err;
            }
        }
        let deadline = Instant::now() + Duration::from_millis(700);
        loop {
            if let Ok(dump) = self.pw_dump()
                && pw_dump_has_link(&dump, out, target)
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(80));
        }
        let detail = if last_error.is_empty() {
            String::new()
        } else {
            format!(": {last_error}")
        };
        Err(format!(
            "equalizer output '{out}' is not linked to playback sink '{target}'{detail}"
        ))
    }

    fn update_live_gains(&mut self) -> Result<(), String> {
        let Some(node_id) = self.graph_node_id else {
            return Err("equalizer graph is not loaded".to_string());
        };
        let args = set_props_args(node_id, &self.eq.gain_props_json());
        run_external("pw-cli", &args)
            .map(|_| ())
            .map_err(|err| format!("failed to update equalizer gains live: {err}"))
    }

    fn stop_graph_destination(&self) -> Option<String> {
        self.query_default_sink()
            .or_else(|| self.default_sink.clone())
            .or_else(|| self.graph_target.clone())
            .filter(|sink| !sink.is_empty())
    }

    fn stop_graph(&mut self) {
        let from_sink = self.graph_sink_name.clone();
        let old_target = self.graph_target.clone();
        if let Some(destination) = self.stop_graph_destination() {
            if !from_sink.is_empty() && from_sink != destination {
                self.move_streams_between(&from_sink, &destination);
            }
            if let Some(target) = old_target.as_deref()
                && !target.is_empty()
                && target != destination
                && target != from_sink
            {
                self.move_streams_between(target, &destination);
            }
        }
        self.graph_helper = None;
        self.graph_node_id = None;
        self.graph_sink_name.clear();
        self.graph_out_name.clear();
        self.graph_target = None;
        self.graph_link_ok = false;
    }

    fn reconcile_routing_best_effort(&mut self) {
        if !self.eq_active() || !self.eq_enabled {
            return;
        }
        let Some(target) = self.graph_target.clone() else {
            return;
        };
        if !self.target_is_system_default(&target) {
            return;
        }
        let sink = self.graph_sink_name.clone();
        if target == sink {
            return;
        }
        // The sink list was just refreshed for this tick, so its pactl index
        // is already known; only `list sink-inputs` needs a fresh query.
        let from_index = self
            .sinks
            .iter()
            .find(|node| node.name == target)
            .and_then(|node| node.index);
        self.move_streams_from(&target, from_index, &sink);
    }

    fn move_streams_between(&mut self, from_sink: &str, to_sink: &str) {
        self.move_streams_from(from_sink, None, to_sink);
    }

    fn move_streams_from(&mut self, from_sink: &str, known_from_index: Option<u32>, to_sink: &str) {
        if from_sink == to_sink || from_sink.is_empty() || to_sink.is_empty() {
            return;
        }
        let from_index = match known_from_index {
            Some(index) => index,
            None => {
                let Ok(sinks_json) = self.run_command(&json_list_args("sinks")) else {
                    return;
                };
                let Some(index) = pactl_sink_index(&sinks_json, from_sink) else {
                    return;
                };
                if pactl_sink_index(&sinks_json, to_sink).is_none() {
                    return;
                }
                index
            }
        };
        let Ok(inputs_json) = self.run_command(&json_list_args("sink-inputs")) else {
            return;
        };
        let indices = sink_inputs_to_reroute(
            &inputs_json,
            from_index,
            "lxhub_eq_out_",
            EQ_SINK_DESCRIPTION,
        );
        for index in indices {
            let _ = self.run_command(&move_sink_input_args(index, to_sink));
        }
    }
}

impl Drop for AudioControl {
    fn drop(&mut self) {
        self.stop_graph();
    }
}

/// Restores the mixer/headset metadata captured on a custom equalizer profile
/// (best effort; unsupported fields are skipped). Called after applying a
/// profile and after loading persisted profiles at session open.
pub fn restore_profile_metadata(
    audio: &mut AudioControl,
    mut device: Option<&mut HidppDevice<HidrawTransport>>,
) {
    let (sidetone, mic_gain, auto_sleep) = audio.active_profile_metadata();
    if let Some(gain) = mic_gain
        && audio.caps.has_mic_gain
    {
        let _ = audio.set_mic_gain(gain);
    }
    if let Some(level) = sidetone
        && audio.caps.has_sidetone
        && let Some(dev) = device.as_deref_mut()
    {
        let _ = audio.set_sidetone(Some(dev), level);
    }
    if let Some(minutes) = auto_sleep
        && audio.caps.has_auto_sleep
        && let Some(dev) = device.as_deref_mut()
    {
        let _ = audio.set_auto_sleep(Some(dev), minutes);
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
        assert_eq!(control.eq.gains(), &[5, 3, 0, -1, 0]);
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
    fn live_eq_curve_and_preamp_persist_and_restore_after_restart() {
        let dir = temp_config("live-state");
        let _ = std::fs::remove_dir_all(&dir);
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = Some(dir.clone());
        control.load_profiles("g-pro-x-headset");
        let id = control
            .save_eq_profile("BetterSoundv1", &[4, -2, 3, 0, -1])
            .unwrap();
        control.set_eq_preamp(-3.5, false).unwrap();
        control.set_eq_band(4, 1).unwrap();
        assert!(dir
            .join("profiles")
            .join("g-pro-x-headset-audio-eq-state.json")
            .exists());

        let mut reloaded = AudioControl::new(0x0aaa, caps(), true);
        reloaded.config_dir = Some(dir.clone());
        reloaded.load_profiles("g-pro-x-headset");
        assert_eq!(reloaded.profiles.active_id(), id);
        assert_eq!(reloaded.eq.gains(), &[4, -2, 3, 0, 1]);
        assert!(!reloaded.eq.auto_preamp());
        assert!((reloaded.eq.effective_preamp_db() + 3.5).abs() < 0.01);

        reloaded.set_eq_preamp(0.0, true).unwrap();
        let mut auto_reloaded = AudioControl::new(0x0aaa, caps(), true);
        auto_reloaded.config_dir = Some(dir.clone());
        auto_reloaded.load_profiles("g-pro-x-headset");
        assert!(auto_reloaded.eq.auto_preamp());
        assert_eq!(auto_reloaded.eq.gains(), &[4, -2, 3, 0, 1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_preamp_mode_minus_six_db_persists_across_restart_in_filter_chain() {
        let dir = temp_config("preamp-manual");
        let _ = std::fs::remove_dir_all(&dir);
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = Some(dir.clone());
        control.load_profiles("g-pro-x-headset");
        // Persist a custom profile so the audio profile file also exists.
        control
            .save_eq_profile("Manual -6 dB", &[0, 0, 0, 0, 0])
            .unwrap();
        // Switch Preamp to Manual and set exactly -6.0 dB.
        control.set_eq_preamp(-6.0, false).unwrap();
        let state_path = dir
            .join("profiles")
            .join("g-pro-x-headset-audio-eq-state.json");
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(stored["auto_preamp"], serde_json::json!(false));
        assert!((stored["preamp_db"].as_f64().unwrap() + 6.0).abs() < 0.001);
        assert!(!control.eq.auto_preamp());
        assert!((control.eq.effective_preamp_db() + 6.0).abs() < 0.001);
        let args = control
            .eq
            .filter_chain_module_args("sink", "out", "target", "desc");
        assert!(
            args.contains(
                "name = eq_preamp control = { \"Freq\" = 0.0 \"Q\" = 0.7071 \"Gain\" = -6.0 }"
            ),
            "{args}"
        );

        // Simulate an application restart: fresh controller restores Manual -6.0.
        let mut restarted = AudioControl::new(0x0aaa, caps(), true);
        restarted.config_dir = Some(dir.clone());
        restarted.load_profiles("g-pro-x-headset");
        assert!(!restarted.eq.auto_preamp());
        assert!((restarted.eq.effective_preamp_db() + 6.0).abs() < 0.001);
        assert_eq!(restarted.eq.manual_preamp_db(), -6.0);
        let restarted_args = restarted
            .eq
            .filter_chain_module_args("sink2", "out2", "target2", "desc");
        assert!(
            restarted_args.contains(
                "name = eq_preamp control = { \"Freq\" = 0.0 \"Q\" = 0.7071 \"Gain\" = -6.0 }"
            ),
            "{restarted_args}"
        );
        // Explicitly re-save the same mode, ensuring it is not overwritten by
        // auto-preamp calculations when the state file is rewritten.
        restarted.set_eq_band(1, 1).unwrap();
        let stored_after: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(stored_after["auto_preamp"], serde_json::json!(false));
        assert!((stored_after["preamp_db"].as_f64().unwrap() + 6.0).abs() < 0.001);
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
        assert_eq!(control.eq.gains(), &[5, 3, 0, -1, 0]);
        control.set_eq_band(0, -12).unwrap();
        assert_eq!(control.eq.gains()[0], -12);
        control.reset_eq_profile("bass").unwrap();
        assert_eq!(control.eq.gains(), &[5, 3, 0, -1, 0]);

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

    #[test]
    fn every_supported_audio_descriptor_matches_only_its_own_sink() {
        let registry = lxhub_devices::DeviceRegistry::load_default().expect("descriptor registry");
        let audio: Vec<_> = registry
            .devices()
            .iter()
            .filter(|descriptor| descriptor.category.is_audio())
            .collect();
        assert!(audio.len() >= 6, "expected the supported headset/mic catalog");
        for descriptor in &audio {
            let pid = *descriptor
                .usb_pids
                .first()
                .expect("audio descriptor must declare a USB pid");
            let vendor = descriptor.vendor_id;
            let json = format!(
                r#"[{{"name":"alsa_output.usb-probe","description":"Probe headset","properties":{{"device.vendor.id":"{vendor:04x}","device.product.id":"{pid:04x}"}}}}]"#
            );
            let nodes = parse_nodes_json(&json, AudioNodeKind::Sink).unwrap();
            let identity = DeviceIdentity::new(
                Some(vendor),
                Some(pid),
                vec![descriptor.name.clone()],
            )
            .with_product_ids(descriptor.usb_pids.clone());
            let matched = matching_nodes(&nodes, &identity, AudioNodeKind::Sink);
            assert_eq!(
                matched.len(),
                1,
                "{} ({}) must match its own sink",
                descriptor.id,
                descriptor.name
            );
            for other in audio.iter().filter(|other| {
                other.id != descriptor.id
                    && other.vendor_id == vendor
                    && !other.usb_pids.contains(&pid)
                    && !other.wireless_pids.contains(&pid)
                    && !other.receiver_pids.contains(&pid)
            }) {
                let other_identity = DeviceIdentity::new(
                    Some(other.vendor_id),
                    other.usb_pids.first().copied(),
                    vec![other.name.clone()],
                )
                .with_product_ids(other.usb_pids.clone());
                assert!(
                    matching_nodes(&nodes, &other_identity, AudioNodeKind::Sink).is_empty(),
                    "{} must not claim the sink belonging to {}",
                    other.id,
                    descriptor.id
                );
            }
        }
    }

    #[test]
    #[ignore = "requires a running PipeWire session and LXHUB_LIVE_AUDIO_TEST=1"]
    fn live_pipewire_equalizer_lifecycle_matches_real_session() {
        if std::env::var("LXHUB_LIVE_AUDIO_TEST").ok().as_deref() != Some("1") {
            return;
        }
        let target = "lxhub_probe_target_0aaa";
        let pactl = |args: &[&str]| -> String {
            let output = Command::new("pactl").args(args).output().expect("pactl");
            assert!(
                output.status.success(),
                "pactl {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        let previous_default = pactl(&["get-default-sink"]);
        let previous_default = if previous_default.is_empty()
            || previous_default == "n/a"
            || previous_default == "@DEFAULT_SINK@"
        {
            String::new()
        } else {
            previous_default
        };
        let load_target = || -> String {
            pactl(&[
                "load-module",
                "module-null-sink",
                &format!("sink_name={target}"),
                "sink_properties=device.description=LXHub_Probe_Headset device.vendor.id=046d device.product.id=0aaa",
            ])
        };
        let sinks_listing = || pactl(&["--format=json", "list", "sinks"]);
        let set_default_with_wpctl = |sink: &str| {
            let dump = run_external("pw-dump", &[]).expect("pw-dump");
            let id = pw_dump_node_id(&dump, sink).expect("sink node id in pw-dump");
            let status = Command::new("wpctl")
                .args(["set-default", &id.to_string()])
                .status()
                .expect("wpctl set-default");
            assert!(status.success(), "wpctl set-default {id} ({sink}) failed");
        };
        let mut target_module = load_target();
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            pactl_sink_index(&sinks_listing(), target).is_some(),
            "virtual target sink was not created"
        );
        set_default_with_wpctl(target);

        let dir = temp_config("live-pw");
        let _ = std::fs::remove_dir_all(&dir);
        let mut control = AudioControl::new(0x0aaa, caps(), false);
        control.config_dir = Some(dir.clone());
        control.set_identity(identity());
        control.refresh_audio_nodes().unwrap();
        control.load_profiles("g-pro-x-headset");
        assert_eq!(control.selected_sink.as_deref(), Some(target));
        assert_eq!(
            control.selected_source.as_deref(),
            Some("lxhub_probe_target_0aaa.monitor")
        );

        // 0. Mixer volume/mute and microphone gain/mute reach the real nodes.
        control.set_output_volume(42).unwrap();
        control.set_output_mute(true).unwrap();
        let sinks_json = pactl(&["--format=json", "list", "sinks"]);
        let parsed_sinks: serde_json::Value = serde_json::from_str(&sinks_json).unwrap();
        let target_sink = parsed_sinks
            .as_array()
            .unwrap()
            .iter()
            .find(|sink| sink.get("name").and_then(serde_json::Value::as_str) == Some(target))
            .expect("target sink");
        assert_eq!(target_sink.get("mute").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            target_sink
                .pointer("/volume/front-left/value_percent")
                .and_then(serde_json::Value::as_str),
            Some("42%")
        );
        control.set_output_volume(100).unwrap();
        control.set_output_mute(false).unwrap();

        control.set_mic_gain(37).unwrap();
        control.set_mic_mute(true).unwrap();
        let sources_json = pactl(&["--format=json", "list", "sources"]);
        let parsed_sources: serde_json::Value = serde_json::from_str(&sources_json).unwrap();
        let monitor = parsed_sources
            .as_array()
            .unwrap()
            .iter()
            .find(|source| {
                source.get("name").and_then(serde_json::Value::as_str)
                    == Some("lxhub_probe_target_0aaa.monitor")
            })
            .expect("monitor source");
        assert_eq!(monitor.get("mute").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            monitor
                .pointer("/volume/front-left/value_percent")
                .and_then(serde_json::Value::as_str),
            Some("37%")
        );
        control.set_mic_gain(100).unwrap();
        control.set_mic_mute(false).unwrap();

        // 1. A non-flat curve creates exactly one virtual sink and links it to
        //    the physical target; no separate PipeWire daemon is spawned.
        control.set_eq_band(0, 6).unwrap();
        assert!(control.eq_active(), "eq_error={:?}", control.eq_error);
        let (eq_sink, eq_out) = eq_node_names(&control.graph_key);
        assert_eq!(eq_sink, "lxhub_eq_sink_g_pro_x_headset_0aaa");
        assert!(pactl_sink_index(&sinks_listing(), &eq_sink).is_some());
        let dump = run_external("pw-dump", &[]).unwrap();
        assert!(
            pw_dump_has_link(&dump, &eq_out, target),
            "equalizer output must be linked to the selected physical sink"
        );
        let conf = std::fs::read_to_string(dir.join("eq-chain.conf")).unwrap();
        assert!(conf.contains("links = ["));
        assert!(conf.contains("node.target = \"lxhub_probe_target_0aaa\""));
        assert!(conf.contains("node.name = \"lxhub_eq_sink_g_pro_x_headset_0aaa\""));

        // 2. Changing bands updates gains live without spawning another graph.
        control.set_eq_band(1, -3).unwrap();
        assert!(control.eq_active());
        let dump = run_external("pw-dump", &[]).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&dump).unwrap();
        let occurrences = parsed
            .as_array()
            .unwrap()
            .iter()
            .filter(|object| {
                object
                    .pointer("/info/props/node.name")
                    .and_then(serde_json::Value::as_str)
                    == Some(eq_sink.as_str())
            })
            .count();
        assert_eq!(occurrences, 1, "virtual sink must not be duplicated");

        // 2a. A live playback stream (Waterfox) is routed through the
        //     equalizer while the Logitech output is the system default, then
        //     follows the new default output when the user switches to VIRO.
        struct ChildGuard(Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let waterfox_sink_index = || -> Option<u32> {
            let inputs_json = pactl(&["--format=json", "list", "sink-inputs"]);
            let parsed: serde_json::Value = serde_json::from_str(&inputs_json).ok()?;
            parsed.as_array()?.iter().find_map(|input| {
                let name = input
                    .get("properties")
                    .and_then(|props| props.get("application.name"))
                    .and_then(serde_json::Value::as_str)?;
                if name != "Waterfox" {
                    return None;
                }
                input
                    .get("sink")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok())
            })
        };
        let wait_for_waterfox_sink = |expected: u32| -> bool {
            for _ in 0..60 {
                if waterfox_sink_index() == Some(expected) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        let zero = fs::File::open("/dev/zero").expect("/dev/zero");
        let _waterfox = ChildGuard(
            Command::new("pacat")
                .args([
                    "-n",
                    "Waterfox",
                    "--stream-name=Video",
                    "-p",
                    "--rate=48000",
                    "--channels=2",
                    "--format=s16le",
                    "--raw",
                ])
                .stdin(Stdio::from(zero))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn Waterfox playback stream"),
        );
        let mut appeared = false;
        for _ in 0..60 {
            if waterfox_sink_index().is_some() {
                appeared = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(appeared, "Waterfox playback stream did not appear");
        let eq_sink_index =
            pactl_sink_index(&sinks_listing(), &eq_sink).expect("equalizer sink index");
        let _ = control.refresh_audio_nodes();
        assert!(
            wait_for_waterfox_sink(eq_sink_index),
            "Waterfox stream must be routed through the equalizer while Logitech is default (sink {:?})",
            waterfox_sink_index()
        );

        // 2b. Switching the system default output to another device tears
        //     down the virtual sink and moves the stream to the new default;
        //     switching back restores the equalizer automatically.
        let other_sink = "lxhub_probe_viro_0aaa";
        let other_module = pactl(&[
            "load-module",
            "module-null-sink",
            &format!("sink_name={other_sink}"),
        ]);
        std::thread::sleep(Duration::from_millis(250));
        set_default_with_wpctl(other_sink);
        std::thread::sleep(Duration::from_millis(120));
        let _ = control.refresh_audio_nodes();
        assert!(!control.eq_active(), "EQ must stop when default output changes");
        assert!(control.eq_enabled);
        assert!(control.eq_error.is_none(), "eq_error={:?}", control.eq_error);
        assert!(pactl_sink_index(&sinks_listing(), &eq_sink).is_none());
        let other_index =
            pactl_sink_index(&sinks_listing(), other_sink).expect("other sink index");
        assert!(
            wait_for_waterfox_sink(other_index),
            "Waterfox stream must follow VIRO after default switch (sink {:?})",
            waterfox_sink_index()
        );
        set_default_with_wpctl(target);
        std::thread::sleep(Duration::from_millis(120));
        let _ = control.refresh_audio_nodes();
        assert!(control.eq_active(), "eq_error={:?}", control.eq_error);
        let restarted_eq_index =
            pactl_sink_index(&sinks_listing(), &eq_sink).expect("restarted equalizer sink index");
        assert!(
            wait_for_waterfox_sink(restarted_eq_index),
            "Waterfox stream must return through the equalizer after switching back (sink {:?})",
            waterfox_sink_index()
        );
        pactl(&["unload-module", &other_module]);

        // 2c. The on/off toggle terminates the pw-cli helper, removes the
        //     virtual sink and returns the stream to the default output; on
        //     re-enable it restores the graph and routes the stream again.
        control.set_eq_enabled(false).unwrap();
        assert!(!control.eq_enabled);
        assert!(!control.eq_active());
        assert!(control.graph_helper.is_none(), "pw-cli helper must be terminated");
        assert!(pactl_sink_index(&sinks_listing(), &eq_sink).is_none());
        let target_index = pactl_sink_index(&sinks_listing(), target).expect("target index");
        assert!(
            wait_for_waterfox_sink(target_index),
            "Waterfox stream must return to the default output after disabling EQ (sink {:?})",
            waterfox_sink_index()
        );
        control.set_eq_enabled(true).unwrap();
        assert!(control.eq_enabled);
        assert!(control.eq_active(), "eq_error={:?}", control.eq_error);
        let reenabled_eq_index =
            pactl_sink_index(&sinks_listing(), &eq_sink).expect("re-enabled equalizer sink index");
        assert!(
            wait_for_waterfox_sink(reenabled_eq_index),
            "Waterfox stream must return through the equalizer after re-enabling (sink {:?})",
            waterfox_sink_index()
        );

        // 3. Returning to a flat curve tears down the graph and virtual sink.
        control.set_eq_band(0, 0).unwrap();
        control.set_eq_band(1, 0).unwrap();
        assert!(!control.eq_active());
        assert!(pactl_sink_index(&sinks_listing(), &eq_sink).is_none());

        // 4. Device unplug: graph and selection are cleaned up with an error.
        control.set_eq_band(2, 4).unwrap();
        assert!(control.eq_active());
        pactl(&["unload-module", &target_module]);
        std::thread::sleep(Duration::from_millis(300));
        let _ = control.refresh_audio_nodes();
        assert!(!control.eq_active());
        assert!(control.selected_sink.is_none());
        assert!(
            control
                .eq_error
                .as_deref()
                .unwrap_or_default()
                .contains("no matching PipeWire playback sink")
        );

        // 5. Device replug with the same sink name restores routing and graph.
        target_module = load_target();
        std::thread::sleep(Duration::from_millis(300));
        set_default_with_wpctl(target);
        let _ = control.refresh_audio_nodes();
        assert_eq!(control.selected_sink.as_deref(), Some(target));
        assert!(control.eq_active(), "eq_error={:?}", control.eq_error);

        // 6. Saving a custom profile and opening a fresh session (app restart)
        //    restores the curve, profile id and the live graph.
        control.save_eq_profile("Live", &[3, -2, 4, 0, 0]).unwrap();
        assert_eq!(control.profiles.active_id(), "custom-live");
        drop(control);
        std::thread::sleep(Duration::from_millis(300));
        assert!(pactl_sink_index(&sinks_listing(), &eq_sink).is_none());

        let mut restarted = AudioControl::new(0x0aaa, caps(), false);
        restarted.config_dir = Some(dir.clone());
        restarted.set_identity(identity());
        restarted.refresh_audio_nodes().unwrap();
        restarted.load_profiles("g-pro-x-headset");
        assert_eq!(restarted.profiles.active_id(), "custom-live");
        assert_eq!(restarted.eq.gains(), &[3, -2, 4, 0, 0]);
        assert!(restarted.eq_active(), "eq_error={:?}", restarted.eq_error);
        drop(restarted);
        std::thread::sleep(Duration::from_millis(300));
        assert!(pactl_sink_index(&sinks_listing(), &eq_sink).is_none());
        pactl(&["unload-module", &target_module]);
        if !previous_default.is_empty() {
            let _ = Command::new("pactl")
                .args(["set-default-sink", &previous_default])
                .status();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    const MOCK_SINKS: &str = r#"[
        {"index": 10, "name": "lxhub_eq_sink_test"},
        {"index": 11, "name": "sink0"},
        {"index": 12, "name": "viro"}
    ]"#;

    const MOCK_SINK_INPUTS: &str = r#"[
        {"index": 91, "sink": 10, "properties": {"node.name": "Waterfox", "media.name": "Video"}},
        {"index": 92, "sink": 11, "properties": {"node.name": "Spotify", "media.name": "Song"}},
        {"index": 93, "sink": 10, "properties": {"node.name": "lxhub_eq_out_test", "media.name": "LX-Hub-Next Equalizer"}},
        {"index": 94, "sink": 12, "properties": {"node.name": "Other", "media.name": "Audio"}}
    ]"#;

    fn mock_audio_runner(
        calls: Arc<Mutex<Vec<Vec<String>>>>,
        default_sink: Arc<Mutex<String>>,
    ) -> CommandRunner {
        Box::new(move |args| {
            calls.lock().unwrap().push(args.to_vec());
            match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                ["get-default-sink"] => Ok(default_sink.lock().unwrap().clone()),
                ["--format=json", "list", "sinks"] => Ok(MOCK_SINKS.to_string()),
                ["--format=json", "list", "sink-inputs"] => Ok(MOCK_SINK_INPUTS.to_string()),
                _ => Ok(String::new()),
            }
        })
    }

    fn move_calls(calls: &Arc<Mutex<Vec<Vec<String>>>>) -> Vec<Vec<String>> {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|args| args.first().map(String::as_str) == Some("move-sink-input"))
            .cloned()
            .collect()
    }

    fn graph_ready_control(name: &str, default_sink: &str) -> (AudioControl, PathBuf, DeviceIdentity) {
        let dir = temp_config(name);
        let _ = std::fs::remove_dir_all(&dir);
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = Some(dir.clone());
        control.load_profiles("g-pro-x-headset");
        let identity = identity();
        control.set_identity(identity.clone());
        control.eq.set_band(0, 6).unwrap();
        control.selected_sink = Some("sink0".into());
        control.default_sink = Some(default_sink.into());
        control.mark_graph_active_for_test(7);
        (control, dir, identity)
    }

    #[test]
    fn switching_default_output_tears_down_equalizer_and_moves_streams() {
        let (mut control, dir, identity) = graph_ready_control("default-switch", "sink0");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let current_default = Arc::new(Mutex::new("sink0".to_string()));
        control.runner = Some(mock_audio_runner(calls.clone(), current_default.clone()));

        // The user selects VIRO Plus as the system default output.
        *current_default.lock().unwrap() = "viro".to_string();
        control.apply_audio_nodes_with_default(
            &identity,
            &nodes(single_sink(), single_source()),
            Some("viro".into()),
        );

        assert!(!control.eq_active());
        assert!(!control.graph_active());
        assert!(control.graph_helper.is_none());
        assert_eq!(control.graph_target, None);
        assert!(control.eq_enabled);
        assert!(control.eq_error.is_none(), "eq_error={:?}", control.eq_error);

        let moves = move_calls(&calls);
        assert!(
            moves.iter().any(|args| args == &vec!["move-sink-input", "91", "viro"]),
            "stream on the virtual sink must return to VIRO: {moves:?}"
        );
        assert!(
            moves.iter().any(|args| args == &vec!["move-sink-input", "92", "viro"]),
            "stream on the old Logitech output must follow the new default: {moves:?}"
        );
        assert!(
            moves.iter().all(|args| args.get(2).map(String::as_str) != Some("lxhub_eq_sink_test")),
            "must never re-route streams back to the virtual sink: {moves:?}"
        );
        assert!(
            moves.iter().all(|args| args.get(1).map(String::as_str) != Some("93")),
            "filter-chain output stream must stay untouched: {moves:?}"
        );

        // Subsequent polls keep routing disabled while VIRO stays the default.
        let move_count = moves.len();
        control.apply_audio_nodes_with_default(
            &identity,
            &nodes(single_sink(), single_source()),
            Some("viro".into()),
        );
        assert_eq!(move_calls(&calls).len(), move_count);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn equalizer_does_not_start_when_another_output_is_default() {
        let dir = temp_config("inactive-default");
        let _ = std::fs::remove_dir_all(&dir);
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.config_dir = Some(dir.clone());
        control.set_identity(identity());
        control.eq.set_band(0, 6).unwrap();
        control.selected_sink = Some("sink0".into());
        control.default_sink = Some("viro".into());
        let calls = Arc::new(Mutex::new(Vec::new()));
        control.runner = Some(mock_audio_runner(
            calls,
            Arc::new(Mutex::new("viro".to_string())),
        ));

        assert!(control.sync_eq_graph(false).is_ok());
        assert!(!control.graph_active());
        assert!(control.graph_helper.is_none());
        assert!(control.eq_error.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopping_graph_moves_streams_to_the_current_default_sink() {
        let (mut control, dir, _identity) = graph_ready_control("stop-default", "sink0");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let current_default = Arc::new(Mutex::new("viro".to_string()));
        control.runner = Some(mock_audio_runner(calls.clone(), current_default));

        control.stop_graph();

        assert!(!control.eq_active());
        let moves = move_calls(&calls);
        assert!(
            moves.iter().any(|args| args == &vec!["move-sink-input", "91", "viro"]),
            "{moves:?}"
        );
        assert!(
            moves.iter().any(|args| args == &vec!["move-sink-input", "92", "viro"]),
            "{moves:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabling_equalizer_persists_and_tears_down_graph() {
        let (mut control, dir, _identity) = graph_ready_control("disable", "sink0");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let current_default = Arc::new(Mutex::new("viro".to_string()));
        control.runner = Some(mock_audio_runner(calls.clone(), current_default));

        control.set_eq_enabled(false).unwrap();

        assert!(!control.eq_enabled);
        assert!(!control.eq_active());
        assert!(!control.graph_active());
        assert!(control.graph_helper.is_none());
        let moves = move_calls(&calls);
        assert!(
            moves.iter().any(|args| args == &vec!["move-sink-input", "91", "viro"]),
            "{moves:?}"
        );
        let state_path = dir
            .join("profiles")
            .join("g-pro-x-headset-audio-eq-state.json");
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(stored["enabled"], serde_json::json!(false));
        assert_eq!(stored["gains"][0], serde_json::json!(6));
        assert!(dir.join("eq-chain.conf").exists());

        let mut reloaded = AudioControl::new(0x0aaa, caps(), true);
        reloaded.config_dir = Some(dir.clone());
        reloaded.load_profiles("g-pro-x-headset");
        assert!(!reloaded.eq_enabled);
        assert_eq!(reloaded.eq.gains()[0], 6);
        let mut snapshot = DeviceSnapshot::default();
        reloaded.apply_snapshot(&mut snapshot);
        assert!(!snapshot.eq_enabled);
        assert!(!snapshot.eq_active);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn routing_reconciliation_is_gated_by_system_default_sink() {
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.eq.set_band(0, 6).unwrap();
        control.default_sink = Some("viro".into());
        control.mark_graph_active_for_test(7);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let current_default = Arc::new(Mutex::new("viro".to_string()));
        control.runner = Some(mock_audio_runner(calls.clone(), current_default));

        control.reconcile_routing_best_effort();
        assert!(move_calls(&calls).is_empty());

        control.default_sink = Some("sink0".into());
        control.reconcile_routing_best_effort();
        let moves = move_calls(&calls);
        assert_eq!(
            moves,
            vec![vec![
                "move-sink-input".to_string(),
                "92".to_string(),
                "lxhub_eq_sink_test".to_string()
            ]]
        );
    }

    #[test]
    fn routing_reconciliation_reuses_discovered_sink_index() {
        let mut control = AudioControl::new(0x0aaa, caps(), false);
        control.eq.set_band(0, 6).unwrap();
        control.default_sink = Some("sink0".into());
        control.mark_graph_active_for_test(7);
        control.sinks =
            parse_nodes_json(r#"[{"index": 50, "name": "sink0"}]"#, AudioNodeKind::Sink).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        control.runner = Some(Box::new(move |args| {
            recorded.lock().unwrap().push(args.to_vec());
            if args.iter().map(String::as_str).collect::<Vec<_>>().as_slice()
                == ["--format=json", "list", "sink-inputs"]
            {
                Ok(r#"[{"index": 77, "sink": 50, "properties": {"node.name": "Music", "media.name": "Track"}}]"#.to_string())
            } else {
                Err(AudioError::Mixer("unexpected pactl call".into()))
            }
        }));

        control.reconcile_routing_best_effort();

        assert_eq!(
            move_calls(&calls),
            vec![vec![
                "move-sink-input".to_string(),
                "77".to_string(),
                "lxhub_eq_sink_test".to_string()
            ]]
        );
        let list_sinks = calls
            .lock()
            .unwrap()
            .iter()
            .filter(|args| {
                args.iter().map(String::as_str).collect::<Vec<_>>().as_slice()
                    == ["--format=json", "list", "sinks"]
            })
            .count();
        assert_eq!(list_sinks, 0, "reconciliation must not re-query the sink list");
    }

    #[test]
    fn stopping_graph_terminates_pw_cli_helper_process() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn helper process");
        let pid = child.id();
        let stdin = child.stdin.take();
        let helper = PwCliHelper {
            child,
            stdin,
            output: Arc::new(Mutex::new(String::new())),
        };
        let mut control = AudioControl::new(0x0aaa, caps(), true);
        control.graph_helper = Some(helper);
        control.graph_node_id = Some(7);
        control.graph_sink_name = "lxhub_eq_sink_test".into();
        control.graph_target = Some("sink0".into());
        control.graph_link_ok = true;
        control.default_sink = Some("sink0".into());
        control.runner = Some(Box::new(|_| {
            Err(AudioError::Mixer("no pactl in test".into()))
        }));

        control.stop_graph();

        assert!(control.graph_helper.is_none());
        assert!(!control.graph_active());
        let alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
        assert!(!alive, "pw-cli helper process must be terminated");
    }
}

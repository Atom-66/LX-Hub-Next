//! The dedicated HID++ worker thread. It owns the device session and is the
//! only code that ever performs blocking I/O; the UI thread never waits on it.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lxhub_audio::DeviceIdentity;
use lxhub_core::DeviceCategory;
use lxhub_devices::DeviceRegistry;
use lxhub_hidpp::{
    CancelSignal, CancelToken, DEVICE_INDEX_DIRECT, HidrawDeviceInfo, LOGITECH_VID, ReceiverSlot,
    discover_devices, receiver_protocol, receiver_selector,
};

use crate::actions::macro_triggers_from_bindings;
use crate::audio::AudioControl;
use crate::audio_events::AudioEventWatcher;
use crate::automation::{AutomationManager, DeviceState, LightingFrame};
use crate::backup;
use crate::macro_service::{MacroCommand, MacroSender, MacroTrigger};
use crate::messages::{Command, DeviceEntry, Event};
use crate::report::{FeatureLine, KNOWN_FEATURES, ReportInput, build_report};
use crate::session::Session;

/// Delivers one event to the UI thread (wired to `invoke_from_event_loop`).
pub type Emitter = Box<dyn Fn(Event) + Send + 'static>;

/// Audio safety-net poll interval while the event-driven `pactl subscribe`
/// watcher is running (changes normally wake the worker immediately).
pub(crate) const AUDIO_POLL_EVENT_DRIVEN: Duration = Duration::from_secs(5);
/// Faster audio poll interval when no watcher is available (or discovery fails).
pub(crate) const AUDIO_POLL_FALLBACK: Duration = Duration::from_secs(1);
/// Coalesces bursts of sound-server events into one audio refresh.
pub(crate) const AUDIO_EVENT_DEBOUNCE: Duration = Duration::from_millis(80);
/// Retry delay after the subscriber process ends or cannot be spawned.
const AUDIO_WATCHER_RETRY: Duration = Duration::from_secs(30);
/// Coalesces bursts of kernel uevent hotplug hints into one discovery scan.
const HOTPLUG_DEBOUNCE: Duration = Duration::from_millis(150);
/// Substrings in session errors that indicate the open HID++ handle went stale
/// (suspend/resume, Bluetooth drop, receiver slot reset) and should be reopened.
const TRANSPORT_FAILURE_MARKERS: [&str; 5] = [
    "timed out",
    "I/O error",
    "device is busy",
    "Connection reset",
    "Broken pipe",
];

/// Spawns the worker thread that consumes `rx` until shutdown.
pub fn spawn_worker(
    rx: Receiver<Command>,
    tx: Sender<Command>,
    emitter: Emitter,
    cancel: CancelSignal,
    macro_tx: Option<MacroSender>,
) -> Option<JoinHandle<()>> {
    // Opt-in virtual device for hardware-less previews and UI tests.
    // `LXHUB_DEMO_DEVICE=<model-id>` (or `1` for the default model, G502 X PLUS)
    // replaces the HID++ worker with the demo worker; unset/empty/0/off keeps
    // real hardware. `LXHUB_DEMO_DEVICES=a,b` exposes several virtual models in
    // the top-bar switcher, starting on the first entry.
    let demo_model = std::env::var("LXHUB_DEMO_DEVICES")
        .ok()
        .map(|list| {
            let list = list.trim().to_string();
            list.split(',')
                .map(|id| id.trim().to_string())
                .find(|id| !id.is_empty())
                .unwrap_or_default()
        })
        .filter(|first| !matches!(first.as_str(), "0" | "off" | "false"))
        .or_else(|| {
            std::env::var("LXHUB_DEMO_DEVICE").ok().and_then(|model| {
                let model = model.trim();
                if model.is_empty() || matches!(model, "0" | "off" | "false") {
                    None
                } else if model == "1" {
                    Some(String::new())
                } else {
                    Some(model.to_string())
                }
            })
        });
    if let Some(model) = demo_model {
        let model = if model == "1" { String::new() } else { model };
        return crate::demo::spawn_worker(rx, emitter, model, macro_tx);
    }
    // Wake the worker promptly on system resume and device hotplug. Both are
    // best-effort: failures leave the periodic discovery poll as fallback.
    let _ = crate::resume::spawn_logind_listener(tx.clone());
    let _ = crate::hotplug::spawn_udev_monitor(tx.clone());
    std::thread::Builder::new()
        .name("lxhub-hidpp".into())
        .spawn(move || Worker::new(emitter, tx, cancel, macro_tx).run(rx))
        .ok()
}

pub(crate) struct Worker {
    emitter: Emitter,
    registry: Option<DeviceRegistry>,
    session: Option<Session>,
    /// Shared device-switch epoch; advancing it cancels in-flight HID++ I/O.
    cancel: CancelSignal,
    /// Live audio controllers parked when the UI selects a non-audio device.
    /// They keep running in the background so the PipeWire equalizer graph,
    /// routing and active preset never depend on the selected HID device/tab.
    background_audio: HashMap<String, AudioControl>,
    /// Event-driven `pactl subscribe` helper, started lazily while audio
    /// controllers exist and stopped when none remain.
    audio_watcher: Option<AudioEventWatcher>,
    next_audio_watcher: Instant,
    automation: AutomationManager,
    automation_lighting_driven: bool,
    last_devices: Option<Vec<DeviceEntry>>,
    cmd_tx: Sender<Command>,
    macro_tx: Option<MacroSender>,
    last_macro_triggers: Vec<MacroTrigger>,
    asset_attempts: HashSet<String>,
    next_retry: Instant,
    retry_delay: Duration,
    last_open_error: Option<String>,
    /// Path selector and HID++ device index of the active session, kept for
    /// reopen-after-resume and reopen-after-transport-error.
    active_target: Option<(String, u8)>,
    /// Debounced hotplug-triggered discovery deadline.
    pending_refresh: Option<Instant>,
}

impl Worker {
    fn new(
        emitter: Emitter,
        tx: Sender<Command>,
        cancel: CancelSignal,
        macro_tx: Option<MacroSender>,
    ) -> Self {
        let automation = AutomationManager::new(crate::audio::config_dir(), tx.clone());
        Self {
            emitter,
            registry: DeviceRegistry::load_default().ok(),
            session: None,
            cancel,
            background_audio: HashMap::new(),
            audio_watcher: None,
            next_audio_watcher: Instant::now(),
            automation,
            automation_lighting_driven: false,
            last_devices: None,
            cmd_tx: tx,
            macro_tx,
            last_macro_triggers: Vec::new(),
            asset_attempts: HashSet::new(),
            next_retry: Instant::now(),
            retry_delay: Duration::from_secs(1),
            last_open_error: None,
            active_target: None,
            pending_refresh: None,
        }
    }

    fn emit(&self, event: Event) {
        (self.emitter)(event);
    }

    fn toast(&self, message: impl Into<String>, error: bool) {
        self.emit(Event::Toast {
            message: message.into(),
            error,
        });
    }

    fn run(mut self, rx: Receiver<Command>) {
        use std::sync::mpsc::RecvTimeoutError;
        let discovery_interval = Duration::from_secs(2);
        let battery_interval = Duration::from_secs(60);
        let mut next_discovery = Instant::now();
        let mut next_battery = Instant::now() + battery_interval;
        let mut next_audio = Instant::now() + AUDIO_POLL_FALLBACK;
        let mut last_wall = std::time::SystemTime::now();
        let mut last_mono = Instant::now();
        self.publish_automation();
        loop {
            let mut main_deadline = next_discovery.min(next_battery).min(next_audio);
            if let Some(pending) = self.pending_refresh {
                main_deadline = main_deadline.min(pending);
            }
            let outcome = rx.recv_timeout(main_deadline.saturating_duration_since(Instant::now()));
            // Suspend detection fallback: CLOCK_MONOTONIC pauses during system
            // sleep while the wall clock keeps advancing.
            let mono_elapsed = last_mono.elapsed();
            let wall_elapsed = last_wall.elapsed().unwrap_or_default();
            last_wall = std::time::SystemTime::now();
            last_mono = Instant::now();
            if crate::resume::clock_gap_detected(wall_elapsed, mono_elapsed) {
                self.handle_resume();
                next_discovery = Instant::now() + discovery_interval;
                next_battery = Instant::now() + battery_interval;
                next_audio = Instant::now() + self.audio_poll_interval();
                continue;
            }
            match outcome {
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if now >= next_discovery {
                        self.refresh_devices(false);
                        next_discovery = Instant::now() + discovery_interval;
                    }
                    if now >= next_battery {
                        if self.session.is_some() {
                            self.poll_battery();
                        }
                        next_battery = Instant::now() + battery_interval;
                    }
                    if now >= next_audio {
                        self.tick_audio();
                        next_audio = Instant::now() + self.audio_poll_interval();
                    }
                }
                Ok(Command::RefreshDevices) => {
                    self.refresh_devices(true);
                    next_discovery = Instant::now() + discovery_interval;
                }
                Ok(Command::SelectDevice {
                    path,
                    device_index,
                    epoch,
                }) => {
                    self.select_device(&path, device_index, epoch);
                    next_discovery = Instant::now() + discovery_interval;
                }
                Ok(Command::AudioEvents) => {
                    let due = Instant::now() + AUDIO_EVENT_DEBOUNCE;
                    if due < next_audio {
                        next_audio = due;
                    }
                }
                Ok(Command::Shutdown) | Err(_) => {
                    self.automation.stop();
                    self.publish_macro_triggers(Vec::new());
                    return;
                }
                Ok(command) => self.handle(command),
            }
            if let Some(deadline) = self.pending_refresh
                && Instant::now() >= deadline
            {
                self.pending_refresh = None;
                self.refresh_devices(false);
                next_discovery = Instant::now() + discovery_interval;
            }
            self.sync_macro_triggers();
        }
    }

    fn sync_macro_triggers(&mut self) {
        let triggers = self
            .session
            .as_ref()
            .map(|session| {
                macro_triggers_from_bindings(
                    &session.snapshot.buttons,
                    &session.snapshot.gshift_buttons,
                )
            })
            .unwrap_or_default();
        self.publish_macro_triggers(triggers);
    }

    fn publish_macro_triggers(&mut self, triggers: Vec<MacroTrigger>) {
        if triggers == self.last_macro_triggers {
            return;
        }
        self.last_macro_triggers = triggers.clone();
        if let Some(sender) = &self.macro_tx {
            let _ = sender.send(MacroCommand::SetTriggers(triggers));
        }
    }

    fn poll_battery(&mut self) {
        if let Some(session) = &mut self.session
            && session.refresh_battery()
        {
            let snapshot = session.snapshot.clone();
            self.emit(Event::Snapshot(snapshot));
        }
    }

    /// Periodically reconciles the active audio session with PipeWire so
    /// device unplug/replug and new playback streams are handled without UI
    /// interaction. Emits a snapshot only when something actually changed.
    fn tick_audio(&mut self) {
        self.sync_audio_watcher();
        let changed = self
            .session
            .as_mut()
            .is_some_and(|session| session.tick_audio());
        for audio in self.background_audio.values_mut() {
            let _ = audio.refresh_audio_nodes();
        }
        if changed && let Some(session) = self.session.as_ref() {
            let snapshot = session.snapshot.clone();
            self.emit(Event::Snapshot(snapshot));
        }
    }

    fn has_audio_controllers(&self) -> bool {
        !self.background_audio.is_empty()
            || self
                .session
                .as_ref()
                .is_some_and(|session| session.audio.is_some())
    }

    /// Starts or reaps the `pactl subscribe` helper depending on whether any
    /// audio controller is active. Spawn failures are retried with backoff.
    fn sync_audio_watcher(&mut self) {
        if !self.has_audio_controllers() {
            self.audio_watcher = None;
            return;
        }
        if let Some(watcher) = self.audio_watcher.as_mut() {
            if watcher.is_running() {
                return;
            }
            self.audio_watcher = None;
            self.next_audio_watcher = Instant::now() + AUDIO_WATCHER_RETRY;
        }
        if Instant::now() < self.next_audio_watcher {
            return;
        }
        match AudioEventWatcher::spawn(self.cmd_tx.clone()) {
            Some(watcher) => self.audio_watcher = Some(watcher),
            None => self.next_audio_watcher = Instant::now() + AUDIO_WATCHER_RETRY,
        }
    }

    /// Chooses how long until the next audio refresh. With a live subscriber
    /// process the tick is only a slow safety net; without one (or while
    /// discovery is failing) fall back to polling so behavior is unchanged.
    fn audio_poll_interval(&mut self) -> Duration {
        if !self.has_audio_controllers() || self.audio_watcher.is_some() {
            return AUDIO_POLL_EVENT_DRIVEN;
        }
        let failing = self
            .session
            .as_ref()
            .and_then(|session| session.audio.as_ref())
            .is_some_and(|audio| audio.node_error.is_some())
            || self
                .background_audio
                .values()
                .any(|audio| audio.node_error.is_some());
        if failing {
            AUDIO_POLL_EVENT_DRIVEN
        } else {
            AUDIO_POLL_FALLBACK
        }
    }

    /// Moves the current session's audio controller into the background map
    /// without dropping it, so its PipeWire filter-chain stays loaded while
    /// another device/tab is selected.
    fn park_session_audio(&mut self) {
        if let Some(session) = self.session.as_mut()
            && let Some(audio) = session.audio.take()
        {
            let path = session.snapshot.path.clone();
            self.background_audio.insert(path, audio);
        }
    }

    /// Re-attaches a parked controller when its audio device is selected again.
    fn take_parked_audio(&mut self, path: &str) -> Option<AudioControl> {
        self.background_audio.remove(path)
    }

    fn path_is_audio(&self, path: &str) -> bool {
        let Some(registry) = self.registry.as_ref() else {
            return false;
        };
        let Some(info) = discover_devices()
            .into_iter()
            .find(|node| node.path.display().to_string() == path)
        else {
            return false;
        };
        registry
            .lookup(info.vendor_id, info.product_id)
            .iter()
            .any(|lookup| lookup.device.category.is_audio())
    }

    /// Opens background audio controllers for connected audio devices with an
    /// equalizer so their persisted preset is restored at startup even while
    /// the UI is showing a mouse/keyboard or another selected device.
    fn ensure_background_audio(
        &mut self,
        entries: &[DeviceEntry],
        discovered: &[HidrawDeviceInfo],
    ) {
        let active_audio_path = self
            .session
            .as_ref()
            .filter(|session| session.audio.is_some())
            .map(|session| session.snapshot.path.clone());
        let mut pending = Vec::new();
        for entry in entries {
            if !entry.accessible || !entry.supported {
                continue;
            }
            if active_audio_path.as_deref() == Some(entry.path.as_str())
                || self.background_audio.contains_key(&entry.path)
            {
                continue;
            }
            let Some(info) = discovered
                .iter()
                .find(|node| node.path.display().to_string() == entry.path)
            else {
                continue;
            };
            let descriptor = self
                .registry
                .as_ref()
                .and_then(|registry| {
                    let candidates = registry.lookup(info.vendor_id, info.product_id);
                    (candidates.len() == 1).then(|| candidates[0].device.clone())
                })
                .filter(|descriptor| descriptor.category.is_audio());
            let Some(descriptor) = descriptor else {
                continue;
            };
            let Ok(capabilities) = descriptor.capabilities() else {
                continue;
            };
            let audio_caps = capabilities.audio().copied().unwrap_or_default();
            if !audio_caps.supports_eq() {
                continue;
            }
            pending.push((
                entry.path.clone(),
                info.vendor_id,
                info.product_id,
                descriptor.id.clone(),
                descriptor.name.clone(),
                descriptor.usb_pids.clone(),
                audio_caps,
                capabilities.has_battery,
            ));
        }
        for (path, vendor, pid, model_id, model_name, usb_pids, audio_caps, has_battery) in pending
        {
            if self.background_audio.contains_key(&path)
                || self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.audio.is_some() && session.snapshot.path == path)
            {
                continue;
            }
            let mut audio = AudioControl::new(pid, audio_caps, has_battery);
            audio.set_identity(
                DeviceIdentity::new(
                    Some(vendor),
                    Some(pid),
                    vec![model_name.clone(), model_name],
                )
                .with_product_ids(usb_pids),
            );
            let _ = audio.refresh_audio_nodes();
            audio.load_profiles(&model_id);
            self.background_audio.insert(path, audio);
        }
        if !self.background_audio.is_empty() {
            self.sync_audio_watcher();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::RefreshDevices => self.refresh_devices(true),
            Command::SelectDevice {
                path,
                device_index,
                epoch,
            } => self.select_device(&path, device_index, epoch),
            Command::AssetsReady { model_id, success } => {
                if success
                    && self
                        .session
                        .as_ref()
                        .is_some_and(|session| session.snapshot.model_id == model_id)
                {
                    self.reload_visual();
                }
            }
            Command::SetDpi(dpi) => self.with_session(None, |session| session.set_dpi(dpi)),
            Command::SetActiveStage(index) => {
                self.with_session(None, |session| session.set_active_stage(index))
            }
            Command::EditStageDpi { stage, dpi } => self
                .with_session(Some("DPI stage saved"), |session| {
                    session.edit_stage_dpi(stage, dpi)
                }),
            Command::AddDpiLevel => {
                self.with_session(Some("DPI level added"), |session| session.add_dpi_level())
            }
            Command::RemoveDpiLevel { index } => self
                .with_session(Some("DPI level removed"), |session| {
                    session.remove_dpi_level(index)
                }),
            Command::ResetDpiLevels => self.with_session(Some("DPI levels restored"), |session| {
                session.reset_dpi_levels()
            }),
            Command::SetRate(rate) => self.with_session(None, |session| session.set_rate(rate)),
            Command::AssignAction {
                button,
                layer,
                token,
            } => {
                let message = if token.starts_with("macro:") {
                    "Assigned and saved"
                } else {
                    "Button binding saved"
                };
                self.with_session(Some(message), |session| {
                    session.assign_action(button, layer, &token)
                })
            }
            Command::AssignKeybind {
                button,
                layer,
                binding,
            } => self.with_session(Some("Button shortcut saved"), |session| {
                session.assign_keybind(button, layer, binding)
            }),
            Command::UnassignMacro { button, layer } => self
                .with_session(Some("Macro binding removed"), |session| {
                    session.clear_macro_binding(button, layer)
                }),
            Command::RestoreDeletedMacroBindings { entries } => {
                self.restore_deleted_macro_bindings(entries)
            }
            Command::ActivateProfile(slot) => self
                .with_session(Some("Profile activated"), |session| {
                    session.activate_profile(slot)
                }),
            Command::CreateProfile(name) => {
                self.mutate_profiles("Profile created", |session| session.create_profile(&name))
            }
            Command::DeleteProfile { slot } => {
                self.mutate_profiles("Profile deleted", |session| session.delete_profile(slot))
            }
            Command::CopyProfile { source, target } => self
                .mutate_profiles("Profile copied", |session| {
                    session.copy_profile(source, target)
                }),
            Command::ExportProfile { slot, path } => self
                .mutate_profiles("Profile exported", |session| {
                    session.export_profile(slot, &path)
                }),
            Command::ImportProfile { slot, path } => self.import_profile(slot, &path),
            Command::InitProfile { slot } => {
                self.mutate_profiles("Profile initialized", |session| session.init_profile(slot))
            }
            Command::RestoreDefaultProfiles => self
                .mutate_profiles("Default profiles restored", |session| {
                    session.restore_default_profiles()
                }),
            Command::ApplyLighting {
                zone,
                kind,
                rgb,
                brightness,
                period_ms,
            } => self.with_session(Some("Lighting applied"), |session| {
                session.apply_lighting(zone, kind, rgb, brightness, period_ms)
            }),
            Command::SetSmartShift { mode, threshold } => self
                .with_session(Some("SmartShift updated"), |session| {
                    session.set_smart_shift(mode, threshold)
                }),
            Command::SetWheelMode { hi_res, inverted } => self
                .with_session(Some("Wheel mode updated"), |session| {
                    session.set_wheel_mode(hi_res, inverted)
                }),
            Command::SetEqEnabled(enabled) => self.with_session(
                Some(if enabled {
                    "Equalizer enabled"
                } else {
                    "Equalizer disabled"
                }),
                |session| session.set_eq_enabled(enabled),
            ),
            Command::SetEqBand { band, gain_db } => {
                self.with_session(None, |session| session.set_eq_band(band, gain_db))
            }
            Command::SetEqPreamp {
                preamp_db,
                auto_preamp,
            } => self.with_session(None, |session| {
                session.set_eq_preamp(preamp_db, auto_preamp)
            }),
            Command::ApplyEqPreset(name) => self
                .with_session(Some("Equalizer preset applied"), |session| {
                    session.apply_eq_preset(&name)
                }),
            Command::SaveEqProfile { name, bands } => self
                .with_session(Some("EQ profile saved"), |session| {
                    session.save_eq_profile(&name, &bands)
                }),
            Command::UpdateEqProfile { id, name, bands } => self
                .with_session(Some("EQ profile updated"), |session| {
                    session.update_eq_profile(&id, &name, &bands)
                }),
            Command::DeleteEqProfile { id } => self
                .with_session(Some("EQ profile deleted"), |session| {
                    session.delete_eq_profile(&id)
                }),
            Command::ApplyEqProfile { id } => self
                .with_session(Some("EQ profile applied"), |session| {
                    session.apply_eq_profile(&id)
                }),
            Command::ResetEqProfile { id } => self
                .with_session(Some("EQ profile reset"), |session| {
                    session.reset_eq_profile(&id)
                }),
            Command::RestoreDefaultEqProfiles => self
                .with_session(Some("Default EQ profiles restored"), |session| {
                    session.restore_default_eq_profiles()
                }),
            Command::SetSidetone(level) => self.with_session(Some("Sidetone updated"), |session| {
                session.set_sidetone(level)
            }),
            Command::SetMicGain(percent) => self
                .with_session(Some("Microphone gain updated"), |session| {
                    session.set_mic_gain(percent)
                }),
            Command::SetMicMute(muted) => self
                .with_session(Some("Microphone state updated"), |session| {
                    session.set_mic_mute(muted)
                }),
            Command::SetOutputVolume(percent) => self
                .with_session(Some("Playback volume updated"), |session| {
                    session.set_output_volume(percent)
                }),
            Command::SetOutputMute(muted) => self
                .with_session(Some("Playback state updated"), |session| {
                    session.set_output_mute(muted)
                }),
            Command::SetSurround(enabled) => self
                .with_session(Some("Surround updated"), |session| {
                    session.set_surround(enabled)
                }),
            Command::RefreshAudioNodes => self
                .with_session(Some("Audio nodes refreshed"), |session| {
                    session.refresh_audio_nodes()
                }),
            Command::SelectAudioNode { kind, node_name } => self
                .with_session(Some("Audio routing updated"), |session| {
                    session.select_audio_node(&kind, &node_name)
                }),
            Command::ReloadEqGraph => self
                .with_session(Some("Equalizer graph reloaded"), |session| {
                    session.reload_eq_graph()
                }),
            Command::SetAutoSleep(minutes) => self
                .with_session(Some("Auto-sleep updated"), |session| {
                    session.set_auto_sleep(minutes)
                }),
            Command::RefreshAudio => self.refresh_audio(),
            Command::SetGameMode(enabled) => {
                self.with_session(None, |session| session.set_game_mode(enabled))
            }
            Command::SetGKey { key, pressed } => {
                self.with_session(None, |session| session.set_g_key(key, pressed))
            }
            Command::SetMKey { key, pressed } => {
                self.with_session(None, |session| session.set_m_key(key, pressed))
            }
            Command::SetPerKeyColor { zone, r, g, b } => {
                self.with_session(None, |session| session.set_per_key_color(zone, r, g, b))
            }
            Command::SetKeyboardBrightness(brightness) => {
                self.with_session(None, |session| session.set_keyboard_brightness(brightness))
            }
            Command::SetKeyboardBacklightMode(automatic) => self.with_session(None, |session| {
                session.set_keyboard_backlight_mode(automatic)
            }),
            Command::SetKeyboardBacklightPowerSave(enabled) => self.with_session(None, |session| {
                session.set_keyboard_backlight_power_save(enabled)
            }),
            Command::SetKeyboardBacklightDuration(seconds) => self.with_session(None, |session| {
                session.set_keyboard_backlight_duration(seconds)
            }),
            Command::SetBrightness(percent) => {
                self.with_session(None, |session| session.set_hardware_brightness(percent))
            }
            Command::RefreshProfiles => self.refresh_profiles(),
            Command::Backup(path) => self.backup(&path),
            Command::Restore(path) => self.restore(&path),
            Command::GetAutomationState | Command::ListRules => self.publish_automation(),
            Command::SetAutomationEnabled(enabled) => {
                let result = self.automation.set_enabled(enabled);
                self.automation_result(result);
            }
            Command::SaveRule(draft) => {
                let result = self.automation.save_rule(draft).map(|_| ());
                self.automation_result(result);
            }
            Command::DeleteRule(id) => {
                let result = self.automation.delete_rule(&id);
                self.automation_result(result);
            }
            Command::SetLiveLightingMode(mode) => {
                let result = self.automation.set_live_lighting_mode(mode);
                self.automation_result(result);
            }
            Command::SetGsiEnabled(enabled) => {
                let result = self.automation.set_gsi_enabled(enabled);
                self.automation_result(result);
            }
            Command::AutomationStatusUpdated => self.publish_automation(),
            Command::AutomationFrameReady => self.apply_automation_frame(),
            Command::AutomationActivateProfile { slot } => self.apply_automation_profile(slot),
            Command::AudioEvents => {}
            Command::BuildDiagnostics => self.build_diagnostics(),
            Command::SystemResumed => self.handle_resume(),
            Command::DevicesChanged => {
                // Debounce bursts of uevents from one plug/unplug sequence.
                self.pending_refresh = Some(Instant::now() + HOTPLUG_DEBOUNCE);
            }
            Command::Shutdown => {}
        }
    }

    /// Suspend/wake recovery: close and reopen the active HID++ session (the
    /// old hidraw handle often times out after sleep), rescan for devices that
    /// reappeared, refresh the snapshot/battery and re-apply persisted lighting
    /// and automation state. Reopening runs `init_lighting`, which restores the
    /// saved zone settings on the fresh handle.
    fn handle_resume(&mut self) {
        if let Some((path, device_index)) = self.active_target.clone()
            && self.session.is_some()
        {
            let token = self.cancel.token();
            self.open_device(&path, device_index, true, token);
        }
        // Give a waking/reconnecting device a fast first retry, then rescan.
        self.retry_delay = Duration::from_secs(1);
        self.next_retry = Instant::now();
        self.refresh_devices(false);
        self.automation.notify_resume();
        if self.session.is_some() {
            self.poll_battery();
            self.sync_automation_device();
            let snapshot = self
                .session
                .as_ref()
                .map(|session| session.snapshot.clone());
            if let Some(snapshot) = snapshot {
                self.emit(Event::Snapshot(snapshot));
            }
        }
        self.publish_automation();
        self.apply_automation_frame();
        self.sync_macro_triggers();
    }

    /// Reopens the currently targeted device after a transport failure or
    /// resume. Returns `true` when a fresh session is open.
    fn reopen_active_session(&mut self, quiet: bool) -> bool {
        let Some((path, device_index)) = self.active_target.clone() else {
            return false;
        };
        let token = self.cancel.token();
        self.open_device(&path, device_index, quiet, token);
        self.session.is_some()
    }

    fn publish_automation(&self) {
        let snapshot = self.automation.snapshot();
        self.emit(Event::Automation(snapshot));
    }

    fn automation_result(&mut self, result: Result<(), String>) {
        self.publish_automation();
        if let Err(err) = result {
            self.toast(format!("Automation: {err}"), true);
        }
    }

    fn sync_automation_device(&self) {
        let state = self
            .session
            .as_ref()
            .map(|session| {
                let snapshot = &session.snapshot;
                let caps = &snapshot.capabilities;
                DeviceState {
                    connected: true,
                    rgb_zones: if caps.supports_rgb() {
                        caps.rgb_zones
                    } else {
                        0
                    },
                    profile_slots: if snapshot.has_onboard_profiles {
                        caps.onboard_profiles
                    } else {
                        0
                    },
                    current_dpi: snapshot.current_dpi,
                }
            })
            .unwrap_or_default();
        self.automation.set_device_state(state);
    }

    fn apply_automation_profile(&mut self, slot: u8) {
        if self.session.is_none() {
            return;
        }
        let result = {
            let session = self.session.as_mut().expect("checked above");
            session
                .activate_profile(slot)
                .map(|()| session.snapshot.clone())
        };
        match result {
            Ok(snapshot) => {
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
            }
            Err(err) => self.toast(format!("Automation: {err}"), true),
        }
    }

    fn apply_automation_frame(&mut self) {
        let Some(frame) = self.automation.take_frame() else {
            return;
        };
        match frame {
            LightingFrame::On(colors) => {
                let applied = self
                    .session
                    .as_mut()
                    .map(|session| session.apply_live_frame(&colors));
                if matches!(applied, Some(Ok(()))) {
                    self.automation_lighting_driven = true;
                }
            }
            LightingFrame::Off => {
                if self.automation_lighting_driven {
                    if let Some(session) = self.session.as_mut() {
                        let _ = session.clear_live_frame();
                    }
                    self.automation_lighting_driven = false;
                }
            }
        }
    }

    /// Restores button assignments that belonged to a deleted macro on the
    /// active profile, using the previous hardware action captured in the
    /// binding entry (or disables the slot when none was recorded).
    fn restore_deleted_macro_bindings(
        &mut self,
        entries: Vec<crate::macro_bindings::MacroBindingEntry>,
    ) {
        let (snapshot, error) = {
            let Some(session) = self.session.as_mut() else {
                return;
            };
            let model_id = session.snapshot.model_id.clone();
            let profile_slot = session.snapshot.active_profile_slot;
            let mut restored = 0usize;
            let mut error = None;
            for entry in entries {
                if entry.model_id != model_id || entry.profile_slot != profile_slot {
                    continue;
                }
                match session.restore_macro_binding(entry.button, entry.layer, entry.previous) {
                    Ok(()) => restored += 1,
                    Err(err) => error = Some(err),
                }
            }
            let snapshot = (restored > 0).then(|| session.snapshot.clone());
            (snapshot, error)
        };
        if let Some(snapshot) = snapshot {
            self.sync_automation_device();
            self.emit(Event::Snapshot(snapshot));
        }
        if let Some(err) = error {
            self.toast(
                format!("Macro deleted, but restoring a button binding failed: {err}"),
                true,
            );
        }
    }

    fn with_session<F>(&mut self, success: Option<&str>, mut operation: F)
    where
        F: FnMut(&mut Session) -> Result<(), String>,
    {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let mut result = {
            let session = self.session.as_mut().expect("checked above");
            operation(session).map(|()| session.snapshot.clone())
        };
        let mut reopen_failed = false;
        // A timed-out or I/O-failed handle (after suspend, a Bluetooth drop or
        // receiver slot reset) is usually dead at the old fd even when the node
        // path is unchanged: reopen the session and retry the operation once.
        if let Err(err) = &result
            && is_transport_failure(err)
        {
            if self.reopen_active_session(true) {
                result = {
                    let session = self.session.as_mut().expect("reopened above");
                    operation(session).map(|()| session.snapshot.clone())
                };
            } else {
                reopen_failed = true;
            }
        }
        match result {
            Ok(snapshot) => {
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
                if let Some(message) = success {
                    self.toast(message, false);
                }
            }
            Err(err) => {
                let cancelled = err == lxhub_hidpp::HidppError::Cancelled.to_string();
                let snapshot = self
                    .session
                    .as_ref()
                    .map(|session| session.snapshot.clone());
                if let Some(snapshot) = snapshot {
                    let device = if !snapshot.device_name.trim().is_empty() {
                        snapshot.device_name.clone()
                    } else {
                        snapshot.model_name.clone()
                    };
                    self.emit(Event::Snapshot(snapshot));
                    if !cancelled {
                        let message = if device.trim().is_empty() {
                            err
                        } else {
                            format!("Device {device}: {err}")
                        };
                        self.toast(message, true);
                    }
                } else if !cancelled && !reopen_failed {
                    self.toast(err, true);
                }
            }
        }
        self.emit(Event::Busy(false));
    }

    fn refresh_profiles(&mut self) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            session.read_all_profiles().map(|profiles| {
                let snapshot = session.snapshot.clone();
                let active = session.snapshot.active_profile_slot;
                (profiles, snapshot, active)
            })
        };
        match result {
            Ok((profiles, snapshot, active)) => {
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
                self.emit(Event::Profiles { profiles, active });
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn import_profile(&mut self, slot: u8, path: &str) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            session.import_profile(slot, path).map(|notes| {
                let profiles = session.read_all_profiles().ok();
                let snapshot = session.snapshot.clone();
                let active = session.snapshot.active_profile_slot;
                (notes, profiles, snapshot, active)
            })
        };
        match result {
            Ok((notes, profiles, snapshot, active)) => {
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
                if let Some(profiles) = profiles {
                    self.emit(Event::Profiles { profiles, active });
                }
                if notes.is_empty() {
                    self.toast("Profile imported", false);
                } else {
                    self.toast(
                        "Profile imported without lighting or button bindings",
                        false,
                    );
                }
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    /// Runs a profile mutation, then pushes the refreshed snapshot and listing.
    fn mutate_profiles<F>(&mut self, success: &str, operation: F)
    where
        F: FnOnce(&mut Session) -> Result<(), String>,
    {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            operation(session).map(|()| {
                let profiles = session.read_all_profiles().ok();
                let snapshot = session.snapshot.clone();
                let active = session.snapshot.active_profile_slot;
                (profiles, snapshot, active)
            })
        };
        match result {
            Ok((profiles, snapshot, active)) => {
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
                if let Some(profiles) = profiles {
                    self.emit(Event::Profiles { profiles, active });
                }
                self.toast(success, false);
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }
}

/// `true` for paths that sysfs discovery is authoritative for. A PTY-backed
/// test session (`/dev/pts/N`) never appears in `/sys/class/hidraw`, so
/// discovery must not treat it as unplugged.
fn is_discovered_transport_path(path: &str) -> bool {
    path.starts_with("/dev/hidraw") || path.starts_with("receiver:")
}

/// Returns `true` when a session error string looks like a stale transport
/// handle (timeout / I/O / busy) that a reopen can recover from.
pub(crate) fn is_transport_failure(error: &str) -> bool {
    TRANSPORT_FAILURE_MARKERS
        .iter()
        .any(|marker| error.contains(marker))
}

/// Filters and orders discovered hidraw nodes for the device switcher.
///
/// HID++ nodes come first so sibling dedup and the default device pick always
/// prefer the HID++ interface. Plain HID nodes are only kept for registry-matched
/// non-mouse devices that have no HID++ sibling (e.g. the G213, the Blue Yeti);
/// mice always require `is_hidpp == true`.
pub(crate) fn collect_device_entries(
    discovered: Vec<HidrawDeviceInfo>,
    registry: Option<&DeviceRegistry>,
) -> Vec<DeviceEntry> {
    collect_entries_with_probe(discovered, registry, &mut |_| Vec::new())
}

/// Expands discovered hidraw nodes into switcher entries. Receiver nodes
/// (`receiver_pids` / known Logitech dongles) are probed via `probe` and yield
/// one entry per online paired slot; direct devices keep their single entry.
pub(crate) fn collect_entries_with_probe<F>(
    mut discovered: Vec<HidrawDeviceInfo>,
    registry: Option<&DeviceRegistry>,
    probe: &mut F,
) -> Vec<DeviceEntry>
where
    F: FnMut(&HidrawDeviceInfo) -> Vec<ReceiverSlot>,
{
    // Stable sort keeps the hidraw name order within each group while moving
    // every HID++ node ahead of its plain HID siblings.
    discovered.sort_by_key(|info| !info.is_hidpp);
    // Product IDs that expose at least one HID++ node. A device with both a
    // plain HID node and a HID++ node keeps only the HID++ node.
    let hidpp_pairs: std::collections::HashSet<(u16, u16)> = discovered
        .iter()
        .filter(|info| info.vendor_id == LOGITECH_VID && info.is_hidpp)
        .map(|info| (info.vendor_id, info.product_id))
        .collect();
    let mut entries = Vec::new();
    for info in discovered {
        if info.vendor_id != LOGITECH_VID {
            continue;
        }
        let path = info.path.display().to_string();
        if receiver_protocol(info.product_id).is_some() {
            // A receiver is not a mouse: HID++ at 0xFF only reaches the dongle.
            // Each paired, online slot becomes its own switcher entry addressed
            // through its slot index. Offline/sleeping slots are skipped so they
            // never block discovery or the remaining slots.
            if !info.is_hidpp || !info.accessible {
                continue;
            }
            for slot in probe(&info).into_iter().filter(|slot| slot.online) {
                let selector = receiver_selector(&path, slot.slot);
                let resolved = registry.and_then(|registry| {
                    registry.resolve(info.vendor_id, info.product_id, slot.name.as_deref())
                });
                let name = resolved
                    .map(|lookup| lookup.device.name.clone())
                    .or_else(|| slot.name.clone())
                    .unwrap_or_else(|| format!("Logitech receiver slot {}", slot.slot));
                let short = resolved
                    .map(|lookup| lookup.device.id.clone())
                    .unwrap_or_else(|| format!("receiver-slot-{}", slot.slot));
                let (category, photo_url) = match resolved {
                    Some(lookup) => (
                        lookup.device.category.as_str().to_string(),
                        crate::assets::thumbnail_url(lookup.device),
                    ),
                    None => ("device".to_string(), None),
                };
                entries.push(DeviceEntry {
                    label: format!(
                        "{selector} · {:04x}:{:04x} · {name}",
                        info.vendor_id, info.product_id
                    ),
                    path: selector,
                    device_index: slot.slot,
                    name,
                    short,
                    accessible: info.accessible,
                    supported: resolved.is_some(),
                    category,
                    photo_url,
                });
            }
            continue;
        }
        // A shared LIGHTSPEED receiver PID matches several models; the real model
        // is resolved from the HID++ device name when the session opens, so the
        // list entry must not claim one model's identity up front.
        let candidates = registry
            .map(|registry| registry.lookup(info.vendor_id, info.product_id))
            .unwrap_or_default();
        let matched = (candidates.len() == 1).then(|| candidates[0]);
        if !info.is_hidpp {
            // Plain HID nodes are only valid for registry-matched non-mouse
            // devices without a HID++ sibling. Mice exposing both nodes must
            // select the HID++ node (e.g. the G502 X's hidraw5/hidraw6 pair).
            if candidates.is_empty()
                || candidates
                    .iter()
                    .any(|lookup| lookup.device.category == DeviceCategory::Mouse)
            {
                continue;
            }
            if hidpp_pairs.contains(&(info.vendor_id, info.product_id)) {
                continue;
            }
        }
        let (label, short, supported) = match matched {
            Some(lookup) => (
                format!(
                    "{path} · {:04x}:{:04x} · {}",
                    info.vendor_id, info.product_id, lookup.device.name
                ),
                lookup.device.id.clone(),
                true,
            ),
            None if !candidates.is_empty() => (
                format!(
                    "{path} · {:04x}:{:04x} · {}",
                    info.vendor_id, info.product_id, info.device_name
                ),
                info.name.clone(),
                true,
            ),
            None => (
                format!(
                    "{path} · {:04x}:{:04x} · {}",
                    info.vendor_id, info.product_id, info.device_name
                ),
                info.name.clone(),
                false,
            ),
        };
        // Switcher metadata: resolve by device name for shared receiver PIDs so
        // each card gets its own category icon and product thumbnail.
        let resolved = registry.and_then(|registry| {
            registry.resolve(info.vendor_id, info.product_id, Some(&info.device_name))
        });
        let name = matched
            .map(|lookup| lookup.device.name.clone())
            .unwrap_or_else(|| {
                let raw = info.device_name.trim();
                if raw.is_empty() {
                    short.clone()
                } else {
                    raw.to_string()
                }
            });
        let (category, photo_url) = match resolved {
            Some(lookup) => (
                lookup.device.category.as_str().to_string(),
                crate::assets::thumbnail_url(lookup.device),
            ),
            None => ("device".to_string(), None),
        };
        entries.push(DeviceEntry {
            path,
            device_index: DEVICE_INDEX_DIRECT,
            name,
            short,
            label,
            accessible: info.accessible,
            supported,
            category,
            photo_url,
        });
    }
    entries
}

impl Worker {
    fn refresh_devices(&mut self, announce: bool) {
        let discovered = discover_devices();
        let entries = collect_entries_with_probe(
            discovered.clone(),
            self.registry.as_ref(),
            &mut |info| {
                lxhub_hidpp::receiver::probe_receiver_path(&info.path, info.product_id)
                    .unwrap_or_default()
            },
        );
        let changed = self.last_devices.as_ref() != Some(&entries);

        // Synthetic test transports (PTY emulators) are not part of sysfs
        // discovery; only real hidraw/receiver paths can be reported missing.
        if self.session.as_ref().is_some_and(|s| {
            is_discovered_transport_path(&s.snapshot.path)
                && !entries.iter().any(|e| e.path == s.snapshot.path)
        }) {
            self.park_session_audio();
            self.session = None;
            self.active_target = None;
            self.sync_automation_device();
            self.emit(Event::Disconnected);
        }
        // Explicit startup/manual refreshes replay the full machine state so a
        // WebView that subscribed after the worker booted still receives it.
        // Periodic ticks retry an unopened accessible device with bounded backoff
        // even when the sysfs node list is unchanged.
        let now = Instant::now();
        let auto = if self.session.is_none() && (announce || changed || now >= self.next_retry) {
            entries
                .iter()
                .find(|entry| entry.accessible && entry.supported)
                .or_else(|| entries.iter().find(|entry| entry.accessible))
                .cloned()
        } else {
            None
        };
        let empty = entries.is_empty();
        let entries_changed = changed || announce;
        if entries_changed {
            self.last_devices = Some(entries);
            self.emit(Event::Devices(
                self.last_devices.clone().unwrap_or_default(),
            ));
        }

        let entries = self.last_devices.take().unwrap_or_default();
        self.ensure_background_audio(&entries, &discovered);
        self.last_devices = Some(entries);

        if let Some(entry) = auto {
            let token = self.cancel.token();
            self.open_device(&entry.path, entry.device_index, !announce, token);
        } else if self.session.is_some() {
            if announce {
                self.reload_visual();
            }
        } else if announce && empty {
            self.toast("No supported Logitech device found", true);
        }
    }

    /// Recomputes the active session's visual metadata from the latest asset
    /// cache and publishes the updated snapshot to the UI.
    fn reload_visual(&mut self) {
        let Some(model_id) = self
            .session
            .as_ref()
            .map(|session| session.snapshot.model_id.clone())
        else {
            return;
        };
        let descriptor = self
            .registry
            .as_ref()
            .and_then(|registry| registry.get(&model_id))
            .cloned();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Some(descriptor) = descriptor {
            crate::session::apply_descriptor_visual(&mut session.snapshot, &descriptor);
        }
        let snapshot = session.snapshot.clone();
        self.sync_automation_device();
        self.emit(Event::Snapshot(snapshot));
        self.ensure_visual_asset();
    }

    /// Starts one background G HUB cache refresh when the active model has no
    /// usable runtime pack. The worker never blocks on network I/O and retries
    /// a model at most once per process (manual Settings refresh remains).
    fn ensure_visual_asset(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let model_id = session.snapshot.model_id.clone();
        if model_id.trim().is_empty() || self.asset_attempts.contains(&model_id) {
            return;
        }
        let Some(descriptor) = self
            .registry
            .as_ref()
            .and_then(|registry| registry.get(&model_id))
            .cloned()
        else {
            return;
        };
        if crate::assets::has_runtime_visual(&descriptor) {
            return;
        }
        self.asset_attempts.insert(model_id.clone());
        let tx = self.cmd_tx.clone();
        let _ = std::thread::Builder::new()
            .name("lxhub-assets".into())
            .spawn(move || {
                let summary = crate::assets::sync(Some(vec![model_id.clone()]), false);
                let success = summary.error.is_none() && summary.failed == 0 && summary.matched > 0;
                if !success {
                    eprintln!(
                        "LX-Hub-Next: automatic asset sync failed for {}: {:?}",
                        model_id,
                        summary.error.or_else(|| summary
                            .devices
                            .iter()
                            .find_map(|device| device.error.clone()))
                    );
                }
                let _ = tx.send(Command::AssetsReady { model_id, success });
            });
    }

    /// Re-probes audio state (battery/mixer) for the active device.
    fn refresh_audio(&mut self) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let (result, snapshot) = {
            let session = self.session.as_mut().expect("checked above");
            (session.refresh_audio(), session.snapshot.clone())
        };
        match result {
            Ok(()) => self.emit(Event::Snapshot(snapshot)),
            Err(err) => {
                self.emit(Event::Snapshot(snapshot));
                self.toast(err, true);
            }
        }
        self.emit(Event::Busy(false));
    }

    fn select_device(&mut self, path: &str, device_index: u8, epoch: u64) {
        // A newer selection already queued supersedes this older request.
        if epoch != self.cancel.epoch() {
            return;
        }
        let token = self.cancel.token_for(epoch);
        self.open_device(path, device_index, false, token);
    }

    fn open_device(&mut self, path: &str, device_index: u8, quiet: bool, cancel: CancelToken) {
        // Park the live audio controller, then close the previous HID handle
        // immediately so the next node can be opened without waiting for a
        // stale read timeout or a lingering kernel handle.
        self.park_session_audio();
        self.session = None;
        self.emit(Event::Busy(true));
        let mut preserved = if self.path_is_audio(path) {
            self.take_parked_audio(path)
        } else {
            None
        };
        let opened = Session::open_with_audio_index(
            path,
            device_index,
            self.registry.as_ref(),
            &mut preserved,
            Some(cancel),
            None,
        );
        match opened {
            Ok(session) => {
                if let Some(audio) = preserved {
                    self.background_audio.insert(path.to_string(), audio);
                }
                let snapshot = session.snapshot.clone();
                let name = snapshot.device_name.clone();
                let has_audio = session.audio.is_some();
                self.session = Some(session);
                self.active_target = Some((path.to_string(), device_index));
                if has_audio {
                    self.sync_audio_watcher();
                }
                self.retry_delay = Duration::from_secs(1);
                self.last_open_error = None;
                self.next_retry = Instant::now() + self.retry_delay;
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
                if !quiet {
                    self.toast(format!("Connected to {name}"), false);
                }
                self.ensure_visual_asset();
            }
            Err(err) => {
                if let Some(audio) = preserved {
                    self.background_audio.insert(path.to_string(), audio);
                }
                self.session = None;
                self.active_target = None;
                if err.cancelled {
                    // Superseded by a newer device selection: stay quiet and
                    // let the queued SelectDevice command open the new device.
                    self.sync_automation_device();
                    self.emit(Event::Disconnected);
                    self.emit(Event::Busy(false));
                    return;
                }
                self.next_retry = Instant::now() + self.retry_delay;
                self.retry_delay = (self.retry_delay * 2).min(Duration::from_secs(30));
                self.sync_automation_device();
                self.emit(Event::Disconnected);
                // A transient failed probe must not spam toasts every retry.
                if !quiet || self.last_open_error.as_deref() != Some(err.message.as_str()) {
                    self.toast(err.message.clone(), true);
                }
                self.last_open_error = Some(err.message);
            }
        }
        self.emit(Event::Busy(false));
    }

    fn backup(&mut self, path: &str) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = backup::write_backup(self.session.as_mut().expect("checked above"), path);
        match result {
            Ok(message) => self.toast(message, false),
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn restore(&mut self, path: &str) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            backup::restore_backup(session, path).map(|message| {
                let profiles = session.read_all_profiles().ok();
                let snapshot = session.snapshot.clone();
                let active = session.snapshot.active_profile_slot;
                (message, snapshot, profiles, active)
            })
        };
        match result {
            Ok((message, snapshot, profiles, active)) => {
                self.sync_automation_device();
                self.emit(Event::Snapshot(snapshot));
                if let Some(profiles) = profiles {
                    self.emit(Event::Profiles { profiles, active });
                }
                self.toast(message, false);
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn build_diagnostics(&mut self) {
        let nodes = discover_devices();
        let total_nodes = nodes.len();
        let hidpp_nodes = nodes
            .iter()
            .filter(|node| node.vendor_id == LOGITECH_VID && node.is_hidpp)
            .count();
        let registry_count = self.registry.as_ref().map(DeviceRegistry::len).unwrap_or(0);
        let features = KNOWN_FEATURES
            .iter()
            .map(|&(id, name)| FeatureLine {
                id,
                name,
                present: self.session.as_ref().is_some_and(|session| {
                    session
                        .device
                        .as_ref()
                        .is_some_and(|device| device.has_feature(id))
                }),
            })
            .collect();
        let input = ReportInput {
            app_version: env!("CARGO_PKG_VERSION"),
            total_nodes,
            hidpp_nodes,
            registry_count,
            device: self.session.as_ref().map(|session| &session.snapshot),
            features,
            profile_sectors: self
                .session
                .as_ref()
                .map(|session| session.sectors.clone())
                .unwrap_or_default(),
            onboard_format: self.session.as_ref().map(|session| {
                (
                    session.profile_format,
                    session.sector_size,
                    session.profile_count,
                )
            }),
        };
        let report = build_report(&input);
        self.emit(Event::Diagnostics(report));
    }
}

#[cfg(test)]
impl Worker {
    /// Test constructor with a live command channel so emitted internal
    /// commands can be observed and `cmd_tx` sends do not fail.
    pub(crate) fn new_test(emitter: Emitter) -> (Self, Receiver<Command>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            Self::new(emitter, tx, CancelSignal::new(), None),
            rx,
        )
    }

    pub(crate) fn open_path_test(&mut self, path: &str) {
        let token = self.cancel.token();
        self.open_device(path, DEVICE_INDEX_DIRECT, true, token);
    }

    pub(crate) fn with_session_test<F>(&mut self, success: Option<&str>, operation: F)
    where
        F: FnMut(&mut Session) -> Result<(), String>,
    {
        self.with_session(success, operation);
    }

    pub(crate) fn resume_test(&mut self) {
        self.handle_resume();
    }

    pub(crate) fn snapshot_test(&self) -> Option<crate::messages::DeviceSnapshot> {
        self.session.as_ref().map(|session| session.snapshot.clone())
    }

    pub(crate) fn active_target_test(&self) -> Option<(String, u8)> {
        self.active_target.clone()
    }

    pub(crate) fn pending_refresh_test(&self) -> Option<Instant> {
        self.pending_refresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use lxhub_core::{AudioCapabilities, DpiRange, KeyboardCapabilities};
    use lxhub_devices::MouseDescriptor;

    fn node(name: &str, pid: u16, is_hidpp: bool, accessible: bool) -> HidrawDeviceInfo {
        HidrawDeviceInfo {
            path: PathBuf::from(format!("/dev/{name}")),
            name: name.to_string(),
            vendor_id: LOGITECH_VID,
            product_id: pid,
            device_name: "Logitech Device".into(),
            is_hidpp,
            accessible,
        }
    }

    fn mouse_descriptor(id: &str, pid: u16) -> MouseDescriptor {
        MouseDescriptor {
            id: id.to_string(),
            name: format!("Mouse {id}"),
            vendor_id: LOGITECH_VID,
            category: DeviceCategory::Mouse,
            usb_pids: vec![pid],
            wireless_pids: vec![],
            receiver_pids: vec![],
            button_count: 11,
            onboard_profiles: 5,
            has_gshift: true,
            has_smartshift: false,
            dpi: DpiRange::new(100, 25600, 50),
            polling_rates: vec![125, 250, 500, 1000],
            rgb_zones: 1,
            has_battery: false,
            profile_format: 4,
            sector_size: 255,
            max_macros: 0,
            visual: None,
            buttons: Vec::new(),
            audio: None,
            keyboard: None,
        }
    }

    fn audio_descriptor(id: &str, pid: u16, category: DeviceCategory) -> MouseDescriptor {
        MouseDescriptor {
            category,
            audio: Some(AudioCapabilities::default()),
            ..mouse_descriptor(id, pid)
        }
    }

    fn keyboard_descriptor(id: &str, pid: u16) -> MouseDescriptor {
        MouseDescriptor {
            category: DeviceCategory::Keyboard,
            keyboard: Some(KeyboardCapabilities::default()),
            rgb_zones: 0,
            has_gshift: false,
            onboard_profiles: 0,
            ..mouse_descriptor(id, pid)
        }
    }

    fn registry_with(devices: Vec<MouseDescriptor>) -> DeviceRegistry {
        let mut registry = DeviceRegistry::new();
        for device in devices {
            registry.insert(device).expect("valid descriptor");
        }
        registry
    }

    #[test]
    fn mouse_prefers_hidpp_node_over_plain_hid_node() {
        let registry = registry_with(vec![mouse_descriptor("g502-x", 0xc099)]);
        let plain = node("hidraw5", 0xc099, false, true);
        let hidpp = node("hidraw6", 0xc099, true, true);

        let entries = collect_device_entries(vec![plain.clone(), hidpp.clone()], Some(&registry));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "/dev/hidraw6");
        assert_eq!(entries[0].short, "g502-x");
        assert!(entries[0].supported);

        // Enumeration order must not change the selected node.
        let reversed = collect_device_entries(vec![hidpp, plain], Some(&registry));
        assert_eq!(reversed.len(), 1);
        assert_eq!(reversed[0].path, "/dev/hidraw6");
    }

    #[test]
    fn mouse_without_hidpp_node_is_excluded() {
        let registry = registry_with(vec![mouse_descriptor("g502-x", 0xc099)]);
        let entries =
            collect_device_entries(vec![node("hidraw5", 0xc099, false, true)], Some(&registry));
        assert!(entries.is_empty());
    }

    #[test]
    fn switcher_entries_carry_name_category_and_thumbnail_fallback() {
        let mut mouse = mouse_descriptor("mouse-a", 0xc099);
        mouse.name = "Logitech G502 X".into();
        let mut headset = audio_descriptor("headset-a", 0x0aba, DeviceCategory::Headset);
        headset.name = "Logitech G PRO X Gaming Headset".into();
        let keyboard = keyboard_descriptor("keyboard-a", 0xc336);
        let registry = registry_with(vec![mouse, headset, keyboard]);

        let mut mouse_node = node("hidraw1", 0xc099, true, true);
        mouse_node.device_name = "Logitech G502 X".into();
        let mut headset_node = node("hidraw2", 0x0aba, false, true);
        headset_node.device_name = "Logitech G PRO X Gaming Headset".into();
        let mut unknown_node = node("hidraw3", 0xbeef, true, true);
        unknown_node.device_name = "Logitech Unsupported".into();

        let entries = collect_device_entries(
            vec![mouse_node, headset_node, unknown_node],
            Some(&registry),
        );
        assert_eq!(entries.len(), 3);

        let mouse_entry = entries
            .iter()
            .find(|entry| entry.path == "/dev/hidraw1")
            .expect("mouse entry");
        assert_eq!(mouse_entry.name, "Logitech G502 X");
        assert_eq!(mouse_entry.short, "mouse-a");
        assert_eq!(mouse_entry.category, "mouse");
        assert_eq!(
            mouse_entry.photo_url, None,
            "no bundled photo, no cache entry"
        );

        let headset_entry = entries
            .iter()
            .find(|entry| entry.path == "/dev/hidraw2")
            .expect("headset entry");
        assert_eq!(headset_entry.name, "Logitech G PRO X Gaming Headset");
        assert_eq!(headset_entry.category, "headset");
        assert_eq!(headset_entry.photo_url, None);

        // Unmatched nodes still expose a card with the generic device icon.
        let unknown_entry = entries
            .iter()
            .find(|entry| entry.path == "/dev/hidraw3")
            .expect("unknown entry");
        assert!(!unknown_entry.supported);
        assert_eq!(unknown_entry.name, "Logitech Unsupported");
        assert_eq!(unknown_entry.category, "device");
        assert_eq!(unknown_entry.photo_url, None);
    }

    #[test]
    fn shared_receiver_pid_expands_online_slots_with_hidpp_names() {
        let mut first = mouse_descriptor("g502x", 0xc547);
        first.receiver_pids = vec![0xc547];
        first.usb_pids = vec![];
        first.wireless_pids = vec![];
        first.name = "Logitech G502 X".into();
        let mut second = mouse_descriptor("g502x-ls", 0xc547);
        second.receiver_pids = vec![0xc547];
        second.usb_pids = vec![];
        second.wireless_pids = vec![];
        second.name = "Logitech G502 X LIGHTSPEED".into();
        let registry = registry_with(vec![first, second]);

        let mut receiver = node("hidraw8", 0xc547, true, true);
        receiver.device_name = "Logitech Receiver".into();
        let entries = collect_entries_with_probe(
            vec![receiver.clone()],
            Some(&registry),
            &mut |_| {
                vec![
                    ReceiverSlot {
                        slot: 1,
                        wpid: 0x4074,
                        kind: 2,
                        encrypted: false,
                        online: true,
                        name: Some("G502 X".into()),
                    },
                    ReceiverSlot {
                        slot: 2,
                        wpid: 0x4099,
                        kind: 2,
                        encrypted: false,
                        online: false,
                        name: Some("G502 X LIGHTSPEED".into()),
                    },
                    ReceiverSlot {
                        slot: 3,
                        wpid: 0x4075,
                        kind: 2,
                        encrypted: false,
                        online: true,
                        name: Some("G502 X LIGHTSPEED".into()),
                    },
                ]
            },
        );
        assert_eq!(entries.len(), 2, "offline slot skipped, base receiver hidden");
        assert_eq!(entries[0].path, "receiver:/dev/hidraw8:1");
        assert_eq!(entries[0].device_index, 1);
        assert_eq!(entries[0].short, "g502x");
        assert_eq!(entries[0].name, "Logitech G502 X");
        assert_eq!(entries[0].category, "mouse");
        assert!(entries[0].supported);
        assert_eq!(entries[1].path, "receiver:/dev/hidraw8:3");
        assert_eq!(entries[1].device_index, 3);
        assert_eq!(entries[1].short, "g502x-ls");
        assert_eq!(entries[1].name, "Logitech G502 X LIGHTSPEED");

        let mut ambiguous = node("hidraw9", 0xc547, true, true);
        ambiguous.device_name = "Logitech Receiver".into();
        let entries = collect_entries_with_probe(
            vec![ambiguous],
            Some(&registry),
            &mut |_| {
                vec![ReceiverSlot {
                    slot: 1,
                    wpid: 0x1234,
                    kind: 2,
                    encrypted: false,
                    online: true,
                    name: Some("Logitech Receiver".into()),
                }]
            },
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "receiver:/dev/hidraw9:1");
        assert_eq!(entries[0].category, "device");
        assert_eq!(entries[0].photo_url, None);
        assert!(!entries[0].supported);
    }

    #[test]
    fn non_hidpp_audio_and_keyboard_nodes_are_kept() {
        let registry = registry_with(vec![
            audio_descriptor("blue-yeti", 0x0ab7, DeviceCategory::Microphone),
            keyboard_descriptor("g213", 0xc336),
        ]);
        let entries = collect_device_entries(
            vec![
                node("hidraw3", 0x0ab7, false, true),
                node("hidraw4", 0xc336, false, true),
            ],
            Some(&registry),
        );
        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .any(|e| e.path == "/dev/hidraw3" && e.short == "blue-yeti" && e.supported)
        );
        assert!(
            entries
                .iter()
                .any(|e| e.path == "/dev/hidraw4" && e.short == "g213" && e.supported)
        );
    }

    #[test]
    fn unmatched_non_hidpp_node_is_excluded() {
        let entries = collect_device_entries(vec![node("hidraw7", 0xbeef, false, true)], None);
        assert!(entries.is_empty());
    }

    fn eq_caps() -> AudioCapabilities {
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

    fn session_with(path: &str, audio: Option<AudioControl>) -> Session {
        use crate::messages::DeviceSnapshot;
        Session {
            device: None,
            battery_caps: None,
            snapshot: DeviceSnapshot {
                path: path.to_string(),
                ..DeviceSnapshot::default()
            },
            profile_format: 0,
            sector_size: 0,
            profile_count: 0,
            sectors: Vec::new(),
            directory: Vec::new(),
            factory_directory: Vec::new(),
            user_directory_present: false,
            active_sector: None,
            active_profile: None,
            active_read_only: false,
            profiles: Vec::new(),
            audio,
            reprog_controls: Vec::new(),
            reprog_button_sources: std::collections::HashMap::new(),
            lighting_info: None,
            lighting_lease: None,
            supported_dpi: Vec::new(),
            per_key_mode: crate::session::PerKeyMode::None,
        }
    }

    #[test]
    fn switching_from_headset_to_mouse_keeps_equalizer_and_live_graph() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut worker = Worker::new(Box::new(|_| {}), tx, CancelSignal::new(), None);
        let mut audio = AudioControl::new(0x0aaa, eq_caps(), false);
        audio.config_dir = None;
        audio.apply_preset("bass").unwrap();
        audio.set_eq_preamp(-4.0, false).unwrap();
        audio.set_eq_band(2, 6).unwrap();
        audio.mark_graph_active_for_test(7);
        assert!(audio.eq_active());
        let expected_gains = audio.eq.gains().to_vec();

        worker.session = Some(session_with("/dev/hidraw0", Some(audio)));
        worker.park_session_audio();
        worker.session = Some(session_with("/dev/hidraw1", None));
        worker.tick_audio();

        let parked = worker
            .background_audio
            .get("/dev/hidraw0")
            .expect("headset audio parked in background");
        assert!(parked.eq_active(), "live filter-chain must stay loaded");
        assert_eq!(parked.eq.gains(), expected_gains.as_slice());
        assert_eq!(parked.profiles.active_id(), "bass");
        assert!(!parked.eq.auto_preamp());
        assert!((parked.eq.effective_preamp_db() + 4.0).abs() < 0.01);

        let mut preserved = worker.take_parked_audio("/dev/hidraw0");
        let reattached = preserved.take().expect("parked controller returned");
        assert!(reattached.eq_active());
        assert_eq!(reattached.eq.gains(), expected_gains.as_slice());
        assert_eq!(reattached.profiles.active_id(), "bass");
        assert!(!reattached.eq.auto_preamp());
        worker.session = Some(session_with("/dev/hidraw0", Some(reattached)));
    }

    #[test]
    fn switching_from_headset_to_mouse_releases_old_session_immediately_and_reports_device() {
        use std::sync::{Arc, Mutex};
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let captured = events.clone();
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut worker = Worker::new(
            Box::new(move |event| captured.lock().unwrap().push(event)),
            tx,
            CancelSignal::new(),
            None,
        );
        let mut audio = AudioControl::new(0x0aaa, eq_caps(), false);
        audio.config_dir = None;
        worker.session = Some(session_with("/dev/hidraw0", Some(audio)));

        let epoch = worker.cancel.advance();
        let mouse_path = "/dev/lxhub-nonexistent-mouse";
        let started = Instant::now();
        worker.select_device(mouse_path, DEVICE_INDEX_DIRECT, epoch);
        let elapsed = started.elapsed();

        assert!(
            worker.session.is_none(),
            "previous headset session/HID handle must be released on switch"
        );
        assert!(
            worker.background_audio.contains_key("/dev/hidraw0"),
            "live headset audio controller stays parked"
        );
        assert!(
            elapsed < Duration::from_millis(250),
            "nonexistent mouse open must fail fast, took {elapsed:?}"
        );
        let events = events.lock().unwrap();
        let toasts: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::Toast { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(toasts.len(), 1, "{events:?}");
        assert!(toasts[0].contains(mouse_path), "{}", toasts[0]);
        assert!(toasts[0].contains("open failed"), "{}", toasts[0]);
        assert!(toasts[0].contains("Unknown device"), "{}", toasts[0]);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Disconnected))
        );
    }

    #[test]
    fn stale_queued_device_selection_is_skipped() {
        use std::sync::{Arc, Mutex};
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let captured = events.clone();
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut worker = Worker::new(
            Box::new(move |event| captured.lock().unwrap().push(event)),
            tx,
            CancelSignal::new(),
            None,
        );
        worker.session = Some(session_with("/dev/hidraw0", None));

        let stale_epoch = worker.cancel.advance();
        worker.cancel.advance(); // newer device click already queued
        worker.select_device("/dev/hidraw1", DEVICE_INDEX_DIRECT, stale_epoch);

        assert!(
            worker.session.is_some(),
            "stale selection must not tear down the active session"
        );
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn transport_failure_detection_matches_stale_handle_errors() {
        assert!(is_transport_failure(
            "HID++ request timed out (feature index 1, function 2)"
        ));
        assert!(is_transport_failure("timed out waiting for a HID++ reply"));
        assert!(is_transport_failure("I/O error: Connection reset by peer"));
        assert!(is_transport_failure("device is busy"));
        assert!(is_transport_failure("Broken pipe"));
        assert!(!is_transport_failure(
            "HID++ error 0x08 for feature index 2 function 1"
        ));
        assert!(!is_transport_failure("unknown action 'nope'"));
        assert!(!is_transport_failure("Permission denied opening /dev/hidraw0"));
    }

    #[test]
    fn missing_active_selector_disconnects_once_and_does_not_duplicate() {
        use std::sync::{Arc, Mutex};
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let captured = events.clone();
        let (mut worker, _rx) = Worker::new_test(Box::new(move |event| {
            captured.lock().unwrap().push(event)
        }));
        let selector = "receiver:/dev/lxhub-missing-receiver:2";
        worker.session = Some(session_with(selector, None));
        worker.active_target = Some((selector.to_string(), 2));

        // First scan sees the receiver slot gone: drop the session once.
        worker.refresh_devices(false);
        assert!(worker.session.is_none());
        assert!(worker.active_target.is_none());
        let disconnects = events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| matches!(event, Event::Disconnected))
            .count();
        assert_eq!(disconnects, 1, "removal must disconnect exactly once");

        // Repeated scans (polling ticks and debounced hotplug refresh) must not
        // emit duplicate disconnect/device events for the same state.
        worker.refresh_devices(false);
        worker.refresh_devices(false);
        let events = events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Disconnected))
                .count(),
            1,
            "repeated refresh must not duplicate removal handling"
        );
    }

    #[test]
    fn hotplug_hint_sets_a_debounced_refresh_deadline() {
        let (mut worker, _rx) = Worker::new_test(Box::new(|_| {}));
        assert!(worker.pending_refresh_test().is_none());
        let before = Instant::now();
        worker.handle(Command::DevicesChanged);
        let deadline = worker
            .pending_refresh_test()
            .expect("hotplug hint schedules a refresh");
        assert!(deadline >= before + HOTPLUG_DEBOUNCE);
        assert!(deadline <= Instant::now() + HOTPLUG_DEBOUNCE);
    }
}

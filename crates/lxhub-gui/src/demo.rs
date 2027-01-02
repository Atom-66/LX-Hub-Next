//! Opt-in virtual demo device for hardware-less previews, screenshots and UI tests.
//!
//! Enabled with `LXHUB_DEMO_DEVICE=<model-id>`; `LXHUB_DEMO_DEVICE=1` selects the
//! default model, Logitech G502 X PLUS (`g502x-plus`). The demo worker never
//! touches `/dev/hidraw*`, Sysfs or PipeWire: it answers the same worker
//! [`Command`] messages as the real HID++ worker and publishes the same
//! [`Event`]s, so the unmodified frontend renders a fully populated, interactive
//! device built from the real TOML descriptor. Values are synthetic demo data.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use lxhub_audio::{AudioNodeKind, DeviceIdentity};
use lxhub_core::{
    BatteryReading, BatteryStatus, ButtonAction, ButtonAssignment, DpiLevel, Key, KeyModifiers,
    KeyboardBinding, LightingConfig, LightingEffect, MediaKey, MouseAction, PollingRate, Profile,
};
use lxhub_devices::DeviceRegistry;

use crate::actions::{macro_triggers_from_bindings, token_to_action};
use crate::audio::AudioControl;
use crate::audio_events::AudioEventWatcher;
use crate::macro_bindings::{MacroBindingEntry, MacroBindingStore, apply_macro_bindings};
use crate::macro_service::{MacroCommand, MacroSender, MacroTrigger};
use crate::messages::{Command, DeviceEntry, DeviceSnapshot, Event};
use crate::worker::{AUDIO_EVENT_DEBOUNCE, AUDIO_POLL_EVENT_DRIVEN, AUDIO_POLL_FALLBACK, Emitter};

/// Retry delay before respawning a lost `pactl subscribe` helper in the demo.
const AUDIO_WATCHER_RETRY: Duration = Duration::from_secs(30);

/// Pseudo path used for the virtual device in the device switcher.
pub const DEMO_PATH: &str = "demo://lxhub-virtual-device";
/// Default model for demo mode: Logitech G502 X PLUS (8-zone RGB, 11 buttons).
pub const DEFAULT_MODEL: &str = "g502x-plus";

/// Spawns the demo worker thread (used instead of the HID++ worker when the
/// `LXHUB_DEMO_DEVICE` environment variable is set).
pub fn spawn_worker(
    rx: Receiver<Command>,
    emitter: Emitter,
    model: String,
    macro_tx: Option<MacroSender>,
) -> Option<JoinHandle<()>> {
    // Forward UI commands onto an internal channel the demo audio watcher can
    // share, so `pactl subscribe` events wake the demo loop exactly like the
    // real worker. The pump exits on Shutdown or when either side closes.
    let (tx, worker_rx) = mpsc::channel::<Command>();
    let forward_tx = tx.clone();
    let _pump = std::thread::Builder::new()
        .name("lxhub-demo-cmd".into())
        .spawn(move || {
            loop {
                match rx.recv() {
                    Ok(command) => {
                        let stop = matches!(command, Command::Shutdown);
                        if forward_tx.send(command).is_err() || stop {
                            break;
                        }
                    }
                    Err(_) => {
                        // UI side gone: stop the demo worker even though its
                        // own sender clone keeps the internal channel open.
                        let _ = forward_tx.send(Command::Shutdown);
                        break;
                    }
                }
            }
        })
        .ok()?;
    std::thread::Builder::new()
        .name("lxhub-demo".into())
        .spawn(move || {
            let mut worker = DemoWorker::new(emitter, model);
            worker.macro_tx = macro_tx;
            worker.run(worker_rx, tx)
        })
        .ok()
}

/// Builds the demo switcher entries: one card per configured model in
/// multi-device mode, or the classic single virtual device otherwise.
fn model_entries(
    registry: &Option<DeviceRegistry>,
    model_ids: &[String],
    multi: bool,
    current_path: &str,
    model_id: &str,
    model_name: &str,
    photo_url: &Option<String>,
) -> Vec<DeviceEntry> {
    if multi {
        let entries: Vec<DeviceEntry> = model_ids
            .iter()
            .filter_map(|id| {
                registry
                    .as_ref()
                    .and_then(|registry| registry.get(id))
                    .map(|descriptor| DeviceEntry {
                        path: format!("demo://lxhub-demo/{id}"),
                        device_index: lxhub_hidpp::DEVICE_INDEX_DIRECT,
                        name: descriptor.name.clone(),
                        short: descriptor.id.clone(),
                        label: format!("demo://lxhub-demo/{id} · demo · {}", descriptor.name),
                        accessible: true,
                        supported: true,
                        category: descriptor.category.as_str().to_string(),
                        photo_url: crate::assets::thumbnail_url(descriptor),
                    })
            })
            .collect();
        if !entries.is_empty() {
            return entries;
        }
    }
    vec![DeviceEntry {
        path: current_path.to_string(),
        device_index: lxhub_hidpp::DEVICE_INDEX_DIRECT,
        name: model_name.to_string(),
        short: model_id.to_string(),
        label: format!("{current_path} · demo · {model_name}"),
        accessible: true,
        supported: true,
        category: registry
            .as_ref()
            .and_then(|registry| registry.get(model_id))
            .map(|descriptor| descriptor.category.as_str().to_string())
            .unwrap_or_else(|| "mouse".to_string()),
        photo_url: photo_url.clone(),
    }]
}

struct DemoWorker {
    emitter: Emitter,
    model_id: String,
    /// Models exposed by the top-bar switcher (single entry by default).
    model_ids: Vec<String>,
    devices: Vec<DeviceEntry>,
    opened: bool,
    snapshot: DeviceSnapshot,
    profiles: Vec<Profile>,
    active: u8,
    max_profiles: u8,
    max_stages: usize,
    /// Real PipeWire-backed audio controller for audio-model demos.
    audio: Option<AudioControl>,
    /// Event-driven sound-server subscriber while an audio controller exists.
    audio_watcher: Option<AudioEventWatcher>,
    next_audio_watcher: Instant,
    demo_sidetone: u8,
    demo_auto_sleep: u8,
    macro_tx: Option<MacroSender>,
    last_macro_triggers: Vec<MacroTrigger>,
    /// Previous hardware actions replaced by macro bindings, keyed by
    /// `(profile index, layer, button)`.
    macro_previous: HashMap<(u8, u8, u8), ButtonAction>,
}

/// On-disk demo profile snapshot so button bindings survive restarts without
/// physical hardware. Only read/written when `LXHUB_DEMO_DEVICE` is set.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DemoProfilesFile {
    #[serde(default = "default_demo_profiles_version")]
    version: u32,
    #[serde(default)]
    model_id: String,
    #[serde(default)]
    active: u8,
    #[serde(default)]
    profiles: Vec<Profile>,
}

fn default_demo_profiles_version() -> u32 {
    1
}

const DEMO_PROFILES_VERSION: u32 = 1;

fn demo_profiles_path() -> Option<PathBuf> {
    std::env::var_os("LXHUB_DEMO_DEVICE")?;
    crate::audio::config_dir().map(|dir| dir.join("demo-profiles.json"))
}

fn load_demo_profiles(path: &Path, model_id: &str) -> Option<(Vec<Profile>, u8)> {
    let bytes = fs::read(path).ok()?;
    let file: DemoProfilesFile = serde_json::from_slice(&bytes).ok()?;
    if file.version != DEMO_PROFILES_VERSION
        || file.model_id != model_id
        || file.profiles.is_empty()
    {
        return None;
    }
    Some((file.profiles, file.active))
}

fn save_demo_profiles(
    path: &Path,
    model_id: &str,
    active: u8,
    profiles: &[Profile],
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }
    let file = DemoProfilesFile {
        version: DEMO_PROFILES_VERSION,
        model_id: model_id.to_string(),
        active,
        profiles: profiles.to_vec(),
    };
    let json = serde_json::to_vec_pretty(&file)
        .map_err(|err| format!("Failed to serialize demo profiles: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|err| format!("Failed to write {}: {err}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|err| format!("Failed to replace {}: {err}", path.display()))
}

impl DemoWorker {
    fn new(emitter: Emitter, model: String) -> Self {
        let models = std::env::var("LXHUB_DEMO_DEVICES")
            .ok()
            .map(|list| {
                list.split(',')
                    .map(|id| id.trim().to_string())
                    .filter(|id| !id.is_empty())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Self::with_models(emitter, model, models)
    }

    fn with_models(emitter: Emitter, model: String, models: Vec<String>) -> Self {
        let registry = DeviceRegistry::load_default().ok();
        let requested = if model.is_empty() {
            DEFAULT_MODEL.to_string()
        } else {
            model
        };
        let find_mouse = |id: &str| {
            registry
                .as_ref()
                .and_then(|registry| registry.get(id))
                .cloned()
        };
        let descriptor = find_mouse(&requested)
            .or_else(|| find_mouse(DEFAULT_MODEL))
            .or_else(|| {
                registry.as_ref().and_then(|registry| {
                    registry
                        .devices()
                        .iter()
                        .find(|d| !d.category.is_audio() && !d.category.is_keyboard())
                        .cloned()
                })
            });

        let has_descriptor = descriptor.is_some();
        let mut capabilities = descriptor
            .as_ref()
            .and_then(|d| d.capabilities().ok())
            .unwrap_or_default();
        let model_id = descriptor
            .as_ref()
            .map(|d| d.id.clone())
            .unwrap_or_else(|| "demo-mouse".into());
        let model_name = descriptor
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "Demo Mouse".into());
        let visual = descriptor
            .as_ref()
            .and_then(crate::assets::effective_visual);
        let button_defs = descriptor
            .as_ref()
            .map(|d| d.buttons.clone())
            .unwrap_or_default();
        let photo_url = visual
            .as_ref()
            .filter(|visual| visual.has_photo())
            .and_then(|visual| visual.photo_url.clone());
        let spots = visual
            .as_ref()
            .filter(|visual| visual.has_photo())
            .map(|visual| {
                let mut all = visual.spots.clone();
                all.extend(visual.side_spots.iter().cloned());
                all
            })
            .unwrap_or_default();

        if !has_descriptor {
            // Without a descriptor the generic demo mouse advertises base mouse
            // features only; descriptor-backed models keep exactly what they declare
            // (no RGB on non-RGB mice, single-slot mice stay single-slot, etc.).
            capabilities.dpi = lxhub_core::DpiRange::new(100, 25600, 50);
            capabilities.polling_rates = vec![
                PollingRate::Hz125,
                PollingRate::Hz250,
                PollingRate::Hz500,
                PollingRate::Hz1000,
            ];
            capabilities.has_smartshift = false;
            capabilities.onboard_profiles = 5;
        }
        if let Some(keyboard) = capabilities.keyboard.as_mut() {
            // Demo keyboards expose the HID++ Backlight2 (0x1982) brightness surface.
            keyboard.has_backlight = capabilities.rgb_zones > 0;
        }
        // Demo lighting devices mimic HID++ 0x8040 BrightnessControl presence.
        capabilities.has_brightness_control = capabilities.rgb_zones > 0;
        let max_profiles = capabilities.onboard_profiles.max(1);
        let connection = match descriptor.as_ref() {
            Some(d) if !d.wireless_pids.is_empty() || !d.receiver_pids.is_empty() => {
                "LIGHTSPEED · demo"
            }
            Some(_) => "USB · demo",
            None => "demo",
        }
        .to_string();

        let profile_spots = profile_spots(&spots, &button_defs);
        let mut profiles = default_profiles(
            &model_id,
            &profile_spots,
            capabilities.has_gshift,
            max_profiles,
        );
        let mut active = 0u8;
        if let Some(path) = demo_profiles_path()
            && let Some((saved, saved_active)) = load_demo_profiles(&path, &model_id)
        {
            profiles = saved;
            active = saved_active.min(profiles.len().saturating_sub(1) as u8);
        }
        let binding_store = MacroBindingStore::load_default();
        for profile in &mut profiles {
            apply_macro_bindings(profile, &binding_store, &model_id, profile.index);
        }

        let mut model_ids = if models.is_empty() {
            vec![model_id.clone()]
        } else {
            models
        };
        if !model_ids.contains(&model_id) {
            model_ids.insert(0, model_id.clone());
        }
        let multi = model_ids.len() > 1;
        let demo_path = if multi {
            format!("demo://lxhub-demo/{model_id}")
        } else {
            DEMO_PATH.to_string()
        };
        let devices = model_entries(
            &registry,
            &model_ids,
            multi,
            &demo_path,
            &model_id,
            &model_name,
            &photo_url,
        );
        if multi {
            debug_assert!(devices.iter().any(|entry| entry.path == demo_path));
        }

        let mut snapshot = DeviceSnapshot {
            path: demo_path,
            device_name: format!("{model_name} (demo)"),
            model_id: model_id.clone(),
            model_name: model_name.clone(),
            connection,
            firmware: "43.01.0007 · 14.02.0000".into(),
            capabilities: capabilities.clone(),
            battery: Some(BatteryReading {
                percent: Some(78),
                status: BatteryStatus::Discharging,
            }),
            battery_text: "78% · discharging".into(),
            photo_url,
            spots,
            visual,
            button_defs,
            smartshift_mode: 0,
            smartshift_threshold: 0,
            has_hi_res_wheel: false,
            has_dpi: true,
            has_report_rate: true,
            has_onboard_profiles: true,
            supports_profile_auto_init: true,
            keyboard_brightness: 100,
            hardware_brightness: 100,
            ..DeviceSnapshot::default()
        };
        if capabilities
            .keyboard
            .as_ref()
            .is_some_and(|keyboard| keyboard.has_backlight)
        {
            snapshot.keyboard_backlight = Some(crate::messages::KeyboardBacklightState {
                enabled: true,
                mode: 3,
                status: 5,
                nb_levels: 8,
                level: 7,
                power_save: false,
                supports_automatic: true,
                supports_level: true,
                supports_power_save: true,
                supports_duration: true,
                duration_seconds: 30,
            });
        }
        if capabilities.rgb_zones > 0 {
            let saved = crate::lighting_store::load_for(&model_id);
            snapshot.lighting = (0..capabilities.rgb_zones)
                .map(|index| crate::messages::LightingZoneState {
                    setting: saved
                        .get(usize::from(index))
                        .map(|setting| setting.clamped())
                        .unwrap_or_else(lxhub_core::ZoneLightingSetting::default_static),
                    supported_effects: vec![0, 1, 2, 3, 4],
                })
                .collect();
        }
        if capabilities
            .keyboard
            .as_ref()
            .is_some_and(|keyboard| keyboard.has_per_key_rgb)
        {
            // Demo keyboards with 0x8081 report a realistic set of present
            // zones (>13 to exercise chunking); the legacy 0x8080 demo model
            // exposes only the whole-keyboard zone 0.
            let legacy = model_id == "g213";
            snapshot.per_key_zones = if legacy {
                vec![0]
            } else {
                (1..=24).collect()
            };
            snapshot.per_key_colors = crate::lighting_store::load_per_key_for(&model_id)
                .into_iter()
                .filter(|(zone, _)| snapshot.per_key_zones.contains(zone))
                .map(|(zone, color)| crate::messages::PerKeyColorState { zone, color })
                .collect();
        }

        let audio = descriptor
            .as_ref()
            .filter(|descriptor| descriptor.category.is_audio())
            .map(|descriptor| {
                let pid = descriptor.usb_pids.first().copied().unwrap_or(0x0aaa);
                let mut control = AudioControl::new(
                    pid,
                    capabilities.audio().copied().unwrap_or_default(),
                    capabilities.has_battery,
                );
                control.set_identity(
                    DeviceIdentity::new(
                        Some(descriptor.vendor_id),
                        Some(pid),
                        vec![model_name.clone(), descriptor.name.clone()],
                    )
                    .with_product_ids(descriptor.usb_pids.clone()),
                );
                let _ = control.refresh_audio_nodes();
                control.load_profiles(&model_id);
                control
            });

        let mut worker = Self {
            emitter,
            model_id,
            model_ids,
            devices,
            opened: false,
            snapshot,
            profiles,
            active,
            max_profiles,
            max_stages: 5,
            audio,
            audio_watcher: None,
            next_audio_watcher: Instant::now(),
            demo_sidetone: 0,
            demo_auto_sleep: 0,
            macro_tx: None,
            last_macro_triggers: Vec::new(),
            macro_previous: HashMap::new(),
        };
        worker.apply_active_profile();
        if let Some(audio) = worker.audio.as_mut() {
            let _ = audio.refresh_audio_nodes();
        }
        worker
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

    fn run(mut self, rx: Receiver<Command>, cmd_tx: Sender<Command>) {
        let interval = Duration::from_secs(60);
        let mut deadline = Instant::now() + interval;
        let mut next_audio = Instant::now() + AUDIO_POLL_FALLBACK;
        // Publish the device list immediately, exactly like the real worker's
        // first `RefreshDevices` (which the UI also sends on startup).
        self.refresh_devices();
        loop {
            let until = if self.audio.is_some() && next_audio < deadline {
                next_audio
            } else {
                deadline
            };
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if now >= deadline {
                        deadline = now + interval;
                    }
                    if self.audio.is_some() && now >= next_audio {
                        self.tick_audio(&cmd_tx);
                        next_audio = Instant::now() + self.audio_poll_interval();
                    }
                }
                Ok(Command::AudioEvents) => {
                    let due = Instant::now() + AUDIO_EVENT_DEBOUNCE;
                    if due < next_audio {
                        next_audio = due;
                    }
                }
                Ok(Command::Shutdown) | Err(_) => return,
                Ok(command) => self.handle(command),
            }
            self.sync_macro_triggers();
        }
    }

    fn sync_macro_triggers(&mut self) {
        let triggers =
            macro_triggers_from_bindings(&self.snapshot.buttons, &self.snapshot.gshift_buttons);
        if triggers == self.last_macro_triggers {
            return;
        }
        self.last_macro_triggers = triggers.clone();
        if let Some(sender) = &self.macro_tx {
            let _ = sender.send(MacroCommand::SetTriggers(triggers));
        }
    }

    fn apply_audio_snapshot(&mut self) {
        if let Some(audio) = self.audio.as_ref() {
            audio.apply_snapshot(&mut self.snapshot);
        }
        // Hardware HID++ sidetone/auto-sleep are synthetic in the demo; keep
        // the values chosen through the UI instead of the controller defaults.
        self.snapshot.sidetone = self.demo_sidetone;
        self.snapshot.auto_sleep_minutes = self.demo_auto_sleep;
    }

    fn audio_snapshot_key(&self) -> String {
        let s = &self.snapshot;
        format!(
            "{:?}|{:?}|{:?}|{:.1}|{}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            s.eq_active,
            s.eq_enabled,
            s.eq_gains,
            s.eq_preamp_db,
            s.eq_auto_preamp,
            s.eq_profiles
                .iter()
                .map(|p| (p.id.clone(), p.name.clone(), p.bands.clone(), p.is_builtin))
                .collect::<Vec<_>>(),
            s.eq_active_profile_id,
            s.sidetone,
            s.mic_gain,
            s.mic_muted,
            s.output_volume,
            s.output_muted,
            s.surround_enabled,
            s.selected_sink,
            s.selected_source,
            s.node_error,
            s.eq_error,
            s.audio_sinks.len(),
            s.audio_sources.len()
        )
    }

    fn tick_audio(&mut self, cmd_tx: &Sender<Command>) {
        if self.audio.is_none() {
            self.audio_watcher = None;
            return;
        }
        self.sync_audio_watcher(cmd_tx);
        let before = self.audio_snapshot_key();
        if let Some(audio) = self.audio.as_mut() {
            let _ = audio.refresh_audio_nodes();
        }
        self.apply_audio_snapshot();
        if self.audio_snapshot_key() != before {
            self.emit(Event::Snapshot(self.snapshot.clone()));
        }
    }

    fn sync_audio_watcher(&mut self, cmd_tx: &Sender<Command>) {
        if self.audio.is_none() {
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
        match AudioEventWatcher::spawn(cmd_tx.clone()) {
            Some(watcher) => self.audio_watcher = Some(watcher),
            None => self.next_audio_watcher = Instant::now() + AUDIO_WATCHER_RETRY,
        }
    }

    fn audio_poll_interval(&mut self) -> Duration {
        if self.audio.is_none() || self.audio_watcher.is_some() {
            return AUDIO_POLL_EVENT_DRIVEN;
        }
        let failing = self
            .audio
            .as_ref()
            .is_some_and(|audio| audio.node_error.is_some());
        if failing {
            AUDIO_POLL_EVENT_DRIVEN
        } else {
            AUDIO_POLL_FALLBACK
        }
    }

    fn with_audio(
        &mut self,
        success: Option<&str>,
        action: impl FnOnce(&mut AudioControl) -> Result<(), String>,
    ) {
        let Some(audio) = self.audio.as_mut() else {
            self.toast("this demo model has no audio controls", true);
            return;
        };
        let result = action(audio);
        self.apply_audio_snapshot();
        self.emit(Event::Snapshot(self.snapshot.clone()));
        match result {
            Ok(()) => {
                if let Some(message) = success {
                    self.toast(message, false);
                }
            }
            Err(error) => self.toast(error, true),
        }
    }

    fn refresh_devices(&mut self) {
        self.emit(Event::Devices(self.devices.clone()));
        if !self.opened {
            self.open();
        }
        self.sync_macro_triggers();
    }

    fn open(&mut self) {
        self.opened = true;
        self.emit(Event::Busy(true));
        self.apply_active_profile();
        if let Some(audio) = self.audio.as_mut() {
            let _ = audio.refresh_audio_nodes();
        }
        self.apply_audio_snapshot();
        self.emit(Event::Snapshot(self.snapshot.clone()));
        self.emit(Event::Profiles {
            profiles: self.profiles.clone(),
            active: self.active,
        });
        self.emit(Event::Busy(false));
        self.sync_macro_triggers();
    }

    fn active_profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.index == self.active)
    }

    fn active_profile_mut(&mut self) -> Option<&mut Profile> {
        let active = self.active;
        self.profiles.iter_mut().find(|p| p.index == active)
    }

    /// Mirrors the active profile into the snapshot (stages, bindings, rate).
    fn apply_active_profile(&mut self) {
        let Some(profile) = self.active_profile().cloned() else {
            return;
        };
        self.snapshot.active_profile_slot = self.active;
        self.snapshot.active_profile_name = profile.name.clone();
        self.snapshot.active_stage = profile.active_dpi;
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        self.snapshot.current_rate = profile.polling_rate;
        if let Some(level) = profile.dpi_levels.get(usize::from(profile.active_dpi)) {
            self.snapshot.current_dpi = level.x;
        }
    }

    fn publish_profiles(&mut self) {
        self.apply_active_profile();
        self.emit(Event::Profiles {
            profiles: self.profiles.clone(),
            active: self.active,
        });
        self.sync_macro_triggers();
    }

    fn publish_both(&mut self) {
        self.apply_active_profile();
        let snapshot = self.snapshot.clone();
        let profiles = self.profiles.clone();
        let active = self.active;
        self.emit(Event::Profiles { profiles, active });
        self.emit(Event::Snapshot(snapshot));
        self.sync_macro_triggers();
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Shutdown => {}
            Command::RefreshDevices => {
                // The UI sends RefreshDevices on startup (and after device
                // switches); re-publish the full demo device state every time
                // so a late listener always receives devices, snapshot and
                // profiles in a deterministic order.
                self.opened = false;
                self.refresh_devices();
            }
            Command::SelectDevice { path, .. } => {
                if let Some(target) = self
                    .devices
                    .iter()
                    .find(|entry| entry.path == path && entry.short != self.model_id)
                    .map(|entry| entry.short.clone())
                {
                    let models = self.model_ids.clone();
                    let macro_tx = self.macro_tx.clone();
                    let emitter = std::mem::replace(&mut self.emitter, Box::new(|_| {}));
                    *self = DemoWorker::with_models(emitter, target, models);
                    self.macro_tx = macro_tx;
                    self.last_macro_triggers.clear();
                }
                self.opened = false;
                self.refresh_devices();
            }
            Command::AssetsReady { .. } | Command::AudioEvents => {}
            Command::SetDpi(dpi) => {
                let dpi = clamp_dpi(self.snapshot.capabilities.dpi, dpi);
                self.snapshot.current_dpi = dpi;
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetActiveStage(index) => {
                let Some(profile) = self.active_profile_mut() else {
                    return;
                };
                if usize::from(index) < profile.dpi_levels.len() {
                    profile.active_dpi = index;
                }
                self.publish_both();
            }
            Command::EditStageDpi { stage, dpi } => {
                let dpi = clamp_dpi(self.snapshot.capabilities.dpi, dpi);
                let Some(profile) = self.active_profile_mut() else {
                    return;
                };
                if let Some(level) = profile.dpi_levels.get_mut(usize::from(stage)) {
                    level.x = dpi;
                    level.y = dpi;
                }
                self.publish_both();
            }
            Command::AddDpiLevel => {
                let active = self.active;
                let max_stages = self.max_stages;
                let range = self.snapshot.capabilities.dpi;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active)
                    && profile.dpi_levels.len() < max_stages
                {
                    let last = profile
                        .dpi_levels
                        .last()
                        .map(|level| level.x)
                        .unwrap_or(800);
                    let next = clamp_dpi(range, last.saturating_mul(2).max(last + 100));
                    profile.dpi_levels.push(DpiLevel::uniform(next));
                    profile.active_dpi = (profile.dpi_levels.len() - 1) as u8;
                }
                self.publish_both();
            }
            Command::RemoveDpiLevel { index } => {
                let active = self.active;
                let mut changed = false;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active)
                    && profile.dpi_levels.len() > 1
                    && usize::from(index) < profile.dpi_levels.len()
                {
                    profile.dpi_levels.remove(usize::from(index));
                    if usize::from(profile.active_dpi) >= profile.dpi_levels.len() {
                        profile.active_dpi = (profile.dpi_levels.len() - 1) as u8;
                    }
                    changed = true;
                }
                if changed {
                    self.publish_both();
                }
            }
            Command::ResetDpiLevels => {
                let defaults = self.default_profiles();
                let active = self.active;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active)
                    && let Some(source) = defaults.get(usize::from(active))
                {
                    profile.dpi_levels = source.dpi_levels.clone();
                    profile.active_dpi = 0;
                }
                self.publish_both();
            }
            Command::SetRate(rate) => {
                if !self.snapshot.capabilities.polling_rates.contains(&rate) {
                    return;
                }
                if let Some(profile) = self.active_profile_mut() {
                    profile.polling_rate = rate;
                }
                self.snapshot.current_rate = rate;
                self.publish_profiles();
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::AssignAction {
                button,
                layer,
                token,
            } => {
                let Some(action) = token_to_action(&token) else {
                    self.toast(format!("Unknown action token: {token}"), true);
                    return;
                };
                self.assign(button, layer, action);
            }
            Command::AssignKeybind {
                button,
                layer,
                binding,
            } => {
                self.assign(button, layer, ButtonAction::Keyboard(binding));
            }
            Command::UnassignMacro { button, layer } => {
                let key = (self.active, layer, button);
                let store = MacroBindingStore::load_default();
                let previous = store
                    .get(&self.model_id, self.active, button, layer)
                    .and_then(|entry| entry.previous.clone())
                    .or_else(|| self.macro_previous.remove(&key))
                    .unwrap_or(ButtonAction::Disabled);
                self.assign(button, layer, previous);
            }
            Command::RestoreDeletedMacroBindings { entries } => {
                let active = self.active;
                let model_id = self.model_id.clone();
                let mut changed = false;
                for entry in entries {
                    if entry.model_id != model_id || entry.profile_slot != active {
                        continue;
                    }
                    let key = (active, entry.layer, entry.button);
                    let previous = entry
                        .previous
                        .clone()
                        .or_else(|| self.macro_previous.remove(&key))
                        .unwrap_or(ButtonAction::Disabled);
                    self.macro_previous.remove(&key);
                    let Some(profile) = self
                        .profiles
                        .iter_mut()
                        .find(|profile| profile.index == active)
                    else {
                        continue;
                    };
                    let list = if entry.layer == 1 {
                        &mut profile.gshift_buttons
                    } else {
                        &mut profile.buttons
                    };
                    if let Some(existing) = list.iter_mut().find(|b| b.button == entry.button) {
                        existing.action = previous;
                    } else {
                        list.push(ButtonAssignment::new(entry.button, previous));
                        list.sort_by_key(|assignment| assignment.button);
                    }
                    changed = true;
                }
                if changed {
                    self.persist_demo_profiles();
                    self.publish_both();
                }
            }
            Command::ActivateProfile(slot) => {
                if self.profiles.iter().any(|p| p.index == slot) {
                    self.active = slot;
                    self.persist_demo_profiles();
                    self.publish_both();
                }
            }
            Command::CreateProfile(name) => {
                if let Some(slot) = (0..self.max_profiles)
                    .find(|slot| !self.profiles.iter().any(|p| p.index == *slot))
                {
                    let base = self.default_profiles();
                    let mut profile = base.first().cloned().unwrap_or_default();
                    profile.index = slot;
                    profile.name = if name.trim().is_empty() {
                        format!("Profile {}", slot + 1)
                    } else {
                        name.trim().to_string()
                    };
                    profile.active_dpi = 0;
                    self.profiles.push(profile);
                    self.profiles.sort_by_key(|p| p.index);
                    self.active = slot;
                    self.publish_both();
                    self.toast("Profile created", false);
                } else {
                    self.toast("All onboard profile slots are in use", true);
                }
            }
            Command::DeleteProfile { slot } => {
                if self.profiles.len() <= 1 {
                    self.toast("At least one profile must remain", true);
                    return;
                }
                self.profiles.retain(|p| p.index != slot);
                if self.active == slot {
                    self.active = self.profiles.first().map(|p| p.index).unwrap_or(0);
                }
                self.publish_both();
                self.toast("Profile deleted", false);
            }
            Command::CopyProfile { source, target } => {
                let Some(mut copy) = self.profiles.iter().find(|p| p.index == source).cloned()
                else {
                    return;
                };
                copy.index = target;
                copy.name = format!("{} (copy)", copy.name);
                self.profiles.retain(|p| p.index != target);
                self.profiles.push(copy);
                self.profiles.sort_by_key(|p| p.index);
                self.publish_both();
                self.toast("Profile copied", false);
            }
            Command::InitProfile { slot } => {
                if slot >= self.max_profiles {
                    return;
                }
                let base = self.default_profiles();
                let mut profile = base.first().cloned().unwrap_or_default();
                profile.index = slot;
                profile.name = format!("Profile {}", slot + 1);
                self.profiles.retain(|p| p.index != slot);
                self.profiles.push(profile);
                self.profiles.sort_by_key(|p| p.index);
                self.publish_both();
                self.toast("Profile initialized", false);
            }
            Command::RestoreDefaultProfiles => {
                self.profiles = self.default_profiles();
                self.active = 0;
                self.publish_both();
                self.toast("Default profiles restored", false);
            }
            Command::RefreshProfiles => self.publish_profiles(),
            Command::Backup(_)
            | Command::Restore(_)
            | Command::ExportProfile { .. }
            | Command::ImportProfile { .. } => {
                self.toast("Profile files are not written by the demo device", false);
            }
            Command::SetSmartShift { mode, threshold } => {
                self.snapshot.smartshift_mode = mode.min(2);
                self.snapshot.smartshift_threshold = threshold.min(50);
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetWheelMode { hi_res, inverted } => {
                self.snapshot.wheel_hi_res = hi_res;
                self.snapshot.wheel_inverted = inverted;
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetKeyboardBrightness(brightness) => {
                let percent = brightness.min(100);
                let Some(backlight) = self.snapshot.keyboard_backlight.as_mut() else {
                    self.toast("this keyboard has no adjustable backlight", true);
                    return;
                };
                backlight.enabled = true;
                backlight.mode = 3;
                backlight.level =
                    lxhub_hidpp::features::backlight::percentage_to_level(percent, backlight.nb_levels);
                self.snapshot.keyboard_brightness =
                    lxhub_hidpp::features::backlight::level_to_percentage(
                        backlight.level,
                        backlight.nb_levels,
                    );
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetKeyboardBacklightMode(automatic) => {
                let Some(backlight) = self.snapshot.keyboard_backlight.as_mut() else {
                    self.toast("this keyboard has no adjustable backlight", true);
                    return;
                };
                if !backlight.supports_automatic {
                    self.toast("this keyboard does not support automatic backlight mode", true);
                } else {
                    backlight.mode = if automatic { 1 } else { 3 };
                    self.emit(Event::Snapshot(self.snapshot.clone()));
                }
            }
            Command::SetKeyboardBacklightPowerSave(enabled) => {
                let Some(backlight) = self.snapshot.keyboard_backlight.as_mut() else {
                    self.toast("this keyboard has no adjustable backlight", true);
                    return;
                };
                if !backlight.supports_power_save {
                    self.toast("this keyboard does not support backlight power saving", true);
                } else {
                    backlight.power_save = enabled;
                    self.emit(Event::Snapshot(self.snapshot.clone()));
                }
            }
            Command::SetKeyboardBacklightDuration(seconds) => {
                let Some(backlight) = self.snapshot.keyboard_backlight.as_mut() else {
                    self.toast("this keyboard has no adjustable backlight", true);
                    return;
                };
                if lxhub_hidpp::features::backlight::duration_to_units(seconds).is_err() {
                    self.toast("backlight duration must be a multiple of 5 seconds, up to 2 hours", true);
                } else if !backlight.supports_duration {
                    self.toast("this keyboard does not support backlight timers", true);
                } else {
                    backlight.duration_seconds = seconds;
                    self.emit(Event::Snapshot(self.snapshot.clone()));
                }
            }
            Command::SetBrightness(percent) => {
                if !self.snapshot.capabilities.has_brightness_control {
                    self.toast("this device has no HID++ brightness control", true);
                } else {
                    self.snapshot.hardware_brightness = percent.min(100);
                    self.emit(Event::Snapshot(self.snapshot.clone()));
                }
            }
            Command::SetPerKeyColor { zone, r, g, b } => {
                let keyboard_capable = self
                    .snapshot
                    .capabilities
                    .keyboard()
                    .is_some_and(|keyboard| keyboard.has_per_key_rgb);
                if !keyboard_capable {
                    self.toast("this keyboard has no per-key RGB controller", true);
                } else if !self.snapshot.per_key_zones.contains(&zone) {
                    self.toast(
                        format!("per-key zone {zone} is not present on this keyboard"),
                        true,
                    );
                } else {
                    let color = lxhub_core::RgbColor::new(r, g, b);
                    if let Some(existing) = self
                        .snapshot
                        .per_key_colors
                        .iter_mut()
                        .find(|entry| entry.zone == zone)
                    {
                        existing.color = color;
                    } else {
                        self.snapshot
                            .per_key_colors
                            .push(crate::messages::PerKeyColorState { zone, color });
                        self.snapshot.per_key_colors.sort_by_key(|entry| entry.zone);
                    }
                    if let Err(err) =
                        crate::lighting_store::save_per_key_color(&self.model_id, zone, color)
                    {
                        self.toast(
                            format!("per-key color applied, but saving settings failed: {err}"),
                            true,
                        );
                    } else {
                        self.emit(Event::Snapshot(self.snapshot.clone()));
                        self.toast("Per-key color applied to demo device", false);
                    }
                }
            }
            Command::ApplyLighting {
                zone,
                kind,
                rgb,
                brightness,
                period_ms,
            } => {
                let zones = self.snapshot.capabilities.rgb_zones;
                if zones == 0 {
                    self.toast("this model has no RGB lighting", true);
                } else if zone >= zones {
                    self.toast(
                        format!("zone {} is not present on this model", zone + 1),
                        true,
                    );
                } else {
                    let setting = lxhub_core::ZoneLightingSetting::new(
                        kind.min(4),
                        lxhub_core::RgbColor::new(rgb.0, rgb.1, rgb.2),
                        brightness.min(100),
                        period_ms,
                    )
                    .clamped();
                    if self.snapshot.lighting.len() != usize::from(zones) {
                        self.snapshot.lighting = (0..zones)
                            .map(|_| crate::messages::LightingZoneState {
                                setting: lxhub_core::ZoneLightingSetting::default_static(),
                                supported_effects: vec![0, 1, 2, 3, 4],
                            })
                            .collect();
                    }
                    let index = usize::from(zone);
                    self.snapshot.lighting[index].setting = setting;
                    if self.snapshot.capabilities.has_brightness_control {
                        self.snapshot.hardware_brightness = setting.brightness;
                    }
                    let settings: Vec<lxhub_core::ZoneLightingSetting> = self
                        .snapshot
                        .lighting
                        .iter()
                        .map(|state| state.setting)
                        .collect();
                    if let Err(err) = crate::lighting_store::save_for(&self.model_id, &settings) {
                        self.toast(
                            format!("lighting applied, but saving settings failed: {err}"),
                            true,
                        );
                    } else {
                        self.emit(Event::Snapshot(self.snapshot.clone()));
                        self.toast("Lighting applied to demo device", false);
                    }
                }
            }
            Command::RefreshAudio => {
                if let Some(audio) = self.audio.as_mut() {
                    let _ = audio.refresh_audio_nodes();
                }
                self.apply_audio_snapshot();
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetEqEnabled(enabled) => self.with_audio(
                Some(if enabled {
                    "Equalizer enabled"
                } else {
                    "Equalizer disabled"
                }),
                |audio| audio.set_eq_enabled(enabled),
            ),
            Command::SetEqBand { band, gain_db } => {
                self.with_audio(None, |audio| audio.set_eq_band(band, gain_db).map(|_| ()))
            }
            Command::SetEqPreamp {
                preamp_db,
                auto_preamp,
            } => self.with_audio(None, |audio| audio.set_eq_preamp(preamp_db, auto_preamp)),
            Command::ApplyEqPreset(name) => self
                .with_audio(Some("Equalizer preset applied"), |audio| {
                    audio.apply_preset(&name)
                }),
            Command::SaveEqProfile { name, bands } => self
                .with_audio(Some("EQ profile saved"), |audio| {
                    audio.save_eq_profile(&name, &bands).map(|_| ())
                }),
            Command::UpdateEqProfile { id, name, bands } => self
                .with_audio(Some("EQ profile updated"), |audio| {
                    audio.update_eq_profile(&id, &name, &bands)
                }),
            Command::DeleteEqProfile { id } => self
                .with_audio(Some("EQ profile deleted"), |audio| {
                    audio.delete_eq_profile(&id)
                }),
            Command::ApplyEqProfile { id } => self
                .with_audio(Some("EQ profile applied"), |audio| {
                    audio.apply_eq_profile(&id)
                }),
            Command::ResetEqProfile { id } => self.with_audio(Some("EQ profile reset"), |audio| {
                audio.reset_eq_profile(&id)
            }),
            Command::RestoreDefaultEqProfiles => self
                .with_audio(Some("Default EQ profiles restored"), |audio| {
                    audio.restore_default_eq_profiles()
                }),
            Command::SetMicGain(percent) => self
                .with_audio(Some("Microphone gain updated"), |audio| {
                    audio.set_mic_gain(percent)
                }),
            Command::SetMicMute(muted) => self
                .with_audio(Some("Microphone state updated"), |audio| {
                    audio.set_mic_mute(muted)
                }),
            Command::SetOutputVolume(percent) => self
                .with_audio(Some("Playback volume updated"), |audio| {
                    audio.set_output_volume(percent)
                }),
            Command::SetOutputMute(muted) => self
                .with_audio(Some("Playback state updated"), |audio| {
                    audio.set_output_mute(muted)
                }),
            Command::SetSurround(enabled) => self.with_audio(Some("Surround updated"), |audio| {
                audio.set_surround(enabled)
            }),
            Command::RefreshAudioNodes => self.with_audio(Some("Audio nodes refreshed"), |audio| {
                audio.refresh_audio_nodes()
            }),
            Command::SelectAudioNode { kind, node_name } => {
                self.with_audio(Some("Audio routing updated"), |audio| {
                    let kind = AudioNodeKind::from_str(&kind)
                        .ok_or_else(|| "audio node kind must be 'sink' or 'source'".to_string())?;
                    audio.select_audio_node(kind, &node_name)
                })
            }
            Command::ReloadEqGraph => self.with_audio(Some("Equalizer graph reloaded"), |audio| {
                audio.reload_eq_graph()
            }),
            Command::SetSidetone(level) => {
                if self.audio.is_some()
                    && self
                        .snapshot
                        .capabilities
                        .audio()
                        .is_some_and(|caps| caps.has_sidetone)
                {
                    self.demo_sidetone = level.min(100);
                    self.snapshot.sidetone = self.demo_sidetone;
                    self.toast("Sidetone updated", false);
                    self.emit(Event::Snapshot(self.snapshot.clone()));
                } else {
                    self.toast("this model has no sidetone control", true);
                }
            }
            Command::SetAutoSleep(minutes) => {
                if self.audio.is_some()
                    && self
                        .snapshot
                        .capabilities
                        .audio()
                        .is_some_and(|caps| caps.has_auto_sleep)
                {
                    self.demo_auto_sleep = minutes.min(60);
                    self.snapshot.auto_sleep_minutes = self.demo_auto_sleep;
                    self.toast("Auto-sleep updated", false);
                    self.emit(Event::Snapshot(self.snapshot.clone()));
                } else {
                    self.toast("this model has no auto-sleep control", true);
                }
            }
            Command::BuildDiagnostics => {
                let text = format!(
                    "LX-Hub-Next demo device report\nmodel: {} ({})\nconnection: virtual demo transport\nfirmware: {}\nprofiles: {} / {} slots\nDPI stages: {}\npolling rates: {}\n",
                    self.snapshot.model_name,
                    self.model_id,
                    self.snapshot.firmware,
                    self.profiles.len(),
                    self.max_profiles,
                    self.snapshot.dpi_stages.len(),
                    self.snapshot
                        .capabilities
                        .polling_rates
                        .iter()
                        .map(|r| r.as_hz().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                self.emit(Event::Diagnostics(text));
            }
            // Audio, keyboard, automation and macro commands are outside the mouse demo surface.
            _ => {}
        }
    }

    fn assign(&mut self, button: u8, layer: u8, action: ButtonAction) {
        let active = self.active;
        let key = (active, layer, button);
        let macro_id = match &action {
            ButtonAction::Macro(id) => Some(id.clone()),
            _ => None,
        };
        let is_macro_binding = macro_id.is_some();
        let store = MacroBindingStore::load_default();
        let stored_previous = store
            .get(&self.model_id, active, button, layer)
            .and_then(|entry| entry.previous.clone());
        let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active) else {
            return;
        };
        let list = if layer == 1 {
            &mut profile.gshift_buttons
        } else {
            &mut profile.buttons
        };
        let previous_action = list
            .iter()
            .find(|b| b.button == button)
            .map(|b| b.action.clone());
        let previous = if macro_id.is_some() {
            stored_previous
                .or_else(|| self.macro_previous.get(&key).cloned())
                .or_else(|| {
                    previous_action
                        .clone()
                        .filter(|current| !matches!(current, ButtonAction::Macro(_)))
                })
        } else {
            None
        };
        if macro_id.is_some() {
            if let Some(previous) = previous.clone() {
                self.macro_previous.insert(key, previous);
            }
        } else {
            self.macro_previous.remove(&key);
        }
        if let Some(existing) = list.iter_mut().find(|b| b.button == button) {
            existing.action = action;
        } else {
            list.push(ButtonAssignment::new(button, action));
        }
        let mut store = store;
        if let Some(id) = macro_id {
            store.set(MacroBindingEntry {
                model_id: self.model_id.clone(),
                profile_slot: active,
                button,
                layer,
                macro_id: id,
                previous,
            });
        } else {
            store.remove(&self.model_id, active, button, layer);
        }
        if let Err(err) = store.save_default() {
            self.toast(format!("Could not save macro binding: {err}"), true);
        }
        self.persist_demo_profiles();
        self.publish_profiles();
        let snapshot = self.snapshot.clone();
        self.emit(Event::Snapshot(snapshot));
        self.toast(
            if is_macro_binding {
                "Assigned and saved"
            } else {
                "Button binding saved"
            },
            false,
        );
    }

    fn persist_demo_profiles(&self) {
        let Some(path) = demo_profiles_path() else {
            return;
        };
        if let Err(err) = save_demo_profiles(&path, &self.model_id, self.active, &self.profiles) {
            self.toast(format!("Could not save demo profiles: {err}"), true);
        }
    }
}

fn clamp_dpi(range: lxhub_core::DpiRange, dpi: u16) -> u16 {
    let min = range.min.max(100);
    let max = range.max.max(min);
    let step = range.step.max(1);
    let clamped = dpi.clamp(min, max);
    let snapped = min + ((clamped - min) / step) * step;
    snapped.min(max)
}

impl DemoWorker {
    fn default_profiles(&self) -> Vec<Profile> {
        let spots = profile_spots(&self.snapshot.spots, &self.snapshot.button_defs);
        default_profiles(
            &self.model_id,
            &spots,
            self.snapshot.capabilities.has_gshift,
            self.max_profiles,
        )
    }
}

/// Physical button labels used to build demo profiles: photo hotspots when a
/// verified asset exists, otherwise the descriptor's button inventory.
fn profile_spots(
    spots: &[lxhub_devices::ButtonSpotDef],
    defs: &[lxhub_devices::ButtonDef],
) -> Vec<lxhub_devices::ButtonSpotDef> {
    if !spots.is_empty() {
        return spots.to_vec();
    }
    defs.iter()
        .map(|def| lxhub_devices::ButtonSpotDef {
            button: def.button,
            label: def.label.clone(),
            x: 0.0,
            y: 0.0,
            side: def.side,
            polygon: Vec::new(),
            badge: None,
        })
        .collect()
}

/// Factory-style profiles for the demo device, derived from the model's
/// declared button labels so every supported mouse previews a sensible
/// per-model layout instead of a hardcoded 11-button table. Up to three
/// profiles are populated; single-slot models only get their one slot.
fn default_profiles(
    model_id: &str,
    spots: &[lxhub_devices::ButtonSpotDef],
    has_gshift: bool,
    max_profiles: u8,
) -> Vec<Profile> {
    let _ = model_id;
    let dpi_default = |dpi: u16| DpiLevel::uniform(dpi);

    let mut primary = Vec::new();
    let mut shifted = Vec::new();
    for spot in spots {
        // Only include button slots the descriptor declares.
        let button = spot.button;
        let action = match spot.label.as_str() {
            "Left Click" => ButtonAction::Mouse(MouseAction::Left),
            "Right Click" => ButtonAction::Mouse(MouseAction::Right),
            "Wheel Click" | "Wheel" | "Middle Click" => ButtonAction::Mouse(MouseAction::Middle),
            "Back" => ButtonAction::Mouse(MouseAction::Back),
            "Forward" => ButtonAction::Mouse(MouseAction::Forward),
            "DPI Shift" => {
                if has_gshift {
                    ButtonAction::GShift
                } else {
                    ButtonAction::Mouse(MouseAction::DpiShift)
                }
            }
            "DPI Up" => ButtonAction::Mouse(MouseAction::DpiUp),
            "DPI Down" => ButtonAction::Mouse(MouseAction::DpiDown),
            "DPI Button" | "DPI Cycle" | "Speed Switch" => {
                ButtonAction::Mouse(MouseAction::DpiCycle)
            }
            "Profile Cycle" => ButtonAction::Mouse(MouseAction::ProfileCycleUp),
            "Tilt Left" | "Scroll Left" => ButtonAction::Mouse(MouseAction::ScrollLeft),
            "Tilt Right" | "Scroll Right" => ButtonAction::Mouse(MouseAction::ScrollRight),
            "Scroll Down" => ButtonAction::Mouse(MouseAction::ScrollDown),
            "Scroll Up" => ButtonAction::Mouse(MouseAction::ScrollUp),
            "Mode Shift" => ButtonAction::Mouse(MouseAction::ScrollModeToggle),
            "Gesture" => ButtonAction::Mouse(MouseAction::ProfileCycleDown),
            "Side Button 1" => ButtonAction::Mouse(MouseAction::DpiShift),
            "Side Button 4" => ButtonAction::Mouse(MouseAction::ProfileCycleUp),
            "Side Button 5" => ButtonAction::Media(MediaKey::Previous),
            "Side Button 6" => ButtonAction::Media(MediaKey::Next),
            "Right Back" => ButtonAction::Mouse(MouseAction::Back),
            "Right Front" => ButtonAction::Mouse(MouseAction::Forward),
            _ => ButtonAction::Mouse(MouseAction::DpiCycle),
        };
        primary.push(ButtonAssignment::new(button, action));
        let shifted_action = match spot.label.as_str() {
            "Wheel Click" | "Wheel" | "Middle Click" => ButtonAction::Media(MediaKey::PlayPause),
            "Back" | "Right Back" => ButtonAction::Media(MediaKey::Previous),
            "Forward" | "Right Front" => ButtonAction::Media(MediaKey::Next),
            "DPI Up" | "Profile Cycle" => ButtonAction::Mouse(MouseAction::ProfileCycleUp),
            "DPI Down" | "DPI Shift" => ButtonAction::Mouse(MouseAction::ProfileCycleDown),
            _ => ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::new(true, true, false, false),
                Key::C,
            )),
        };
        shifted.push(ButtonAssignment::new(button, shifted_action));
    }
    if has_gshift && !primary.iter().any(|b| b.action == ButtonAction::GShift) {
        // Mice without a dedicated "DPI Shift" label still expose G-Shift on the
        // auxiliary DPI/speed button; never overwrite the primary left click.
        if let Some(index) = spots.iter().position(|spot| {
            matches!(
                spot.label.as_str(),
                "DPI Button" | "DPI Cycle" | "Speed Switch"
            )
        }) {
            primary[index].action = ButtonAction::GShift;
        }
    }

    let profile = |index: u8,
                   name: &str,
                   stages: Vec<DpiLevel>,
                   rate: PollingRate,
                   buttons: Vec<ButtonAssignment>,
                   gshift: Vec<ButtonAssignment>| Profile {
        index,
        name: name.into(),
        dpi_levels: stages,
        active_dpi: 0,
        polling_rate: rate,
        buttons,
        gshift_buttons: gshift,
        lighting: LightingConfig {
            brightness: 100,
            effect: LightingEffect::Off,
        },
    };

    let profiles = [
        profile(
            0,
            "FPS Apex",
            vec![
                dpi_default(800).with_default(),
                dpi_default(1600),
                dpi_default(3200),
                dpi_default(6400),
                dpi_default(1000).with_sniper(),
            ],
            PollingRate::Hz1000,
            primary.clone(),
            shifted.clone(),
        ),
        profile(
            1,
            "Productivity",
            vec![
                dpi_default(1000).with_default(),
                dpi_default(2000),
                dpi_default(4000),
            ],
            PollingRate::Hz500,
            primary.clone(),
            shifted.clone(),
        ),
        profile(
            2,
            "Editing",
            vec![
                dpi_default(1200),
                dpi_default(2400).with_default(),
                dpi_default(4800),
            ],
            PollingRate::Hz500,
            primary,
            shifted,
        ),
    ];
    let count = usize::from(max_profiles.max(1)).min(profiles.len());
    profiles.into_iter().take(count).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::DpiRange;

    fn test_spots(labels: &[&str]) -> Vec<lxhub_devices::ButtonSpotDef> {
        labels
            .iter()
            .enumerate()
            .map(|(index, label)| lxhub_devices::ButtonSpotDef {
                button: index as u8 + 1,
                label: label.to_string(),
                x: 50.0,
                y: 50.0,
                side: lxhub_devices::SpotSide::Left,
                polygon: Vec::new(),
                badge: None,
            })
            .collect()
    }

    #[test]
    fn demo_profiles_round_trip_keypad_bindings() {
        let dir = std::env::temp_dir().join(format!(
            "lxhub-demo-profiles-roundtrip-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo-profiles.json");
        let mut profile = Profile::default();
        profile.buttons.push(ButtonAssignment::new(
            4,
            ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::new(true, false, false, false),
                Key::Raw(0x5B),
            )),
        ));
        profile.gshift_buttons.push(ButtonAssignment::new(
            5,
            ButtonAction::Keyboard(KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x58))),
        ));
        save_demo_profiles(&path, "g502x-plus", 0, &[profile.clone()]).unwrap();
        let (loaded, active) = load_demo_profiles(&path, "g502x-plus").expect("saved profiles");
        assert_eq!(active, 0);
        assert_eq!(loaded, vec![profile]);
        assert!(load_demo_profiles(&path, "other-model").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn demo_profiles_cover_real_slots_stages_and_layers() {
        let labels = [
            "Left Click",
            "Right Click",
            "Wheel Click",
            "Back",
            "DPI Shift",
            "Forward",
            "Tilt Left",
            "Tilt Right",
            "Profile Cycle",
            "DPI Up",
            "DPI Down",
        ];
        let profiles = default_profiles("g502x", &test_spots(&labels), true, 5);
        assert_eq!(profiles.len(), 3);
        assert_eq!(
            profiles.iter().map(|p| p.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let first = &profiles[0];
        assert_eq!(first.dpi_levels.len(), 5);
        assert!(first.dpi_levels[0].is_default);
        assert!(first.dpi_levels.iter().any(|level| level.is_sniper));
        assert!(
            first
                .buttons
                .iter()
                .any(|b| b.action == ButtonAction::GShift)
        );
        assert!(!first.gshift_buttons.is_empty());
        for profile in &profiles {
            assert!(profile.dpi_levels.iter().all(|level| level.x == level.y));
            assert!(profile.buttons.len() <= 11);
        }
    }

    #[test]
    fn demo_profiles_follow_each_models_button_count() {
        let labels5 = [
            "Left Click",
            "Right Click",
            "Wheel Click",
            "Back",
            "Forward",
        ];
        let profiles = default_profiles("g-pro-x-superlight", &test_spots(&labels5), false, 1);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].buttons.len(), 5);
        assert!(
            profiles[0]
                .buttons
                .iter()
                .all(|b| b.action != ButtonAction::GShift)
        );
        assert!(
            profiles[0]
                .buttons
                .iter()
                .any(|b| b.action == ButtonAction::Mouse(MouseAction::Back))
        );
        let labels6 = [
            "Left Click",
            "Right Click",
            "Wheel Click",
            "Back",
            "Forward",
            "DPI Button",
        ];
        let profiles = default_profiles("g203-lightsync", &test_spots(&labels6), false, 1);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].buttons.len(), 6);
        assert!(
            profiles[0]
                .buttons
                .iter()
                .any(|b| b.action == ButtonAction::Mouse(MouseAction::DpiCycle))
        );

        // A DPI-only mouse with G-Shift keeps its left click intact and moves the
        // G-Shift layer onto the auxiliary DPI button instead.
        let profiles = default_profiles("g305-lightspeed", &test_spots(&labels6), true, 1);
        let buttons = &profiles[0].buttons;
        assert_eq!(buttons[0].action, ButtonAction::Mouse(MouseAction::Left));
        assert_eq!(buttons[5].action, ButtonAction::GShift);
    }

    #[test]
    fn demo_dpi_clamp_snaps_to_step_and_range() {
        let range = DpiRange::new(100, 25600, 50);
        assert_eq!(clamp_dpi(range, 50), 100);
        assert_eq!(clamp_dpi(range, 800), 800);
        assert_eq!(clamp_dpi(range, 805), 800);
        assert_eq!(clamp_dpi(range, u16::MAX), 25600);
    }

    #[test]
    fn demo_defaults_to_g502x_plus_with_eight_rgb_zones() {
        let worker = DemoWorker::new(Box::new(|_| {}), String::new());
        assert_eq!(worker.model_id, "g502x-plus");
        assert_eq!(worker.snapshot.model_name, "Logitech G502 X PLUS");
        assert_eq!(worker.snapshot.capabilities.rgb_zones, 8);
        assert_eq!(worker.snapshot.capabilities.button_count, 11);
        assert_eq!(worker.snapshot.capabilities.onboard_profiles, 5);
        assert_eq!(worker.profiles.len(), 3);
        assert_eq!(worker.snapshot.buttons.len(), 11);
        let visual = worker
            .snapshot
            .visual
            .as_ref()
            .expect("descriptor visual metadata");
        assert_eq!(worker.snapshot.photo_url.is_some(), visual.has_photo());
        if let Some(photo) = worker.snapshot.photo_url.as_deref() {
            if photo.starts_with("lxasset://localhost/g502x-plus/front.") {
                // Runtime G HUB asset from the local user cache.
                assert_ne!(visual.status, lxhub_devices::VisualStatus::NeedsAsset);
                assert_eq!(visual.zones.len(), 8);
                assert_eq!(worker.snapshot.spots.len(), 11);
            } else {
                assert_eq!(photo, "/devices/g502x-plus/photo.webp");
            }
        } else {
            assert_eq!(visual.status, lxhub_devices::VisualStatus::NeedsAsset);
        }
    }

    #[test]
    fn repeated_refresh_replays_devices_snapshot_and_profiles() {
        use std::sync::{Arc, Mutex};
        let counts = Arc::new(Mutex::new([0usize; 3]));
        let captured = counts.clone();
        let mut worker = DemoWorker::new(
            Box::new(move |event| {
                let mut counts = captured.lock().unwrap();
                match event {
                    Event::Devices(devices) if !devices.is_empty() => counts[0] += 1,
                    Event::Snapshot(_) => counts[1] += 1,
                    Event::Profiles { .. } => counts[2] += 1,
                    _ => {}
                }
            }),
            String::new(),
        );
        for round in 1..=2 {
            worker.handle(Command::RefreshDevices);
            let counts = counts.lock().unwrap();
            assert_eq!(
                *counts,
                [round, round, round],
                "RefreshDevices must replay devices, snapshot and profiles after listener subscription"
            );
        }
    }

    #[test]
    fn multi_model_demo_lists_switcher_cards_and_switches_models() {
        use std::sync::{Arc, Mutex};
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured = seen.clone();
        let emitter = Box::new(move |event: Event| match event {
            Event::Devices(devices) => captured
                .lock()
                .unwrap()
                .push(format!("devices:{}", devices.len())),
            Event::Snapshot(snapshot) => captured
                .lock()
                .unwrap()
                .push(format!("snapshot:{}", snapshot.model_id)),
            _ => {}
        });
        let mut worker = DemoWorker::with_models(
            emitter,
            "g502x".into(),
            vec!["g502x".into(), "g-pro-x-headset".into()],
        );
        assert_eq!(worker.devices.len(), 2);
        assert_eq!(worker.devices[0].short, "g502x");
        assert_eq!(worker.devices[0].name, "Logitech G502 X");
        assert_eq!(worker.devices[0].category, "mouse");
        assert_eq!(worker.devices[1].short, "g-pro-x-headset");
        assert_eq!(worker.devices[1].category, "headset");
        assert_eq!(worker.snapshot.path, worker.devices[0].path);

        let target = worker.devices[1].path.clone();
        worker.handle(Command::SelectDevice {
            path: target.clone(),
            device_index: lxhub_hidpp::DEVICE_INDEX_DIRECT,
            epoch: 0,
        });
        assert_eq!(worker.model_id, "g-pro-x-headset");
        assert_eq!(worker.snapshot.path, target);
        assert_eq!(worker.devices.len(), 2);
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|entry| entry == "devices:2"));
        assert!(
            seen.iter().any(|entry| entry == "snapshot:g-pro-x-headset"),
            "selecting a switcher card must publish the chosen model snapshot"
        );
    }

    #[test]
    fn demo_models_without_rgb_have_no_lighting_zones_or_extra_slots() {
        let worker = DemoWorker::new(Box::new(|_| {}), "g502x".into());
        assert_eq!(worker.model_id, "g502x");
        assert_eq!(worker.snapshot.capabilities.rgb_zones, 0);
        assert_eq!(worker.max_profiles, 5);
        assert_eq!(worker.snapshot.connection, "USB · demo");

        let wireless = DemoWorker::new(Box::new(|_| {}), "g502x-lightspeed".into());
        assert_eq!(wireless.snapshot.capabilities.rgb_zones, 0);
        assert_eq!(wireless.snapshot.connection, "LIGHTSPEED · demo");

        // Single-slot models keep exactly one profile slot instead of inheriting five.
        let single_slot = DemoWorker::new(Box::new(|_| {}), "g-pro-x-superlight".into());
        assert_eq!(single_slot.max_profiles, 1);
        assert_eq!(single_slot.profiles.len(), 1);
        assert_eq!(single_slot.snapshot.capabilities.rgb_zones, 0);

        // An unknown id falls back to the documented default model, not another mouse.
        let fallback = DemoWorker::new(Box::new(|_| {}), "no-such-model".into());
        assert_eq!(fallback.model_id, DEFAULT_MODEL);
    }
}

//! Dedicated macro service/listener thread.
//!
//! The service owns the library file and never shares a command queue or lock
//! with the HID++ worker. Optional `/dev/input` and `/dev/uinput` access is
//! probed only when a software macro action is requested (recording, Button
//! Spy, trigger playback or macro test); basic mouse control, HID++ button
//! assignments, DPI and lighting never touch those nodes. Passive input
//! capture only runs while recording or Button Spy is active and communicates
//! over channels; it never grabs devices except for active macro triggers.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, RwLock};
use std::thread::JoinHandle;

use serde::Serialize;

use lxhub_daemon::evdev::{InputCapture, InputDeviceError};

use crate::macro_bindings::MacroBindingStore;
use crate::macro_input::{
    ListenerEvent, ListenerStatus, TriggerKeys, run_listener as run_input_listener,
};
use crate::macro_playback::{
    CompiledMacro, PlayerCommand, PlayerHandle, PlayerNotice, UinputSink, start_player,
};
use crate::macros::{
    MacroDefinition, MacroDraft, MacroStep, RecordOptions, Recorder, RecorderControl, button_slot,
    default_library_path, is_injectable_button, load_library_detailed, save_library,
    validate_library_with_issues,
};
use crate::messages::Command;

/// Availability of passive `/dev/input` capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroInputStatus {
    pub available: bool,
    pub devices: usize,
    pub denied: usize,
    pub permission_denied: bool,
    pub message: Option<String>,
}

/// Availability of `/dev/uinput` access without creating a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroUinputStatus {
    pub available: bool,
    pub message: Option<String>,
}

/// Playback readiness and trigger binding pipeline state shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroTriggerStatus {
    /// True when every bound macro can be played (input readable, uinput
    /// writable and the physical Logitech device grabbed).
    pub ready: bool,
    pub grab_active: bool,
    pub bound_triggers: usize,
    pub message: Option<String>,
}

/// Snapshot of the whole macro subsystem pushed to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroState {
    pub macros: Vec<MacroDefinition>,
    /// Diagnostics for damaged/incomplete entries keyed by macro id.
    pub issues: HashMap<String, String>,
    pub recording: bool,
    pub spy_enabled: bool,
    pub input: MacroInputStatus,
    pub uinput: MacroUinputStatus,
    pub trigger: MacroTriggerStatus,
    pub error: Option<String>,
    pub library_locked: bool,
}

/// One macro trigger binding sent by the device worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroTrigger {
    /// Linux evdev key code of the reserved marker emitted by the button.
    pub key_code: u16,
    pub macro_id: String,
}

/// Internal events projected to `UiEvent` by the view layer.
#[derive(Debug, Clone)]
pub enum MacroEvent {
    State(MacroState),
    Capture {
        steps: Vec<MacroStep>,
        skipped: u32,
    },
    ButtonSpy {
        button: Option<u8>,
        code: u16,
        pressed: bool,
    },
    Toast {
        message: String,
        error: bool,
    },
}

/// Commands from IPC to the macro service.
#[derive(Debug, Clone)]
pub enum MacroCommand {
    List,
    SaveMacro(MacroDraft),
    /// Save the edited macro and immediately bind it to a device button.
    SaveMacroAndAssign {
        draft: MacroDraft,
        button: u8,
        layer: u8,
    },
    DeleteMacro(String),
    StartRecording(RecordOptions),
    StopRecording,
    SetButtonSpyEnabled(bool),
    SetTriggers(Vec<MacroTrigger>),
    PlayTest(String),
    /// Emergency kill-switch: stop every active macro and release all keys.
    StopAll,
    Shutdown,
}

/// Delivers one macro event to the UI thread.
pub type MacroEmitter = Box<dyn Fn(MacroEvent) + Send + 'static>;

type InputProbe = Box<dyn Fn() -> MacroInputStatus + Send>;
type UinputProbe = Box<dyn Fn() -> Result<(), String> + Send>;

enum ServiceInput {
    Command(MacroCommand),
    Capture {
        generation: u64,
        message: CaptureMessage,
    },
}

enum CaptureMessage {
    Input(lxhub_daemon::evdev::CapturedInput),
    Trigger { key_code: u16, pressed: bool },
    KillSwitch,
    Status(ListenerStatus),
}

/// Cloneable sender stored in Tauri managed state.
#[derive(Clone)]
pub struct MacroSender {
    tx: Sender<ServiceInput>,
}

impl MacroSender {
    pub fn send(&self, command: MacroCommand) -> Result<(), String> {
        self.tx
            .send(ServiceInput::Command(command))
            .map_err(|_| "Macro service is not running".to_string())
    }
}

/// Spawns the macro service thread. It resolves the library path and probes
/// optional input/uinput capabilities lazily, only when requested by the user
/// (recording, Button Spy, macro trigger playback or a macro test).
pub fn spawn_macro_service(
    emitter: MacroEmitter,
    worker_tx: Sender<Command>,
) -> (MacroSender, Option<JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel::<ServiceInput>();
    let sender = MacroSender { tx: tx.clone() };
    let handle = std::thread::Builder::new()
        .name("lxhub-macros".into())
        .spawn(move || {
            let input_probe: InputProbe = Box::new(probe_input_status);
            let uinput_probe: UinputProbe = Box::new(probe_uinput_capability);
            let mut runtime = match default_library_path() {
                Ok(path) => {
                    MacroRuntime::new(path, emitter, input_probe, uinput_probe, Some(worker_tx))
                }
                Err(err) => MacroRuntime::locked(
                    emitter,
                    input_probe,
                    uinput_probe,
                    err,
                    Some(worker_tx),
                ),
            };
            runtime.run(rx, tx);
        })
        .ok();
    (sender, handle)
}

pub(crate) fn public_input_status(capture: &InputCapture) -> MacroInputStatus {
    let denied = capture
        .errors()
        .iter()
        .filter(|error: &&InputDeviceError| error.permission_denied)
        .count();
    let available = capture.is_available();
    MacroInputStatus {
        available,
        devices: capture.device_count(),
        denied,
        permission_denied: denied > 0,
        message: if available {
            None
        } else if capture.device_count() == 0 {
            capture
                .errors()
                .first()
                .map(|error| format!("{}: {}", error.path, error.message))
                .or_else(|| Some("No readable /dev/input/event* devices found".into()))
        } else {
            None
        },
    }
}

fn probe_input_status() -> MacroInputStatus {
    let capture = lxhub_daemon::evdev::open_input_capture_filtered(&[], true);
    public_input_status(&capture)
}

#[cfg(target_os = "linux")]
fn probe_uinput_capability() -> Result<(), String> {
    lxhub_daemon::uinput::probe_uinput().map_err(|err| err.to_string())
}

#[cfg(not(target_os = "linux"))]
fn probe_uinput_capability() -> Result<(), String> {
    Err("uinput is only available on Linux".into())
}

#[cfg(test)]
fn unavailable_input(message: impl Into<String>) -> MacroInputStatus {
    MacroInputStatus {
        available: false,
        devices: 0,
        denied: 0,
        permission_denied: false,
        message: Some(message.into()),
    }
}

fn pending_input_status() -> MacroInputStatus {
    MacroInputStatus {
        available: false,
        devices: 0,
        denied: 0,
        permission_denied: false,
        message: None,
    }
}

fn pending_uinput_status() -> MacroUinputStatus {
    MacroUinputStatus {
        available: false,
        message: None,
    }
}

fn unavailable_uinput(message: impl Into<String>) -> MacroUinputStatus {
    MacroUinputStatus {
        available: false,
        message: Some(message.into()),
    }
}

struct MacroRuntime {
    path: Option<PathBuf>,
    macros: Vec<MacroDefinition>,
    issues: HashMap<String, String>,
    locked: bool,
    error: Option<String>,
    recording: bool,
    spy_enabled: bool,
    input: MacroInputStatus,
    uinput: MacroUinputStatus,
    triggers: Vec<MacroTrigger>,
    trigger_keys: TriggerKeys,
    grab_active: bool,
    trigger_error: Option<String>,
    recorder: Recorder,
    next_id: u64,
    test_request: u64,
    capture_stop: Option<Arc<AtomicBool>>,
    capture_handle: Option<JoinHandle<()>>,
    generation: u64,
    player: Option<PlayerHandle>,
    player_handle: Option<JoinHandle<()>>,
    emitter: Arc<Mutex<MacroEmitter>>,
    input_probe: InputProbe,
    uinput_probe: UinputProbe,
    worker_tx: Option<Sender<Command>>,
}

impl MacroRuntime {
    fn new(
        path: PathBuf,
        emitter: MacroEmitter,
        input_probe: InputProbe,
        uinput_probe: UinputProbe,
        worker_tx: Option<Sender<Command>>,
    ) -> Self {
        let (macros, issues, error, locked) = match load_library_detailed(&path) {
            Ok(loaded) => (loaded.macros, loaded.issues, None, false),
            Err(err) => (Vec::new(), HashMap::new(), Some(err), true),
        };
        let emitter: Arc<Mutex<MacroEmitter>> = Arc::new(Mutex::new(emitter));
        let (player, player_handle) = spawn_runtime_player(emitter.clone());
        Self {
            path: Some(path),
            macros,
            issues,
            locked,
            error,
            recording: false,
            spy_enabled: false,
            input: pending_input_status(),
            uinput: pending_uinput_status(),
            triggers: Vec::new(),
            trigger_keys: Arc::new(RwLock::new(HashSet::new())),
            grab_active: false,
            trigger_error: None,
            recorder: Recorder::new(),
            next_id: 1,
            test_request: 0,
            capture_stop: None,
            capture_handle: None,
            generation: 0,
            player,
            player_handle,
            emitter,
            input_probe,
            uinput_probe,
            worker_tx,
        }
    }

    fn locked(
        emitter: MacroEmitter,
        input_probe: InputProbe,
        uinput_probe: UinputProbe,
        error: String,
        worker_tx: Option<Sender<Command>>,
    ) -> Self {
        let emitter: Arc<Mutex<MacroEmitter>> = Arc::new(Mutex::new(emitter));
        let (player, player_handle) = spawn_runtime_player(emitter.clone());
        Self {
            path: None,
            macros: Vec::new(),
            issues: HashMap::new(),
            locked: true,
            error: Some(error),
            recording: false,
            spy_enabled: false,
            input: pending_input_status(),
            uinput: pending_uinput_status(),
            triggers: Vec::new(),
            trigger_keys: Arc::new(RwLock::new(HashSet::new())),
            grab_active: false,
            trigger_error: None,
            recorder: Recorder::new(),
            next_id: 1,
            test_request: 0,
            capture_stop: None,
            capture_handle: None,
            generation: 0,
            player,
            player_handle,
            emitter,
            input_probe,
            uinput_probe,
            worker_tx,
        }
    }

    fn emit(&self, event: MacroEvent) {
        if let Ok(emitter) = self.emitter.lock() {
            emitter(event);
        }
    }

    fn toast(&self, message: impl Into<String>, error: bool) {
        self.emit(MacroEvent::Toast {
            message: message.into(),
            error,
        });
    }

    fn state(&self) -> MacroState {
        MacroState {
            macros: self.macros.clone(),
            issues: self.issues.clone(),
            recording: self.recording,
            spy_enabled: self.spy_enabled,
            input: self.input.clone(),
            uinput: self.uinput.clone(),
            trigger: self.trigger_status(),
            error: self.error.clone(),
            library_locked: self.locked,
        }
    }

    fn trigger_status(&self) -> MacroTriggerStatus {
        let bound_triggers = self.triggers.len();
        let ready = bound_triggers > 0
            && self.uinput.available
            && self.input.available
            && self.grab_active;
        let message = if bound_triggers == 0 {
            None
        } else if !self.uinput.available {
            self.uinput.message.clone().or_else(|| {
                Some("Input injection requires /dev/uinput access".into())
            })
        } else if !self.input.available {
            self.input.message.clone().or_else(|| {
                Some("Physical trigger input is not readable".into())
            })
        } else if !self.grab_active {
            self.trigger_error.clone().or_else(|| {
                Some(
                    "The Logitech input device could not be grabbed for macro triggers".into(),
                )
            })
        } else {
            self.trigger_error.clone()
        };
        MacroTriggerStatus {
            ready,
            grab_active: self.grab_active,
            bound_triggers,
            message,
        }
    }

    fn publish(&self) {
        self.emit(MacroEvent::State(self.state()));
    }

    fn refresh_probes(&mut self) {
        self.refresh_input_probe();
        self.refresh_uinput_probe();
    }

    fn refresh_input_probe(&mut self) {
        if !self.listener_active() {
            self.input = (self.input_probe)();
        }
    }

    fn refresh_uinput_probe(&mut self) {
        self.uinput = match (self.uinput_probe)() {
            Ok(()) => MacroUinputStatus {
                available: true,
                message: None,
            },
            Err(err) => unavailable_uinput(err),
        };
    }

    fn listener_active(&self) -> bool {
        self.capture_stop.is_some()
    }

    fn sync_trigger_keys(&self) {
        if let Ok(mut keys) = self.trigger_keys.write() {
            keys.clear();
            for trigger in &self.triggers {
                keys.insert(trigger.key_code);
            }
        }
    }

    fn ensure_listener(&mut self, tx: &Sender<ServiceInput>) -> Result<(), String> {
        if self.listener_active() {
            return Ok(());
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let stop = Arc::new(AtomicBool::new(false));
        let sender = tx.clone();
        let stop_thread = stop.clone();
        let keys = self.trigger_keys.clone();
        let send: Arc<dyn Fn(ListenerEvent) + Send + Sync> = Arc::new(move |event| {
            let message = match event {
                ListenerEvent::Input(input) => CaptureMessage::Input(input),
                ListenerEvent::Trigger { key_code, pressed } => {
                    CaptureMessage::Trigger { key_code, pressed }
                }
                ListenerEvent::KillSwitch => CaptureMessage::KillSwitch,
                ListenerEvent::Status(status) => CaptureMessage::Status(status),
            };
            let _ = sender.send(ServiceInput::Capture {
                generation,
                message,
            });
        });
        match std::thread::Builder::new()
            .name("lxhub-input-spy".into())
            .spawn(move || run_input_listener(send, stop_thread, keys))
        {
            Ok(handle) => {
                self.capture_stop = Some(stop);
                self.capture_handle = Some(handle);
                Ok(())
            }
            Err(err) => {
                self.capture_stop = None;
                self.capture_handle = None;
                self.generation = self.generation.wrapping_add(1);
                Err(format!("Failed to start input listener thread: {err}"))
            }
        }
    }

    fn stop_listener(&mut self) {
        if let Some(stop) = self.capture_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.capture_handle.take() {
            let _ = handle.join();
        }
        self.generation = self.generation.wrapping_add(1);
        self.grab_active = false;
    }

    fn stop_player(&mut self) {
        if let Some(player) = &self.player {
            let _ = player.send(PlayerCommand::StopAll);
            let _ = player.send(PlayerCommand::Shutdown);
        }
        self.player = None;
        if let Some(handle) = self.player_handle.take() {
            let _ = handle.join();
        }
    }

    /// Stops every active macro immediately; the playback thread releases all
    /// pressed virtual keys/buttons while handling `StopAll`.
    fn stop_playback(&mut self) {
        if let Some(player) = &self.player {
            let _ = player.send(PlayerCommand::StopAll);
        }
    }

    fn run(&mut self, rx: Receiver<ServiceInput>, tx: Sender<ServiceInput>) {
        self.publish();
        while let Ok(message) = rx.recv() {
            match message {
                ServiceInput::Command(MacroCommand::Shutdown) => {
                    self.stop_listener();
                    self.stop_player();
                    return;
                }
                ServiceInput::Command(command) => self.handle_command(command, &tx),
                ServiceInput::Capture {
                    generation,
                    message,
                } => {
                    if generation == self.generation {
                        self.handle_capture(message, &tx);
                    }
                }
            }
        }
        self.stop_listener();
        self.stop_player();
    }

    fn handle_command(&mut self, command: MacroCommand, tx: &Sender<ServiceInput>) {
        match command {
            MacroCommand::Shutdown => {
                self.stop_listener();
                self.stop_player();
            }
            MacroCommand::List => {
                // Listing/opening the Macros page is passive: no `/dev/input`
                // or `/dev/uinput` probe unless software macros are requested.
                self.publish();
            }
            MacroCommand::SaveMacro(draft) => self.save_macro(draft),
            MacroCommand::SaveMacroAndAssign {
                draft,
                button,
                layer,
            } => self.save_macro_and_assign(draft, button, layer),
            MacroCommand::DeleteMacro(id) => self.delete_macro(&id),
            MacroCommand::StartRecording(options) => self.start_recording(tx, options),
            MacroCommand::StopRecording => self.stop_recording(),
            MacroCommand::SetButtonSpyEnabled(enabled) => self.set_spy_enabled(enabled, tx),
            MacroCommand::SetTriggers(triggers) => self.set_triggers(triggers, tx),
            MacroCommand::PlayTest(id) => self.play_test(&id),
            MacroCommand::StopAll => {
                self.stop_playback();
                self.toast("Emergency stop: all macros halted and keys released", false);
            }
        }
    }

    fn set_triggers(&mut self, triggers: Vec<MacroTrigger>, tx: &Sender<ServiceInput>) {
        let triggers_changed = triggers != self.triggers;
        if triggers_changed || triggers.is_empty() {
            // Profile switch, macro edit/unbind or device disconnect: never let
            // a stale playback keep running against old bindings.
            self.stop_playback();
        }
        self.triggers = triggers;
        self.sync_trigger_keys();
        if !self.triggers.is_empty() {
            // Software macro trigger playback is the only feature that needs
            // evdev markers and the uinput proxy; probe on demand here.
            self.refresh_probes();
            if let Err(err) = self.ensure_listener(tx) {
                self.toast(err, true);
            }
        } else if !self.recording && !self.spy_enabled {
            self.stop_listener();
            self.input = pending_input_status();
            self.uinput = pending_uinput_status();
            self.grab_active = false;
            self.trigger_error = None;
        }
        self.publish();
    }

    fn play_test(&mut self, id: &str) {
        let Some(definition) = self
            .macros
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
        else {
            self.toast(format!("Macro `{id}` was not found"), true);
            return;
        };
        let compiled = match CompiledMacro::compile(&definition) {
            Ok(compiled) => compiled,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        // Macro tests are software-macro emulation: probe optional uinput
        // access on demand, never during normal app/device use.
        self.refresh_uinput_probe();
        if !self.uinput.available {
            self.publish();
            let message = self
                .uinput
                .message
                .clone()
                .unwrap_or_else(|| "Macro test needs optional virtual input access".into());
            self.toast(message, true);
            return;
        }
        self.test_request = self.test_request.wrapping_add(1);
        let Some(player) = &self.player else {
            self.toast("Macro playback thread is not running", true);
            return;
        };
        match player.send(PlayerCommand::PlayTest {
            request: self.test_request,
            macro_: Arc::new(compiled),
        }) {
            Ok(()) => self.toast(format!("Playing macro `{}`", definition.name), false),
            Err(err) => self.toast(err, true),
        }
    }

    fn trigger_press(&mut self, key_code: u16, pressed: bool) {
        let Some(trigger) = self
            .triggers
            .iter()
            .find(|trigger| trigger.key_code == key_code)
            .cloned()
        else {
            return;
        };
        let trigger_id = format!("trigger:{key_code}");
        if !pressed {
            if let Some(player) = &self.player {
                let _ = player.send(PlayerCommand::Release { id: trigger_id });
            }
            return;
        }
        let Some(definition) = self
            .macros
            .iter()
            .find(|entry| entry.id == trigger.macro_id)
            .cloned()
        else {
            self.toast(
                format!(
                    "Macro `{}` bound to this button no longer exists",
                    trigger.macro_id
                ),
                true,
            );
            return;
        };
        let compiled = match CompiledMacro::compile(&definition) {
            Ok(compiled) => compiled,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        let Some(player) = &self.player else {
            self.toast("Macro playback thread is not running", true);
            return;
        };
        if let Err(err) = player.send(PlayerCommand::Press {
            id: trigger_id,
            macro_: Arc::new(compiled),
        }) {
            self.toast(err, true);
        }
    }

    fn save_macro(&mut self, draft: MacroDraft) {
        if self.save_macro_entry(draft).is_some() {
            self.toast("Macro saved", false);
        }
    }

    fn save_macro_and_assign(&mut self, draft: MacroDraft, button: u8, layer: u8) {
        let Some(id) = self.save_macro_entry(draft) else {
            return;
        };
        let Some(tx) = &self.worker_tx else {
            self.toast("Macro saved, but no device worker is available to bind it", true);
            return;
        };
        if let Err(err) = tx.send(Command::AssignAction {
            button,
            layer,
            token: format!("macro:{id}"),
        }) {
            self.toast(
                format!("Macro saved, but applying the button binding failed: {err}"),
                true,
            );
        }
    }

    /// Persists one macro draft to the library and returns its id on success.
    fn save_macro_entry(&mut self, draft: MacroDraft) -> Option<String> {
        // Editing a macro must never leave an older version looping in the
        // background with its keys still held.
        self.stop_playback();
        if self.locked {
            self.toast(
                self.error
                    .clone()
                    .unwrap_or_else(|| "Macro library is read-only".into()),
                true,
            );
            return None;
        }
        let mut candidate = self.macros.clone();
        let mut next_issues = self.issues.clone();
        let name = draft.name.trim().to_string();
        let sequence = if draft.mode == crate::macros::MacroMode::Sequence {
            Some(draft.sequence.unwrap_or_else(|| crate::macros::MacroSequence {
                on_press: draft.steps.clone(),
                on_hold: Vec::new(),
                on_release: Vec::new(),
            }))
        } else {
            None
        };
        let saved_id = if draft.id.trim().is_empty() {
            let id = self.next_id(&candidate);
            next_issues.remove(&id);
            candidate.push(MacroDefinition {
                id: id.clone(),
                name,
                mode: draft.mode,
                steps: draft.steps,
                sequence,
            });
            id
        } else {
            let Some(existing) = candidate.iter_mut().find(|entry| entry.id == draft.id) else {
                self.toast(format!("Macro `{}` was not found", draft.id), true);
                return None;
            };
            existing.name = name;
            existing.mode = draft.mode;
            existing.steps = draft.steps;
            existing.sequence = sequence;
            next_issues.remove(&draft.id);
            draft.id.clone()
        };
        let damaged: HashSet<String> = next_issues.keys().cloned().collect();
        if let Err(err) = validate_library_with_issues(&candidate, &damaged) {
            self.toast(err, true);
            return None;
        }
        let Some(path) = &self.path else {
            self.toast("Macro library path is unavailable", true);
            return None;
        };
        if let Err(err) = save_library(path, &candidate) {
            self.toast(err, true);
            return None;
        }
        self.macros = candidate;
        self.issues = next_issues;
        self.publish();
        Some(saved_id)
    }

    fn delete_macro(&mut self, id: &str) {
        // Deleting a macro also stops any active playback and releases keys.
        self.stop_playback();
        if self.locked {
            self.toast(
                self.error
                    .clone()
                    .unwrap_or_else(|| "Macro library is read-only".into()),
                true,
            );
            return;
        }
        let mut candidate = self.macros.clone();
        let before = candidate.len();
        candidate.retain(|entry| entry.id != id);
        if candidate.len() == before {
            self.toast(format!("Macro `{id}` was not found"), true);
            return;
        }
        let Some(path) = &self.path else {
            self.toast("Macro library path is unavailable", true);
            return;
        };
        if let Err(err) = save_library(path, &candidate) {
            self.toast(err, true);
            return;
        }
        let mut removed_bindings = Vec::new();
        let mut binding_error = None;
        let mut quarantined_backup = None;
        if let Some(dir) = path.parent() {
            let bindings_path = dir.join("macro-bindings.json");
            match MacroBindingStore::load(&bindings_path) {
                Ok(mut store) => {
                    removed_bindings = store.remove_macro(id);
                    if (!removed_bindings.is_empty() || store.invalid_entries() > 0)
                        && let Err(err) = store.save(&bindings_path)
                    {
                        binding_error = Some(err);
                    }
                }
                Err(err) => match MacroBindingStore::quarantine_corrupt(&bindings_path) {
                    Ok((store, backup)) => {
                        if let Err(save_err) = store.save(&bindings_path) {
                            binding_error = Some(format!("{err}; {save_err}"));
                        } else {
                            quarantined_backup = backup;
                        }
                    }
                    Err(quarantine_err) => {
                        binding_error = Some(format!("{err}; {quarantine_err}"));
                    }
                },
            }
        }
        self.macros = candidate;
        self.issues.remove(id);
        if !removed_bindings.is_empty()
            && let Some(tx) = &self.worker_tx
        {
            let _ = tx.send(Command::RestoreDeletedMacroBindings {
                entries: removed_bindings.clone(),
            });
        }
        self.publish();
        let message = if removed_bindings.is_empty() {
            "Macro deleted".to_string()
        } else {
            format!(
                "Macro deleted and unbound from {} button assignment(s)",
                removed_bindings.len()
            )
        };
        self.toast(message, false);
        if let Some(backup) = quarantined_backup {
            self.toast(
                format!(
                    "Damaged macro bindings were backed up to {path} and reset",
                    path = backup.display()
                ),
                true,
            );
        }
        if let Some(err) = binding_error {
            self.toast(format!("Macro bindings could not be fully cleaned: {err}"), true);
        }
    }

    fn start_recording(&mut self, tx: &Sender<ServiceInput>, options: RecordOptions) {
        if self.recording {
            return;
        }
        // Recording reads evdev events only; never touch /dev/uinput here.
        self.refresh_input_probe();
        if !self.input.available {
            self.publish();
            self.toast("Input recording is unavailable on this system", true);
            return;
        }
        if let Err(err) = self.ensure_listener(tx) {
            self.publish();
            self.toast(err, true);
            return;
        }
        self.recording = true;
        self.recorder = Recorder::with_options(options);
        self.publish();
        self.toast("Recording started. Press Pause to finish.", false);
    }

    fn stop_recording(&mut self) {
        if !self.recording {
            return;
        }
        self.recording = false;
        let (steps, skipped) = self.recorder.finish();
        if steps.is_empty() {
            self.toast("Recording stopped without capturing any steps", false);
        } else {
            self.emit(MacroEvent::Capture { steps, skipped });
        }
        if !self.spy_enabled && self.triggers.is_empty() {
            self.stop_listener();
        }
        self.publish();
    }

    fn set_spy_enabled(&mut self, enabled: bool, tx: &Sender<ServiceInput>) {
        if enabled {
            // Button Spy reads evdev events only; never touch /dev/uinput here.
            self.refresh_input_probe();
            if !self.input.available {
                self.spy_enabled = false;
                self.publish();
                self.toast("Button Spy needs readable /dev/input devices", true);
                return;
            }
            if let Err(err) = self.ensure_listener(tx) {
                self.spy_enabled = false;
                self.publish();
                self.toast(err, true);
                return;
            }
            self.spy_enabled = true;
        } else {
            self.spy_enabled = false;
            if !self.recording && self.triggers.is_empty() {
                self.stop_listener();
            }
        }
        self.publish();
    }

    fn handle_capture(&mut self, message: CaptureMessage, _tx: &Sender<ServiceInput>) {
        match message {
            CaptureMessage::Input(input) => self.handle_input(input),
            CaptureMessage::Trigger { key_code, pressed } => {
                self.trigger_press(key_code, pressed);
            }
            CaptureMessage::KillSwitch => {
                self.stop_playback();
                self.toast(
                    format!(
                        "Emergency stop ({}): all macros halted and keys released",
                        crate::macro_input::KILL_SWITCH_SHORTCUT
                    ),
                    false,
                );
            }
            CaptureMessage::Status(status) => {
                let lost_input = !status.available
                    && (self.recording || self.spy_enabled || !self.triggers.is_empty());
                let lost_grab = self.grab_active && !status.grab_active;
                if lost_grab || lost_input {
                    // Device disconnect, permission loss or grab failure must
                    // never leave a macro running with virtual keys pressed.
                    self.stop_playback();
                }
                let changed = macro_input_status(&status) != self.input
                    || self.grab_active != status.grab_active
                    || self.trigger_error != status.trigger_error;
                self.input = macro_input_status(&status);
                self.grab_active = status.grab_active;
                self.trigger_error = status.trigger_error;
                if !self.input.available && (self.recording || self.spy_enabled) {
                    if self.recording {
                        self.recording = false;
                        let (steps, skipped) = self.recorder.finish();
                        if !steps.is_empty() {
                            self.emit(MacroEvent::Capture { steps, skipped });
                        }
                    }
                    self.spy_enabled = false;
                    if self.triggers.is_empty() {
                        self.stop_listener();
                    }
                    let message = self
                        .input
                        .message
                        .clone()
                        .unwrap_or_else(|| "Input capture is unavailable".into());
                    self.publish();
                    self.toast(message, true);
                } else if changed {
                    self.publish();
                }
            }
        }
    }

    fn handle_input(&mut self, input: lxhub_daemon::evdev::CapturedInput) {
        use lxhub_daemon::evdev::CapturedInputKind;
        if self.spy_enabled
            && let CapturedInputKind::Key { code, state } = input.kind
            && (state == 0 || state == 1)
            && let Some(action) = lxhub_daemon::evdev::mouse_action_from_evdev(code)
            && is_injectable_button(action)
        {
            self.emit(MacroEvent::ButtonSpy {
                button: button_slot(action),
                code,
                pressed: state == 1,
            });
        }
        if self.recording && self.recorder.feed(input) == RecorderControl::Stop {
            self.stop_recording();
        }
    }

    fn next_id(&mut self, existing: &[MacroDefinition]) -> String {
        loop {
            let candidate = format!("macro-{}", self.next_id);
            self.next_id = self.next_id.saturating_add(1);
            if !existing.iter().any(|entry| entry.id == candidate) {
                return candidate;
            }
        }
    }
}

fn macro_input_status(status: &ListenerStatus) -> MacroInputStatus {
    MacroInputStatus {
        available: status.available,
        devices: status.devices,
        denied: status.denied,
        permission_denied: status.permission_denied,
        message: status.message.clone(),
    }
}

fn spawn_runtime_player(
    emitter: Arc<Mutex<MacroEmitter>>,
) -> (Option<PlayerHandle>, Option<JoinHandle<()>>) {
    let notice = Box::new(move |notice: PlayerNotice| {
        let message = match notice {
            PlayerNotice::Error(message) => Some(message),
            PlayerNotice::Stopped { id, reason } => {
                Some(format!("Macro `{id}` stopped: {reason}"))
            }
            PlayerNotice::Finished { .. } => None,
        };
        if let Some(message) = message
            && let Ok(emitter) = emitter.lock()
        {
            emitter(MacroEvent::Toast {
                message,
                error: true,
            });
        }
    });
    match start_player(Box::new(UinputSink::new()), notice) {
        Some((player, handle)) => (Some(player), Some(handle)),
        None => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macro_bindings::MacroBindingEntry;
    use crate::macros::{MacroMode, library_path, load_library};
    use lxhub_core::{Key, KeyModifiers, KeyboardBinding, MouseAction};
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lxhub-service-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn capture_emitter(events: Arc<Mutex<Vec<MacroEvent>>>) -> MacroEmitter {
        Box::new(move |event| events.lock().unwrap().push(event))
    }

    fn runtime(path: &Path, events: Arc<Mutex<Vec<MacroEvent>>>) -> MacroRuntime {
        MacroRuntime::new(
            path.to_path_buf(),
            capture_emitter(events),
            Box::new(|| unavailable_input("open /dev/input/event0: Permission denied")),
            Box::new(|| Err("open /dev/uinput: Permission denied".into())),
            None,
        )
    }

    fn runtime_with_worker(
        path: &Path,
        events: Arc<Mutex<Vec<MacroEvent>>>,
        worker_tx: Sender<Command>,
    ) -> MacroRuntime {
        MacroRuntime::new(
            path.to_path_buf(),
            capture_emitter(events),
            Box::new(|| unavailable_input("open /dev/input/event0: Permission denied")),
            Box::new(|| Err("open /dev/uinput: Permission denied".into())),
            Some(worker_tx),
        )
    }

    #[test]
    fn unavailable_devices_are_reported_without_blocking_library_crud() {
        let dir = temp_dir("denied");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events.clone());
        rt.publish();
        let state = rt.state();
        assert!(!state.input.available);
        assert!(!state.uinput.available);
        assert!(!state.library_locked);

        rt.save_macro(MacroDraft {
            id: String::new(),
            name: "Saved".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Key {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::A),
                delay_ms: 20,
            }],
            sequence: None,
        });
        assert_eq!(rt.state().macros.len(), 1);
        assert_eq!(load_library(&path).unwrap()[0].name, "Saved");

        rt.delete_macro("macro-1");
        assert!(rt.state().macros.is_empty());
        assert!(load_library(&path).unwrap().is_empty());
        let toasts: Vec<String> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                MacroEvent::Toast { message, error } if !error => Some(message.clone()),
                _ => None,
            })
            .collect();
        assert!(toasts.iter().any(|message| message == "Macro deleted"));
    }

    #[test]
    fn save_macro_and_assign_persists_macro_and_queues_macro_binding() {
        let dir = temp_dir("save-assign");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let (worker_tx, worker_rx) = mpsc::channel::<Command>();
        let mut rt = runtime_with_worker(&path, events.clone(), worker_tx);
        rt.save_macro_and_assign(
            MacroDraft {
                id: String::new(),
                name: "Clicker".into(),
                mode: MacroMode::Once,
                steps: vec![MacroStep::Key {
                    binding: KeyboardBinding::new(KeyModifiers::NONE, Key::B),
                    delay_ms: 10,
                }],
                sequence: None,
            },
            10,
            0,
        );
        let saved = load_library(&path).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "macro-1");
        assert_eq!(saved[0].name, "Clicker");
        match worker_rx.try_recv() {
            Ok(Command::AssignAction {
                button,
                layer,
                token,
            }) => {
                assert_eq!((button, layer, token.as_str()), (10, 0, "macro:macro-1"));
            }
            other => panic!("expected assign command, got {other:?}"),
        }
        let saved_toasts: Vec<String> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                MacroEvent::Toast { message, error: false } => Some(message.clone()),
                _ => None,
            })
            .collect();
        assert!(saved_toasts.is_empty(), "combined flow leaves toast to worker: {saved_toasts:?}");

        rt.save_macro_and_assign(
            MacroDraft {
                id: "macro-1".into(),
                name: "Clicker renamed".into(),
                mode: MacroMode::Once,
                steps: vec![MacroStep::Key {
                    binding: KeyboardBinding::new(KeyModifiers::NONE, Key::C),
                    delay_ms: 20,
                }],
                sequence: None,
            },
            5,
            1,
        );
        let saved = load_library(&path).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Clicker renamed");
        match worker_rx.try_recv() {
            Ok(Command::AssignAction {
                button,
                layer,
                token,
            }) => {
                assert_eq!((button, layer, token.as_str()), (5, 1, "macro:macro-1"));
            }
            other => panic!("expected assign command, got {other:?}"),
        }
    }

    #[test]
    fn corrupt_library_locks_mutations_instead_of_overwriting() {
        let dir = temp_dir("locked");
        let path = library_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"not-json").unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events);
        assert!(rt.state().library_locked);
        rt.save_macro(MacroDraft {
            id: String::new(),
            name: "X".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Key {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::A),
                delay_ms: 0,
            }],
            sequence: None,
        });
        assert_eq!(std::fs::read(&path).unwrap(), b"not-json");
    }

    #[test]
    fn startup_and_list_do_not_probe_optional_input_or_uinput() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = temp_dir("lazy-probes");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let input_calls = Arc::new(AtomicUsize::new(0));
        let uinput_calls = Arc::new(AtomicUsize::new(0));
        let input_counter = input_calls.clone();
        let uinput_counter = uinput_calls.clone();
        let mut rt = MacroRuntime::new(
            path,
            capture_emitter(events.clone()),
            Box::new(move || {
                input_counter.fetch_add(1, Ordering::SeqCst);
                MacroInputStatus {
                    available: false,
                    devices: 0,
                    denied: 1,
                    permission_denied: true,
                    message: Some("open /dev/input/event0: Permission denied".into()),
                }
            }),
            Box::new(move || {
                uinput_counter.fetch_add(1, Ordering::SeqCst);
                Err("open /dev/uinput: Permission denied".into())
            }),
            None,
        );
        assert_eq!(input_calls.load(Ordering::SeqCst), 0);
        assert_eq!(uinput_calls.load(Ordering::SeqCst), 0);
        let state = rt.state();
        assert!(!state.input.available);
        assert!(state.input.message.is_none());
        assert!(!state.uinput.available);
        assert!(state.uinput.message.is_none());

        let (tx, _rx) = mpsc::channel();
        rt.handle_command(MacroCommand::List, &tx);
        rt.handle_command(MacroCommand::SetTriggers(Vec::new()), &tx);
        assert_eq!(input_calls.load(Ordering::SeqCst), 0);
        assert_eq!(uinput_calls.load(Ordering::SeqCst), 0);

        // Probing happens only when the user asks for software-macro input.
        rt.handle_command(MacroCommand::StartRecording(RecordOptions::default()), &tx);
        assert_eq!(input_calls.load(Ordering::SeqCst), 1);
        assert_eq!(uinput_calls.load(Ordering::SeqCst), 0);
        assert!(rt.state().input.permission_denied);

        // A macro test needs the optional virtual output device only.
        let step = MacroStep::Key {
            binding: lxhub_core::KeyboardBinding::new(
                lxhub_core::KeyModifiers::NONE,
                lxhub_core::Key::A,
            ),
            delay_ms: 5,
        };
        rt.macros.push(MacroDefinition {
            id: "m-test".into(),
            name: "Test".into(),
            mode: MacroMode::Once,
            steps: vec![step],
            sequence: None,
        });
        rt.handle_command(MacroCommand::PlayTest("m-test".into()), &tx);
        assert_eq!(input_calls.load(Ordering::SeqCst), 1);
        assert_eq!(uinput_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn recording_and_spy_fail_gracefully_without_input_access() {
        let dir = temp_dir("input-denied");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events.clone());
        let (tx, _rx) = mpsc::channel();
        rt.handle_command(MacroCommand::StartRecording(RecordOptions::default()), &tx);
        assert!(!rt.state().recording);
        assert!(!rt.listener_active());
        rt.handle_command(MacroCommand::SetButtonSpyEnabled(true), &tx);
        assert!(!rt.state().spy_enabled);
        assert!(!rt.listener_active());
        let errors = events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| matches!(event, MacroEvent::Toast { error: true, .. }))
            .count();
        assert!(errors >= 2);
    }

    #[test]
    fn button_spy_reports_mapped_press_and_release_transitions() {
        let dir = temp_dir("spy");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events.clone());
        rt.spy_enabled = true;
        rt.handle_input(lxhub_daemon::evdev::CapturedInput {
            timestamp_ms: 1,
            kind: lxhub_daemon::evdev::CapturedInputKind::Key {
                code: 0x110,
                state: 1,
            },
        });
        rt.handle_input(lxhub_daemon::evdev::CapturedInput {
            timestamp_ms: 2,
            kind: lxhub_daemon::evdev::CapturedInputKind::Key {
                code: 0x110,
                state: 0,
            },
        });
        let spy: Vec<(Option<u8>, bool)> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                MacroEvent::ButtonSpy {
                    button, pressed, ..
                } => Some((*button, *pressed)),
                _ => None,
            })
            .collect();
        assert_eq!(spy, vec![(Some(1), true), (Some(1), false)]);
    }

    #[test]
    fn save_rejects_unsupported_steps_and_unknown_update_ids() {
        let dir = temp_dir("reject");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events);
        rt.save_macro(MacroDraft {
            id: String::new(),
            name: "Bad".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Button {
                action: MouseAction::DpiUp,
                delay_ms: 0,
            }],
            sequence: None,
        });
        assert!(rt.state().macros.is_empty());
        rt.save_macro(MacroDraft {
            id: "missing".into(),
            name: "Bad".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Key {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::A),
                delay_ms: 0,
            }],
            sequence: None,
        });
        assert!(rt.state().macros.is_empty());
        let _ = Key::Pause;
    }

    #[test]
    fn delete_macro_unbinds_buttons_persists_and_survives_restart() {
        let dir = temp_dir("delete-bound");
        let path = library_path(&dir);
        let macros = vec![
            MacroDefinition {
                id: "bound".into(),
                name: "Bound".into(),
                mode: MacroMode::Once,
                steps: vec![MacroStep::Button {
                    action: MouseAction::Left,
                    delay_ms: 0,
                }],
                sequence: None,
            },
            MacroDefinition {
                id: "free".into(),
                name: "Free".into(),
                mode: MacroMode::Once,
                steps: vec![MacroStep::Key {
                    binding: KeyboardBinding::new(KeyModifiers::NONE, Key::A),
                    delay_ms: 10,
                }],
                sequence: None,
            },
        ];
        save_library(&path, &macros).unwrap();
        let bindings_path = dir.join("lx-hub").join("macro-bindings.json");
        let mut store = MacroBindingStore::default();
        store.set(MacroBindingEntry {
            model_id: "g502x".into(),
            profile_slot: 0,
            button: 5,
            layer: 0,
            macro_id: "bound".into(),
            previous: Some(lxhub_core::ButtonAction::Mouse(MouseAction::Back)),
        });
        store.set(MacroBindingEntry {
            model_id: "g502x".into(),
            profile_slot: 0,
            button: 4,
            layer: 1,
            macro_id: "bound".into(),
            previous: None,
        });
        store.set(MacroBindingEntry {
            model_id: "g502x-plus".into(),
            profile_slot: 1,
            button: 6,
            layer: 0,
            macro_id: "bound".into(),
            previous: Some(lxhub_core::ButtonAction::Mouse(MouseAction::Forward)),
        });
        store.set(MacroBindingEntry {
            model_id: "g502x".into(),
            profile_slot: 0,
            button: 6,
            layer: 0,
            macro_id: "free".into(),
            previous: Some(lxhub_core::ButtonAction::Mouse(MouseAction::Forward)),
        });
        store.save(&bindings_path).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let (worker_tx, worker_rx) = mpsc::channel::<Command>();
        let mut rt = runtime_with_worker(&path, events.clone(), worker_tx);
        assert_eq!(rt.state().macros.len(), 2);

        rt.delete_macro("bound");
        let state = rt.state();
        assert_eq!(state.macros.len(), 1);
        assert_eq!(state.macros[0].id, "free");
        assert_eq!(load_library(&path).unwrap().len(), 1);
        assert_eq!(load_library(&path).unwrap()[0].id, "free");
        let stored = MacroBindingStore::load(&bindings_path).unwrap();
        assert!(stored.bindings_for_macro("bound").is_empty());
        assert_eq!(stored.bindings_for_macro("free").len(), 1);
        match worker_rx.try_recv() {
            Ok(Command::RestoreDeletedMacroBindings { entries }) => {
                assert_eq!(entries.len(), 3);
                assert!(entries.iter().any(|entry| entry.layer == 1 && entry.button == 4));
            }
            other => panic!("expected restore command, got {other:?}"),
        }
        let toasts: Vec<String> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                MacroEvent::Toast { message, error } if !error => Some(message.clone()),
                _ => None,
            })
            .collect();
        assert!(
            toasts
                .iter()
                .any(|message| message.contains("unbound from 3 button assignment(s)")),
            "{toasts:?}"
        );

        // Simulate an application restart against the same config files.
        let restart_events = Arc::new(Mutex::new(Vec::new()));
        let mut restarted = runtime(&path, restart_events);
        assert_eq!(restarted.state().macros.len(), 1);
        assert_eq!(restarted.state().macros[0].id, "free");
        let stored_after_restart = MacroBindingStore::load(&bindings_path).unwrap();
        assert!(stored_after_restart.bindings_for_macro("bound").is_empty());
        assert_eq!(stored_after_restart.bindings_for_macro("free").len(), 1);

        restarted.delete_macro("free");
        assert!(restarted.state().macros.is_empty());
        assert!(MacroBindingStore::load(&bindings_path)
            .unwrap()
            .entries()
            .is_empty());
        assert!(load_library(&path).unwrap().is_empty());
    }

    #[test]
    fn damaged_entries_do_not_block_ui_saving_or_deletion_and_persist() {
        let dir = temp_dir("damaged");
        let path = library_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let corrupted = serde_json::json!({
            "version": 1,
            "macros": [
                {
                    "id": "good",
                    "name": "Good",
                    "mode": "once",
                    "steps": [{
                        "kind": "key",
                        "binding": {
                            "modifiers": {"ctrl": false, "shift": false, "alt": false, "gui": false},
                            "key": "a"
                        },
                        "delayMs": 10
                    }]
                },
                {
                    "id": "broken-step",
                    "name": "Broken step",
                    "mode": "once",
                    "steps": [
                        {"kind": "button", "action": "left", "delayMs": 0},
                        {"kind": "not-a-step"}
                    ]
                },
                {
                    "name": "Missing id",
                    "mode": "nonsense",
                    "steps": "not-an-array"
                },
                "garbage entry",
                {
                    "id": "good",
                    "name": "Duplicate id",
                    "mode": "sequence",
                    "sequence": {"onPress": "nope"}
                }
            ]
        });
        std::fs::write(&path, serde_json::to_string_pretty(&corrupted).unwrap()).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events.clone());
        let state = rt.state();
        assert!(!state.library_locked, "damaged entries must not lock the UI");
        assert_eq!(state.macros.len(), 5);
        assert!(!state.issues.contains_key("good"));
        assert!(state.issues.contains_key("broken-step"));
        assert!(state.macros.iter().any(|entry| entry.name == "Damaged macro 4"));
        assert!(state.macros.iter().any(|entry| entry.name == "Missing id"));

        // Saving an unrelated macro must not be blocked by damaged entries.
        rt.save_macro(MacroDraft {
            id: String::new(),
            name: "Fresh".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Key {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::B),
                delay_ms: 5,
            }],
            sequence: None,
        });
        assert!(rt.state().macros.iter().any(|entry| entry.name == "Fresh"));

        let damaged_ids: Vec<String> = rt.state().issues.keys().cloned().collect();
        assert_eq!(damaged_ids.len(), 4);
        for id in &damaged_ids {
            rt.delete_macro(id);
        }
        let remaining: Vec<String> = rt
            .state()
            .macros
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        assert!(remaining.contains(&"good".to_string()));
        assert!(rt.state().issues.is_empty());
        let loaded = crate::macros::load_library_detailed(&path).unwrap();
        assert!(loaded.issues.is_empty(), "{:?}", loaded.issues);
        assert!(loaded.macros.iter().any(|entry| entry.id == "good"));
        assert!(loaded.macros.iter().any(|entry| entry.name == "Fresh"));
        assert!(!loaded
            .macros
            .iter()
            .any(|entry| entry.id == "broken-step"));

        // Restart: deleted damaged entries do not come back.
        let restarted = runtime(&path, Arc::new(Mutex::new(Vec::new())));
        let restarted_ids: Vec<String> = restarted
            .state()
            .macros
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        assert!(restarted_ids.contains(&"good".to_string()));
        assert!(!restarted_ids.iter().any(|id| damaged_ids.contains(id)));
    }

    #[test]
    fn deleting_macro_with_corrupt_bindings_quarantines_and_resets_file() {
        let dir = temp_dir("corrupt-bindings");
        let path = library_path(&dir);
        let macros = vec![MacroDefinition {
            id: "bound".into(),
            name: "Bound".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Button {
                action: MouseAction::Left,
                delay_ms: 0,
            }],
            sequence: None,
        }];
        save_library(&path, &macros).unwrap();
        let lxhub_dir = dir.join("lx-hub");
        let bindings_path = lxhub_dir.join("macro-bindings.json");
        let corrupt_bytes = b"{ this is not valid JSON";
        std::fs::write(&bindings_path, corrupt_bytes).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events.clone());
        assert_eq!(rt.state().macros.len(), 1);

        rt.delete_macro("bound");
        assert!(rt.state().macros.is_empty());
        assert!(load_library(&path).unwrap().is_empty());

        // A clean bindings table replaces the corrupt file so stale bindings
        // can never return after a restart.
        let reset = MacroBindingStore::load(&bindings_path).unwrap();
        assert!(reset.entries().is_empty());
        assert_eq!(reset.invalid_entries(), 0);

        let backups: Vec<_> = std::fs::read_dir(&lxhub_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("macro-bindings.json.corrupt-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(backups[0].path()).unwrap(), corrupt_bytes);

        // Restart: the deleted macro does not come back and bindings stay clean.
        let restarted = runtime(&path, Arc::new(Mutex::new(Vec::new())));
        assert!(restarted.state().macros.is_empty());
        assert!(MacroBindingStore::load(&bindings_path)
            .unwrap()
            .entries()
            .is_empty());
    }
}
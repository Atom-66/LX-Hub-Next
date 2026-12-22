//! Dedicated macro service/listener thread.
//!
//! The service owns the library file and never shares a command queue or lock
//! with the HID++ worker. Passive input capture only runs while recording or
//! Button Spy is active and communicates over channels; it never grabs devices.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;

use lxhub_daemon::evdev::{InputCapture, InputDeviceError, open_input_capture};

use crate::macros::{
    MacroDefinition, MacroDraft, MacroStep, Recorder, RecorderControl, button_slot,
    default_library_path, is_injectable_button, load_library, save_library, validate_library,
};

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

/// Snapshot of the whole macro subsystem pushed to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroState {
    pub macros: Vec<MacroDefinition>,
    pub recording: bool,
    pub spy_enabled: bool,
    pub input: MacroInputStatus,
    pub uinput: MacroUinputStatus,
    pub error: Option<String>,
    pub library_locked: bool,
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
    DeleteMacro(String),
    StartRecording,
    StopRecording,
    SetButtonSpyEnabled(bool),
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
    Status(MacroInputStatus),
    Failed(String),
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
/// capabilities inside the thread, never during application startup.
pub fn spawn_macro_service(emitter: MacroEmitter) -> (MacroSender, Option<JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel::<ServiceInput>();
    let sender = MacroSender { tx: tx.clone() };
    let handle = std::thread::Builder::new()
        .name("lxhub-macros".into())
        .spawn(move || {
            let input_probe: InputProbe = Box::new(probe_input_status);
            let uinput_probe: UinputProbe = Box::new(probe_uinput_capability);
            let mut runtime = match default_library_path() {
                Ok(path) => MacroRuntime::new(path, emitter, input_probe, uinput_probe),
                Err(err) => MacroRuntime::locked(emitter, input_probe, uinput_probe, err),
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
    let capture = open_input_capture();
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

fn unavailable_input(message: impl Into<String>) -> MacroInputStatus {
    MacroInputStatus {
        available: false,
        devices: 0,
        denied: 0,
        permission_denied: false,
        message: Some(message.into()),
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
    locked: bool,
    error: Option<String>,
    recording: bool,
    spy_enabled: bool,
    input: MacroInputStatus,
    uinput: MacroUinputStatus,
    recorder: Recorder,
    next_id: u64,
    capture_stop: Option<Arc<AtomicBool>>,
    capture_handle: Option<JoinHandle<()>>,
    generation: u64,
    emitter: MacroEmitter,
    input_probe: InputProbe,
    uinput_probe: UinputProbe,
}

impl MacroRuntime {
    fn new(
        path: PathBuf,
        emitter: MacroEmitter,
        input_probe: InputProbe,
        uinput_probe: UinputProbe,
    ) -> Self {
        let (macros, error, locked) = match load_library(&path) {
            Ok(macros) => (macros, None, false),
            Err(err) => (Vec::new(), Some(err), true),
        };
        Self {
            path: Some(path),
            macros,
            locked,
            error,
            recording: false,
            spy_enabled: false,
            input: input_probe(),
            uinput: match uinput_probe() {
                Ok(()) => MacroUinputStatus {
                    available: true,
                    message: None,
                },
                Err(err) => unavailable_uinput(err),
            },
            recorder: Recorder::new(),
            next_id: 1,
            capture_stop: None,
            capture_handle: None,
            generation: 0,
            emitter,
            input_probe,
            uinput_probe,
        }
    }

    fn locked(
        emitter: MacroEmitter,
        input_probe: InputProbe,
        uinput_probe: UinputProbe,
        error: String,
    ) -> Self {
        let input = input_probe();
        let uinput = match uinput_probe() {
            Ok(()) => MacroUinputStatus {
                available: true,
                message: None,
            },
            Err(err) => unavailable_uinput(err),
        };
        Self {
            path: None,
            macros: Vec::new(),
            locked: true,
            error: Some(error),
            recording: false,
            spy_enabled: false,
            input,
            uinput,
            recorder: Recorder::new(),
            next_id: 1,
            capture_stop: None,
            capture_handle: None,
            generation: 0,
            emitter,
            input_probe,
            uinput_probe,
        }
    }

    fn emit(&self, event: MacroEvent) {
        (self.emitter)(event);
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
            recording: self.recording,
            spy_enabled: self.spy_enabled,
            input: self.input.clone(),
            uinput: self.uinput.clone(),
            error: self.error.clone(),
            library_locked: self.locked,
        }
    }

    fn publish(&self) {
        self.emit(MacroEvent::State(self.state()));
    }

    fn refresh_probes(&mut self) {
        if !self.listener_active() {
            self.input = (self.input_probe)();
        }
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

    fn ensure_listener(&mut self, tx: &Sender<ServiceInput>) -> Result<(), String> {
        if self.listener_active() {
            return Ok(());
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let stop = Arc::new(AtomicBool::new(false));
        let sender = tx.clone();
        let stop_thread = stop.clone();
        match std::thread::Builder::new()
            .name("lxhub-input-spy".into())
            .spawn(move || run_listener(sender, generation, stop_thread))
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
    }

    fn run(&mut self, rx: Receiver<ServiceInput>, tx: Sender<ServiceInput>) {
        self.refresh_probes();
        self.publish();
        while let Ok(message) = rx.recv() {
            match message {
                ServiceInput::Command(MacroCommand::Shutdown) => {
                    self.stop_listener();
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
    }

    fn handle_command(&mut self, command: MacroCommand, tx: &Sender<ServiceInput>) {
        match command {
            MacroCommand::Shutdown => self.stop_listener(),
            MacroCommand::List => {
                self.refresh_probes();
                self.publish();
            }
            MacroCommand::SaveMacro(draft) => self.save_macro(draft),
            MacroCommand::DeleteMacro(id) => self.delete_macro(&id),
            MacroCommand::StartRecording => self.start_recording(tx),
            MacroCommand::StopRecording => self.stop_recording(),
            MacroCommand::SetButtonSpyEnabled(enabled) => self.set_spy_enabled(enabled, tx),
        }
    }

    fn save_macro(&mut self, draft: MacroDraft) {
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
        let name = draft.name.trim().to_string();
        if draft.id.trim().is_empty() {
            let id = self.next_id(&candidate);
            candidate.push(MacroDefinition {
                id,
                name,
                mode: draft.mode,
                steps: draft.steps,
            });
        } else {
            let Some(existing) = candidate.iter_mut().find(|entry| entry.id == draft.id) else {
                self.toast(format!("Macro `{}` was not found", draft.id), true);
                return;
            };
            existing.name = name;
            existing.mode = draft.mode;
            existing.steps = draft.steps;
        }
        if let Err(err) = validate_library(&candidate) {
            self.toast(err, true);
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
        self.macros = candidate;
        self.publish();
        self.toast("Macro saved", false);
    }

    fn delete_macro(&mut self, id: &str) {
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
        self.macros = candidate;
        self.publish();
        self.toast("Macro deleted", false);
    }

    fn start_recording(&mut self, tx: &Sender<ServiceInput>) {
        if self.recording {
            return;
        }
        self.refresh_probes();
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
        self.recorder = Recorder::new();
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
        if !self.spy_enabled {
            self.stop_listener();
        }
        self.publish();
    }

    fn set_spy_enabled(&mut self, enabled: bool, tx: &Sender<ServiceInput>) {
        if enabled {
            self.refresh_probes();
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
            if !self.recording {
                self.stop_listener();
            }
        }
        self.publish();
    }

    fn handle_capture(&mut self, message: CaptureMessage, tx: &Sender<ServiceInput>) {
        match message {
            CaptureMessage::Input(input) => self.handle_input(input),
            CaptureMessage::Status(status) => {
                self.input = status;
                if !self.input.available && (self.recording || self.spy_enabled) {
                    if self.recording {
                        self.recording = false;
                        let (steps, skipped) = self.recorder.finish();
                        if !steps.is_empty() {
                            self.emit(MacroEvent::Capture { steps, skipped });
                        }
                    }
                    self.spy_enabled = false;
                    self.stop_listener();
                    let message = self
                        .input
                        .message
                        .clone()
                        .unwrap_or_else(|| "Input capture is unavailable".into());
                    self.publish();
                    self.toast(message, true);
                }
            }
            CaptureMessage::Failed(message) => {
                self.input = unavailable_input(message.clone());
                if self.recording {
                    self.recording = false;
                    let (steps, skipped) = self.recorder.finish();
                    if !steps.is_empty() {
                        self.emit(MacroEvent::Capture { steps, skipped });
                    }
                }
                self.spy_enabled = false;
                self.stop_listener();
                self.publish();
                self.toast(message, true);
                let _ = tx;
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

fn run_listener(sender: Sender<ServiceInput>, generation: u64, stop: Arc<AtomicBool>) {
    let mut capture = open_input_capture();
    if !capture.is_available() {
        let _ = sender.send(ServiceInput::Capture {
            generation,
            message: CaptureMessage::Status(public_input_status(&capture)),
        });
        return;
    }
    while !stop.load(Ordering::Relaxed) {
        if let Err(err) = capture.wait(50) {
            let _ = sender.send(ServiceInput::Capture {
                generation,
                message: CaptureMessage::Failed(err),
            });
            return;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match capture.drain() {
            Ok(events) => {
                for input in events {
                    let _ = sender.send(ServiceInput::Capture {
                        generation,
                        message: CaptureMessage::Input(input),
                    });
                }
            }
            Err(err) => {
                let _ = sender.send(ServiceInput::Capture {
                    generation,
                    message: CaptureMessage::Failed(err),
                });
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::{MacroMode, library_path};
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
        });
        assert_eq!(std::fs::read(&path).unwrap(), b"not-json");
    }

    #[test]
    fn recording_and_spy_fail_gracefully_without_input_access() {
        let dir = temp_dir("input-denied");
        let path = library_path(&dir);
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut rt = runtime(&path, events.clone());
        let (tx, _rx) = mpsc::channel();
        rt.handle_command(MacroCommand::StartRecording, &tx);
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
        });
        assert!(rt.state().macros.is_empty());
        let _ = Key::Pause;
    }
}

//! Thin Tauri v2 command handlers.
//!
//! Every command simply forwards a [`Command`] onto the dedicated HID++ worker
//! thread through the managed [`WorkerChannel`]; none of them perform device
//! I/O on the UI thread or block waiting for a reply.

use std::sync::mpsc::Sender;

use tauri::State;

use lxhub_core::PollingRate;

use crate::messages::Command;
use crate::view::BootstrapView;

/// Managed state holding the send half of the worker command channel.
pub struct WorkerChannel {
    tx: Sender<Command>,
}

impl WorkerChannel {
    /// Wraps a command sender for Tauri's managed state.
    pub fn new(tx: Sender<Command>) -> Self {
        Self { tx }
    }

    fn send(&self, command: Command) -> Result<(), String> {
        self.tx.send(command).map_err(|_| "HID++ worker is not running".to_string())
    }
}

/// Static brand + assignable-action metadata fetched once at startup.
#[tauri::command]
pub fn get_bootstrap() -> BootstrapView {
    BootstrapView::new()
}

/// Rescan `/dev/hidraw*` and repopulate the device switcher.
#[tauri::command]
pub async fn refresh_devices(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RefreshDevices)
}

/// Open the given hidraw node as the active device.
#[tauri::command]
pub async fn select_device(path: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SelectDevice(path))
}

/// Apply a live sensor DPI value.
#[tauri::command]
pub async fn set_dpi(dpi: u16, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetDpi(dpi))
}

/// Switch the active onboard DPI stage (0-based).
#[tauri::command]
pub async fn set_active_stage(index: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetActiveStage(index))
}

/// Persist a new value for one onboard DPI stage.
#[tauri::command]
pub async fn edit_stage_dpi(
    stage: u8,
    dpi: u16,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::EditStageDpi { stage, dpi })
}

/// Apply a live polling rate, rejecting unsupported hertz values.
#[tauri::command]
pub async fn set_rate(hz: u16, state: State<'_, WorkerChannel>) -> Result<(), String> {
    let rate = PollingRate::from_hz(hz)
        .ok_or_else(|| format!("Unsupported polling rate: {hz} Hz"))?;
    state.send(Command::SetRate(rate))
}

/// Rebind one physical button using an action token.
#[tauri::command]
pub async fn assign_action(
    button: u8,
    token: String,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::AssignAction { button, token })
}

/// Make an onboard profile slot active.
#[tauri::command]
pub async fn activate_profile(slot: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ActivateProfile(slot))
}

/// Read every onboard profile from the device.
#[tauri::command]
pub async fn refresh_profiles(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RefreshProfiles)
}

/// Write a JSON backup of every onboard profile to the given path.
#[tauri::command]
pub async fn backup_profiles(path: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::Backup(path))
}

/// Restore profiles from a JSON backup at the given path.
#[tauri::command]
pub async fn restore_profiles(path: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::Restore(path))
}

/// Push a lighting effect to one RGB zone (kind: 0 off, 1 static, 2 breathing, 3 cycle, 4 wave).
#[tauri::command]
pub async fn apply_lighting(
    zone: u8,
    kind: u8,
    r: u8,
    g: u8,
    b: u8,
    period_ms: u16,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::ApplyLighting {
        zone,
        kind: kind.min(4),
        rgb: (r, g, b),
        period_ms,
    })
}

/// Build a privacy-safe diagnostics report from the current session.
#[tauri::command]
pub async fn refresh_diagnostics(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::BuildDiagnostics)
}

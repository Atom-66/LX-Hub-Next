//! Thin Tauri v2 command handlers.
//!
//! Every command simply forwards a [`Command`] onto the dedicated HID++ worker
//! thread through the managed [`WorkerChannel`]; none of them perform device
//! I/O on the UI thread or block waiting for a reply.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use tauri::{Manager, State};

use lxhub_core::{Key, KeyModifiers, KeyboardBinding, PollingRate};
use lxhub_hidpp::CancelSignal;

use crate::automation::{LiveLightingMode, RuleDraft};
use crate::autostart;
use crate::desktop;
use crate::macro_service::{MacroCommand, MacroSender};
use crate::macros::{MacroDraft, RecordOptions};
use crate::messages::Command;
use crate::update::{UpdateManager, UpdatePreferences, UpdateStatus};
use crate::view::{AutostartView, BootstrapView};

/// Managed state holding the send half of the worker command channel.
pub struct WorkerChannel {
    tx: Sender<Command>,
    cancel: CancelSignal,
}

impl WorkerChannel {
    /// Wraps a command sender for Tauri's managed state.
    pub fn new(tx: Sender<Command>, cancel: CancelSignal) -> Self {
        Self { tx, cancel }
    }

    /// Advances the device-switch epoch so any in-flight HID++ I/O for the
    /// previous device aborts immediately instead of blocking on a timeout.
    pub(crate) fn cancel_in_flight(&self) -> u64 {
        self.cancel.advance()
    }

    fn send(&self, command: Command) -> Result<(), String> {
        self.tx
            .send(command)
            .map_err(|_| "HID++ worker is not running".to_string())
    }
}

/// Managed sender for the dedicated macro service thread.
pub struct MacroChannel {
    sender: MacroSender,
}

impl MacroChannel {
    pub fn new(sender: MacroSender) -> Self {
        Self { sender }
    }

    fn send(&self, command: MacroCommand) -> Result<(), String> {
        self.sender.send(command)
    }

    /// Emergency stop for every active macro and all pressed virtual keys.
    pub fn stop_all(&self) -> Result<(), String> {
        self.sender.send(MacroCommand::StopAll)
    }
}

/// Runtime flags gathered during setup and shared with command handlers.
#[derive(Default)]
pub struct RuntimeFlags {
    /// Whether the system tray icon was created successfully this run.
    pub tray_available: AtomicBool,
}

/// Completes a window-close request after the frontend confirmed there are no
/// unsaved changes: hides to the tray when available, otherwise exits the app.
#[tauri::command]
pub fn confirm_window_close(
    app: tauri::AppHandle,
    flags: State<'_, Arc<RuntimeFlags>>,
) -> Result<(), String> {
    if flags.tray_available.load(Ordering::Relaxed) {
        if let Some(window) = app.get_webview_window("main") {
            window.hide().map_err(|err| err.to_string())?;
        }
    } else {
        app.exit(0);
    }
    Ok(())
}

/// Reports whether "Start LX-Hub at login" is available and currently enabled.
#[tauri::command]
pub fn get_autostart(flags: State<'_, Arc<RuntimeFlags>>) -> AutostartView {
    let tray_available = flags.tray_available.load(Ordering::Relaxed);
    let supported = autostart::supported() && tray_available;
    let enabled = supported
        && autostart::config_home()
            .map(|home| autostart::is_enabled(&home))
            .unwrap_or(false);
    AutostartView {
        enabled,
        supported,
        tray_available,
    }
}

/// Enables or disables "Start LX-Hub at login" (XDG autostart on Linux).
#[tauri::command]
pub fn set_autostart(
    enabled: bool,
    flags: State<'_, Arc<RuntimeFlags>>,
) -> Result<AutostartView, String> {
    let tray_available = flags.tray_available.load(Ordering::Relaxed);
    if !autostart::supported() || !tray_available {
        return Err(
            "Start at login needs a system tray and is only available on Linux".to_string(),
        );
    }
    let home = autostart::config_home()
        .ok_or_else(|| "Cannot locate the XDG config directory (HOME is unset)".to_string())?;
    if enabled {
        let exec = autostart::exec_line()?;
        autostart::enable(&home, &exec)?;
    } else {
        autostart::disable(&home)?;
    }
    // Report the real on-disk state rather than echoing the request.
    Ok(AutostartView {
        enabled: autostart::is_enabled(&home),
        supported: true,
        tray_available: true,
    })
}

/// Static brand + assignable-action metadata fetched once at startup.
#[tauri::command]
pub fn get_bootstrap() -> BootstrapView {
    BootstrapView::new()
}

/// Returns the current in-app update status.
#[tauri::command]
pub fn get_update_status(state: State<'_, Arc<UpdateManager>>) -> UpdateStatus {
    state.snapshot()
}

/// Checks the GitHub Releases API on explicit request.
#[tauri::command]
pub async fn check_for_updates(
    state: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateStatus, String> {
    let manager = state.inner().clone();
    Ok(manager.check(false).await)
}

/// Downloads the update into the persistent cache with progress events.
#[tauri::command]
pub async fn download_update(state: State<'_, Arc<UpdateManager>>) -> Result<UpdateStatus, String> {
    let manager = state.inner().clone();
    Ok(manager.download_update().await)
}

/// Downloads (if needed), verifies and installs an AppImage update.
#[tauri::command]
pub async fn install_update(state: State<'_, Arc<UpdateManager>>) -> Result<UpdateStatus, String> {
    let manager = state.inner().clone();
    Ok(manager.install_update().await)
}

/// Cancels an in-flight update download.
#[tauri::command]
pub fn cancel_update_download(state: State<'_, Arc<UpdateManager>>) -> UpdateStatus {
    state.cancel_download()
}

/// Restores the previous AppImage version from its sibling backup and restarts.
#[tauri::command]
pub fn rollback_update(
    app: tauri::AppHandle,
    state: State<'_, Arc<UpdateManager>>,
) -> UpdateStatus {
    let manager = state.inner().clone();
    let status = manager.rollback_update();
    if status.phase == "installed_restart_required" {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(800));
            crate::restart::request_restart(app);
        });
    }
    status
}

/// Returns persisted update preferences.
#[tauri::command]
pub fn get_update_preferences(state: State<'_, Arc<UpdateManager>>) -> UpdatePreferences {
    state.snapshot().prefs
}

/// Persists update preferences atomically and returns the updated status.
#[tauri::command]
pub fn set_update_preferences(
    prefs: UpdatePreferences,
    state: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateStatus, String> {
    state.inner().set_preferences(prefs)
}

/// Restarts the application after an update was installed.
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    crate::restart::request_restart(app);
}

/// Sends one localized freedesktop desktop notification without blocking.
#[tauri::command]
pub fn notify_desktop(summary: String, body: String) -> Result<(), String> {
    if summary.trim().is_empty() {
        return Err("notification summary is empty".into());
    }
    desktop::spawn_notification(summary, body);
    Ok(())
}

/// Rescan `/dev/hidraw*` and repopulate the device switcher.
#[tauri::command]
pub async fn refresh_devices(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RefreshDevices)
}

/// Open the given hidraw node (or receiver slot selector) as the active device.
#[tauri::command]
pub async fn select_device(
    path: String,
    device_index: Option<u8>,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    // Cancel in-flight polling/handshake for the previous device first, then
    // queue the switch so the next read slice aborts immediately.
    let epoch = state.cancel_in_flight();
    let device_index = device_index
        .unwrap_or_else(|| lxhub_hidpp::parse_device_selector(&path).1);
    state.send(Command::SelectDevice {
        path,
        device_index,
        epoch,
    })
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

/// Append one DPI level to the active profile.
#[tauri::command]
pub async fn add_dpi_level(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::AddDpiLevel)
}

/// Remove the DPI level at `index` from the active profile.
#[tauri::command]
pub async fn remove_dpi_level(index: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RemoveDpiLevel { index })
}

/// Restore the factory-style DPI ladder for the active profile.
#[tauri::command]
pub async fn reset_dpi_levels(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ResetDpiLevels)
}

/// Apply a live polling rate, rejecting unsupported hertz values.
#[tauri::command]
pub async fn set_rate(hz: u16, state: State<'_, WorkerChannel>) -> Result<(), String> {
    let rate =
        PollingRate::from_hz(hz).ok_or_else(|| format!("Unsupported polling rate: {hz} Hz"))?;
    state.send(Command::SetRate(rate))
}

/// Rebind one physical button using an action token.
#[tauri::command]
pub async fn assign_action(
    button: u8,
    layer: u8,
    token: String,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::AssignAction {
        button,
        layer,
        token,
    })
}

/// Remove a software macro binding and restore the previous hardware action.
#[tauri::command]
pub async fn unbind_macro(
    button: u8,
    layer: u8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::UnassignMacro { button, layer })
}

/// Rebind one physical button to a keyboard shortcut.
#[tauri::command]
pub async fn assign_keybind(
    button: u8,
    layer: u8,
    key: Key,
    modifiers: KeyModifiers,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    let binding = KeyboardBinding::new(modifiers, key);
    state.send(Command::AssignKeybind {
        button,
        layer,
        binding,
    })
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

/// Create a profile in the first free onboard slot.
#[tauri::command]
pub async fn create_profile(name: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::CreateProfile(name))
}

/// Disable the profile in `slot` (at least one profile always stays active).
#[tauri::command]
pub async fn delete_profile(slot: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::DeleteProfile { slot })
}

/// Copy one enabled onboard profile into another enabled slot.
#[tauri::command]
pub async fn copy_profile(
    source: u8,
    target: u8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::CopyProfile { source, target })
}

/// Export one onboard profile as a native portability JSON file.
#[tauri::command]
pub async fn export_profile(
    slot: u8,
    path: String,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::ExportProfile { slot, path })
}

/// Import a native or compatible `.g502profile` file into an enabled slot.
#[tauri::command]
pub async fn import_profile(
    slot: u8,
    path: String,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::ImportProfile { slot, path })
}

/// Initialize an empty, disabled, or unreadable slot with factory defaults.
#[tauri::command]
pub async fn init_profile(slot: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::InitProfile { slot })
}

/// Restore factory-style defaults into every onboard profile slot.
#[tauri::command]
pub async fn restore_default_profiles(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RestoreDefaultProfiles)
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
/// `r`/`g`/`b` are the unscaled colour; `brightness` (0..=100) is applied by the backend.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn apply_lighting(
    zone: u8,
    kind: u8,
    r: u8,
    g: u8,
    b: u8,
    brightness: u8,
    period_ms: u16,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::ApplyLighting {
        zone,
        kind: kind.min(4),
        rgb: (r, g, b),
        brightness: brightness.min(100),
        period_ms,
    })
}

/// Set the SmartShift wheel mode (0 adaptive, 1 free-spin, 2 ratchet) and threshold (0..=50).
#[tauri::command]
pub async fn set_smart_shift(
    mode: u8,
    threshold: u8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetSmartShift {
        mode: mode.min(2),
        threshold: threshold.min(50),
    })
}

/// Toggle high-resolution scrolling and/or inverted direction on the HiRes wheel.
#[tauri::command]
pub async fn set_wheel_mode(
    hi_res: bool,
    inverted: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetWheelMode { hi_res, inverted })
}

/// Build a privacy-safe diagnostics report from the current session.
#[tauri::command]
pub async fn refresh_diagnostics(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::BuildDiagnostics)
}

/// Enable or disable the equalizer (disabling tears down the virtual sink).
#[tauri::command]
pub async fn set_eq_enabled(enabled: bool, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetEqEnabled(enabled))
}

/// Set one equalizer band (0-based index, gain in dB; clamped by the core model).
#[tauri::command]
pub async fn set_eq_band(
    band: u8,
    gain_db: i8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetEqBand { band, gain_db })
}

/// Configure equalizer preamp mode (automatic headroom or manual gain in dB).
#[tauri::command]
pub async fn set_eq_preamp(
    preamp_db: f32,
    auto_preamp: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetEqPreamp {
        preamp_db,
        auto_preamp,
    })
}

/// Apply a built-in equalizer preset by name (flat, fps, bass, voice).
#[tauri::command]
pub async fn apply_eq_preset(name: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ApplyEqPreset(name))
}

/// Save the current equalizer curve as a custom profile.
#[tauri::command]
pub async fn save_eq_profile(
    name: String,
    bands: Vec<i8>,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SaveEqProfile { name, bands })
}

/// Rename and/or update the bands of an existing custom equalizer profile.
#[tauri::command]
pub async fn update_eq_profile(
    id: String,
    name: String,
    bands: Vec<i8>,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::UpdateEqProfile { id, name, bands })
}

/// Delete a custom equalizer profile (built-in presets are rejected).
#[tauri::command]
pub async fn delete_eq_profile(id: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::DeleteEqProfile { id })
}

/// Apply an equalizer profile (built-in or custom) by id.
#[tauri::command]
pub async fn apply_eq_profile(id: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ApplyEqProfile { id })
}

/// Reset an equalizer profile (built-in: factory curve; custom: flat).
#[tauri::command]
pub async fn reset_eq_profile(id: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ResetEqProfile { id })
}

/// Remove all custom equalizer profiles and restore factory presets.
#[tauri::command]
pub async fn restore_default_eq_profiles(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RestoreDefaultEqProfiles)
}

/// Set the headset sidetone (mic monitoring) level, 0..=100.
#[tauri::command]
pub async fn set_sidetone(level: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetSidetone(level.min(100)))
}

/// Set the microphone gain as a percentage, 0..=100.
#[tauri::command]
pub async fn set_mic_gain(percent: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetMicGain(percent.min(100)))
}

/// Mute or unmute the microphone.
#[tauri::command]
pub async fn set_mic_mute(muted: bool, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetMicMute(muted))
}

/// Set playback volume as a percentage, 0..=100.
#[tauri::command]
pub async fn set_output_volume(percent: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetOutputVolume(percent.min(100)))
}

/// Mute or unmute playback output.
#[tauri::command]
pub async fn set_output_mute(muted: bool, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetOutputMute(muted))
}

/// Enable or disable virtual surround when supported.
#[tauri::command]
pub async fn set_surround(enabled: bool, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetSurround(enabled))
}

/// Rediscover matching PipeWire sinks and sources.
#[tauri::command]
pub async fn refresh_audio_nodes(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RefreshAudioNodes)
}

/// Select a matching PipeWire sink or source by node name.
#[tauri::command]
pub async fn select_audio_node(
    kind: String,
    node_name: String,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    if !matches!(kind.as_str(), "sink" | "source") {
        return Err("audio node kind must be 'sink' or 'source'".to_string());
    }
    state.send(Command::SelectAudioNode { kind, node_name })
}

/// Rewrite and reload the PipeWire equalizer filter-chain graph.
#[tauri::command]
pub async fn reload_eq_graph(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ReloadEqGraph)
}

/// Set the headset inactivity auto-sleep timer in minutes (0 = never).
#[tauri::command]
pub async fn set_auto_sleep(minutes: u8, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetAutoSleep(minutes.min(90)))
}

/// Re-probe audio state (battery / mixer) for the active device.
#[tauri::command]
pub async fn refresh_audio(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::RefreshAudio)
}

/// Enable or disable keyboard Game Mode (blocks the Windows/Menu keys).
#[tauri::command]
pub async fn set_game_mode(enabled: bool, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetGameMode(enabled))
}

/// Press or release one G-key (0-based index) as a software hotkey.
#[tauri::command]
pub async fn set_g_key(
    key: u8,
    pressed: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetGKey { key, pressed })
}

/// Press or release one M-key (0-based index) as a mode key.
#[tauri::command]
pub async fn set_m_key(
    key: u8,
    pressed: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetMKey { key, pressed })
}

/// Set one per-key RGB zone and commit the frame.
#[tauri::command]
pub async fn set_per_key_color(
    zone: u8,
    r: u8,
    g: u8,
    b: u8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetPerKeyColor { zone, r, g, b })
}

/// Set keyboard backlight brightness, 0..=100.
#[tauri::command]
pub async fn set_keyboard_brightness(
    brightness: u8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetKeyboardBrightness(brightness.min(100)))
}

/// Switch the keyboard backlight between automatic (ambient light) and held
/// manual mode.
#[tauri::command]
pub async fn set_keyboard_backlight_mode(
    automatic: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetKeyboardBacklightMode(automatic))
}

/// Toggle battery power saving on the keyboard backlight.
#[tauri::command]
pub async fn set_keyboard_backlight_power_save(
    enabled: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetKeyboardBacklightPowerSave(enabled))
}

/// Set the keyboard backlight fade-out duration in seconds (multiple of 5).
#[tauri::command]
pub async fn set_keyboard_backlight_duration(
    seconds: u16,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetKeyboardBacklightDuration(seconds))
}

/// Set hardware brightness through HID++ 0x8040 BrightnessControl.
#[tauri::command]
pub async fn set_brightness(
    percent: u8,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetBrightness(percent.min(100)))
}

/// Request the current automation state and rule list over the event channel.
#[tauri::command]
pub async fn get_automation_state(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::GetAutomationState)
}

/// Start or stop background automation.
#[tauri::command]
pub async fn set_automation_enabled(
    enabled: bool,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetAutomationEnabled(enabled))
}

/// Request the current automation rule list over the event channel.
#[tauri::command]
pub async fn list_rules(state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::ListRules)
}

/// Create or update one automation rule.
#[tauri::command]
pub async fn save_rule(rule: RuleDraft, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SaveRule(rule))
}

/// Delete one automation rule by id.
#[tauri::command]
pub async fn delete_rule(id: String, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::DeleteRule(id))
}

/// Change the global live lighting mode.
#[tauri::command]
pub async fn set_live_lighting_mode(
    mode: LiveLightingMode,
    state: State<'_, WorkerChannel>,
) -> Result<(), String> {
    state.send(Command::SetLiveLightingMode(mode))
}

/// Enable or disable the Valve GSI listener.
#[tauri::command]
pub async fn set_gsi_enabled(enabled: bool, state: State<'_, WorkerChannel>) -> Result<(), String> {
    state.send(Command::SetGsiEnabled(enabled))
}

/// Request the saved macro library and fresh capability status.
#[tauri::command]
pub async fn list_macros(state: State<'_, MacroChannel>) -> Result<(), String> {
    state.send(MacroCommand::List)
}

/// Create or update one saved macro. An empty draft id creates a new entry.
#[tauri::command]
pub async fn save_macro(draft: MacroDraft, state: State<'_, MacroChannel>) -> Result<(), String> {
    state.send(MacroCommand::SaveMacro(draft))
}

/// Save the edited macro and immediately bind it to one physical button.
#[tauri::command]
pub async fn save_macro_and_assign(
    draft: MacroDraft,
    button: u8,
    layer: u8,
    state: State<'_, MacroChannel>,
) -> Result<(), String> {
    state.send(MacroCommand::SaveMacroAndAssign {
        draft,
        button,
        layer,
    })
}

/// Delete one saved macro by id.
#[tauri::command]
pub async fn delete_macro(id: String, state: State<'_, MacroChannel>) -> Result<(), String> {
    state.send(MacroCommand::DeleteMacro(id))
}

/// Start passive input recording on the macro service.
#[tauri::command]
pub async fn start_macro_recording(
    options: Option<RecordOptions>,
    state: State<'_, MacroChannel>,
) -> Result<(), String> {
    state.send(MacroCommand::StartRecording(options.unwrap_or_default()))
}

/// Emergency kill-switch: stop every active macro and release all keys.
#[tauri::command]
pub async fn stop_all_macros(state: State<'_, MacroChannel>) -> Result<(), String> {
    state.stop_all()
}

/// Preview a saved macro once through the playback engine.
#[tauri::command]
pub async fn play_macro(id: String, state: State<'_, MacroChannel>) -> Result<(), String> {
    state.send(MacroCommand::PlayTest(id))
}

/// Stop passive input recording and emit the captured draft.
#[tauri::command]
pub async fn stop_macro_recording(state: State<'_, MacroChannel>) -> Result<(), String> {
    state.send(MacroCommand::StopRecording)
}

/// Enable or disable passive mouse-button reporting for Button Spy.
#[tauri::command]
pub async fn set_button_spy_enabled(
    enabled: bool,
    state: State<'_, MacroChannel>,
) -> Result<(), String> {
    state.send(MacroCommand::SetButtonSpyEnabled(enabled))
}

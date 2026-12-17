//! LX-Hub desktop entry point (Tauri v2).
//!
//! The WebView never touches HID++ directly: every command handler in `ipc`
//! posts an owned [`Command`] onto a dedicated worker thread, and the worker
//! pushes [`Event`]s back which are mapped to `UiEvent`s and emitted to the
//! frontend as `lxhub://event` Tauri events.
//!
//! Closing the window only hides it to the system tray; the worker keeps running
//! while hidden and `Command::Shutdown` is sent only when the app actually exits
//! (tray Quit or an OS shutdown request).

mod actions;
mod audio;
mod autostart;
mod automation;
mod backup;
#[cfg(debug_assertions)]
mod calibration;
mod desktop;
mod ipc;
mod macro_service;
mod macros;
mod messages;
mod profile_io;
mod report;
mod session;
mod session_audio;
mod session_keyboard;
mod session_open;
mod session_ops;
mod session_probe;
mod session_profiles;
mod tray;
mod update;
mod view;
mod worker;

use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};

use tauri::{Emitter, Manager};

use crate::macro_service::MacroCommand;
use crate::messages::{Command, Event};

/// Whether LX-Hub was launched to start minimized in the tray (`--hidden`).
fn start_hidden() -> bool {
    std::env::args()
        .skip(1)
        .any(|arg| arg == "--hidden" || arg == "--minimized")
}

fn main() {
    let (tx_cmd, rx_cmd) = mpsc::channel::<Command>();
    let shutdown_tx = tx_cmd.clone();
    let macro_shutdown_tx: Arc<Mutex<Option<macro_service::MacroSender>>> =
        Arc::new(Mutex::new(None));
    let macro_shutdown_setup = macro_shutdown_tx.clone();
    let flags = Arc::new(ipc::RuntimeFlags::default());
    let hidden = start_hidden();

    let app = tauri::Builder::default()
        .manage(ipc::WorkerChannel::new(tx_cmd.clone()))
        .manage(flags.clone())
        .invoke_handler(tauri::generate_handler![
            #[cfg(debug_assertions)]
            calibration::list_calibration_models,
            #[cfg(debug_assertions)]
            calibration::save_calibration_spots,
            ipc::get_bootstrap,
            ipc::check_for_updates,
            ipc::notify_desktop,
            ipc::refresh_devices,
            ipc::select_device,
            ipc::set_dpi,
            ipc::set_active_stage,
            ipc::edit_stage_dpi,
            ipc::add_dpi_level,
            ipc::remove_dpi_level,
            ipc::reset_dpi_levels,
            ipc::set_rate,
            ipc::assign_action,
            ipc::assign_keybind,
            ipc::activate_profile,
            ipc::create_profile,
            ipc::delete_profile,
            ipc::copy_profile,
            ipc::export_profile,
            ipc::import_profile,
            ipc::init_profile,
            ipc::restore_default_profiles,
            ipc::refresh_profiles,
            ipc::backup_profiles,
            ipc::restore_profiles,
            ipc::apply_lighting,
            ipc::set_smart_shift,
            ipc::set_wheel_mode,
            ipc::set_eq_band,
            ipc::apply_eq_preset,
            ipc::save_eq_profile,
            ipc::update_eq_profile,
            ipc::delete_eq_profile,
            ipc::apply_eq_profile,
            ipc::reset_eq_profile,
            ipc::restore_default_eq_profiles,
            ipc::set_sidetone,
            ipc::set_mic_gain,
            ipc::set_mic_mute,
            ipc::set_output_volume,
            ipc::set_output_mute,
            ipc::set_surround,
            ipc::refresh_audio_nodes,
            ipc::select_audio_node,
            ipc::reload_eq_graph,
            ipc::set_auto_sleep,
            ipc::refresh_audio,
            ipc::set_game_mode,
            ipc::set_g_key,
            ipc::set_m_key,
            ipc::set_per_key_color,
            ipc::set_keyboard_brightness,
            ipc::get_automation_state,
            ipc::set_automation_enabled,
            ipc::list_rules,
            ipc::save_rule,
            ipc::delete_rule,
            ipc::set_live_lighting_mode,
            ipc::set_gsi_enabled,
            ipc::refresh_diagnostics,
            ipc::get_autostart,
            ipc::set_autostart,
            ipc::list_macros,
            ipc::save_macro,
            ipc::delete_macro,
            ipc::start_macro_recording,
            ipc::stop_macro_recording,
            ipc::set_button_spy_enabled,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    // Hide to tray instead of exiting so the HID++ worker stays alive.
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            // Build the tray; record failure so the UI can hide the feature
            // instead of reporting a false success.
            let tray_ok = tray::setup(app).is_ok();
            flags.tray_available.store(tray_ok, Ordering::Relaxed);

            let handle = app.handle().clone();
            let macro_handle = handle.clone();
            let emitter: worker::Emitter = Box::new(move |event: Event| {
                match &event {
                    Event::Snapshot(snapshot) => tray::update_tooltip(&handle, Some(snapshot)),
                    Event::Disconnected => tray::update_tooltip(&handle, None),
                    _ => {}
                }
                let payload = view::from_event(event);
                let _ = handle.emit("lxhub://event", payload);
            });
            let _worker = worker::spawn_worker(rx_cmd, tx_cmd.clone(), emitter);
            // Kick off initial discovery once the worker is running.
            let _ = tx_cmd.send(Command::RefreshDevices);

            let macro_emitter: macro_service::MacroEmitter = Box::new(move |event| {
                let payload = view::from_macro_event(event);
                let _ = macro_handle.emit("lxhub://event", payload);
            });
            let (macro_sender, _macro_worker) = macro_service::spawn_macro_service(macro_emitter);
            if let Ok(mut slot) = macro_shutdown_setup.lock() {
                *slot = Some(macro_sender.clone());
            }
            app.manage(ipc::MacroChannel::new(macro_sender));

            // Show the window unless we were launched hidden *and* the tray exists;
            // a hidden launch without a tray would otherwise strand the user.
            if !hidden || !tray_ok {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build the LX-Hub window");

    app.run(move |_handle, event| {
        if matches!(event, tauri::RunEvent::ExitRequested { .. }) {
            let _ = shutdown_tx.send(Command::Shutdown);
            if let Ok(slot) = macro_shutdown_tx.lock()
                && let Some(sender) = slot.as_ref()
            {
                let _ = sender.send(MacroCommand::Shutdown);
            }
        }
    });
}

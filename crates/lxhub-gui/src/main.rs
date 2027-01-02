//! LX-Hub-Next desktop entry point (Tauri v2).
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
mod assets;
mod audio;
mod audio_events;
mod automation;
mod autostart;
mod backup;
#[cfg(debug_assertions)]
mod calibration;
mod demo;
mod desktop;
mod hotplug;
mod instance;
mod ipc;
mod lighting_store;
mod macro_bindings;
mod macro_input;
mod macro_playback;
mod macro_service;
mod macros;
mod messages;
mod profile_io;
mod report;
mod restart;
mod resume;
mod session;
mod session_audio;
mod session_keyboard;
mod session_lighting;
mod session_open;
mod session_ops;
mod session_probe;
mod session_profiles;
mod shutdown;
mod startup_diag;
mod tray;
mod update;
mod view;
#[cfg(test)]
mod wire_tests;
mod worker;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};

use tauri::{Emitter, Manager};

use crate::macro_service::MacroCommand;
use crate::messages::{Command, Event};

/// Whether LX-Hub-Next was launched to start minimized in the tray (`--hidden`).
fn start_hidden() -> bool {
    std::env::args()
        .skip(1)
        .any(|arg| arg == "--hidden" || arg == "--minimized")
}

fn main() {
    // Headless maintenance/test entry points: they do not initialize GTK or
    // the webview, so they work over SSH and in CI without a display.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--diagnose-device") {
        std::process::exit(startup_diag::run());
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("{} {}", lxhub_core::APP_NAME, env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|arg| arg == "--assets-status") {
        println!(
            "{}",
            serde_json::to_string_pretty(&assets::status()).unwrap_or_default()
        );
        return;
    }
    if let Some(pos) = args.iter().position(|arg| arg == "--assets-sync") {
        let force = !args.iter().any(|arg| arg == "--if-missing");
        let listed: Vec<String> = args
            .iter()
            .skip(pos + 1)
            .take_while(|arg| !arg.starts_with("--"))
            .flat_map(|arg| arg.split(','))
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(String::from)
            .collect();
        let models = if listed.is_empty() {
            None
        } else {
            Some(listed)
        };
        let summary = assets::sync(models, force);
        println!(
            "{}",
            serde_json::to_string_pretty(&summary).unwrap_or_default()
        );
        if summary.failed > 0 || summary.error.is_some() {
            std::process::exit(1);
        }
        return;
    }
    if let Some(pos) = args.iter().position(|arg| arg == "--assets-import") {
        let Some(path) = args.get(pos + 1) else {
            eprintln!("--assets-import requires a directory or .depot path");
            std::process::exit(2);
        };
        let summary = tauri::async_runtime::block_on(assets::assets_import(path.clone()));
        println!(
            "{}",
            serde_json::to_string_pretty(&summary).unwrap_or_default()
        );
        if !summary.errors.is_empty() {
            std::process::exit(1);
        }
        return;
    }
    if let Some(pos) = args.iter().position(|arg| arg == "--update-settings-set") {
        let Some(raw) = args.get(pos + 1) else {
            eprintln!("--update-settings-set requires a JSON object argument");
            std::process::exit(2);
        };
        match update::parse_preferences(raw).and_then(|prefs| {
            update::save_preferences(&prefs)?;
            Ok(prefs)
        }) {
            Ok(prefs) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&prefs).unwrap_or_default()
                );
                return;
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|arg| arg == "--update-settings-get") {
        match update::load_preferences() {
            Ok(prefs) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&prefs).unwrap_or_default()
                );
                return;
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|arg| arg == "--update-check") {
        let view = tauri::async_runtime::block_on(update::check_for_updates());
        println!(
            "{}",
            serde_json::to_string_pretty(&view).unwrap_or_default()
        );
        if view.phase == "failed" {
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|arg| arg == "--update-install") {
        let view = tauri::async_runtime::block_on(update::install_update());
        println!(
            "{}",
            serde_json::to_string_pretty(&view).unwrap_or_default()
        );
        if view.phase == "failed" {
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|arg| arg == "--update-rollback") {
        let view = update::rollback_update_headless();
        println!(
            "{}",
            serde_json::to_string_pretty(&view).unwrap_or_default()
        );
        if view.phase == "failed" {
            std::process::exit(1);
        }
        return;
    }

    // Update restart handoff: the freshly spawned replacement must not touch
    // the single-instance lock, the window or `/dev/hidraw*` until the previous
    // process has fully exited and released the device.
    if let Some(pid) = instance::parse_wait_for_pid(std::env::args_os().skip(1)) {
        let _ = instance::wait_for_pid_exit(pid, instance::WAIT_FOR_PID_TIMEOUT);
    }
    // Single-instance lock: a second launch (user double-start or the updater)
    // focuses the running window instead of opening a duplicate "No mouse
    // connected" window. The guard stays alive in `main` for the whole process.
    let instance_guard = match instance::InstanceGuard::try_acquire_default() {
        Ok(Some(guard)) => Some(Arc::new(guard)),
        Ok(None) => {
            if !instance::request_focus_default() {
                eprintln!("LX-Hub-Next: another instance is already running");
            }
            return;
        }
        Err(err) => {
            eprintln!("LX-Hub-Next: single-instance lock unavailable: {err}");
            None
        }
    };
    let instance_for_setup = instance_guard.clone();

    let (tx_cmd, rx_cmd) = mpsc::channel::<Command>();
    let cancel = lxhub_hidpp::CancelSignal::new();
    let shutdown_tx = tx_cmd.clone();
    let macro_shutdown_tx: Arc<Mutex<Option<macro_service::MacroSender>>> =
        Arc::new(Mutex::new(None));
    let macro_shutdown_setup = macro_shutdown_tx.clone();
    let worker_handle: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::new(Mutex::new(None));
    let worker_handle_setup = worker_handle.clone();
    let macro_worker_handle: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> =
        Arc::new(Mutex::new(None));
    let macro_worker_handle_setup = macro_worker_handle.clone();
    let flags = Arc::new(ipc::RuntimeFlags::default());
    let hidden = start_hidden();
    let update_manager = Arc::new(update::UpdateManager::new());
    let update_manager_setup = update_manager.clone();
    let cleanup_handle = {
        let cleanup_tx = shutdown_tx.clone();
        let cleanup_macro = macro_shutdown_tx.clone();
        let cleanup_worker = worker_handle.clone();
        let cleanup_macro_worker = macro_worker_handle.clone();
        Arc::new(move || {
            let _ = cleanup_tx.send(Command::Shutdown);
            if let Ok(mut slot) = cleanup_macro.lock()
                && let Some(sender) = slot.take()
            {
                let _ = sender.send(MacroCommand::Shutdown);
            }
            let worker = cleanup_worker.lock().ok().and_then(|mut slot| slot.take());
            if let Some(handle) = worker {
                let _ = handle.join();
            }
            let macro_worker = cleanup_macro_worker
                .lock()
                .ok()
                .and_then(|mut slot| slot.take());
            if let Some(handle) = macro_worker {
                let _ = handle.join();
            }
        }) as Arc<dyn Fn() + Send + Sync>
    };
    shutdown::register(cleanup_handle.clone());
    restart::register_cleanup(cleanup_handle.clone());

    let asset_root = assets::cache_root();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed
                        && let Some(channel) = app.try_state::<ipc::MacroChannel>()
                    {
                        let _ = channel.stop_all();
                    }
                })
                .build(),
        )
        .register_uri_scheme_protocol("lxasset", move |_ctx, request| {
            assets::protocol_response(&asset_root, request.uri().path())
        })
        .manage(ipc::WorkerChannel::new(tx_cmd.clone(), cancel.clone()))
        .manage(flags.clone())
        .manage(update_manager.clone())
        .invoke_handler(tauri::generate_handler![
            #[cfg(debug_assertions)]
            calibration::list_calibration_models,
            #[cfg(debug_assertions)]
            calibration::save_calibration_spots,
            assets::assets_status,
            assets::assets_sync,
            assets::assets_import,
            ipc::get_bootstrap,
            ipc::get_update_status,
            ipc::check_for_updates,
            ipc::download_update,
            ipc::install_update,
            ipc::cancel_update_download,
            ipc::rollback_update,
            ipc::get_update_preferences,
            ipc::set_update_preferences,
            ipc::restart_app,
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
            ipc::unbind_macro,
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
            ipc::set_eq_enabled,
            ipc::set_eq_band,
            ipc::set_eq_preamp,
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
            ipc::set_keyboard_backlight_mode,
            ipc::set_keyboard_backlight_power_save,
            ipc::set_keyboard_backlight_duration,
            ipc::set_brightness,
            ipc::get_automation_state,
            ipc::set_automation_enabled,
            ipc::list_rules,
            ipc::save_rule,
            ipc::delete_rule,
            ipc::set_live_lighting_mode,
            ipc::set_gsi_enabled,
            ipc::refresh_diagnostics,
            ipc::confirm_window_close,
            ipc::get_autostart,
            ipc::set_autostart,
            ipc::list_macros,
            ipc::save_macro,
            ipc::save_macro_and_assign,
            ipc::delete_macro,
            ipc::start_macro_recording,
            ipc::stop_macro_recording,
            ipc::stop_all_macros,
            ipc::play_macro,
            ipc::set_button_spy_enabled,
        ])
        .on_window_event(move |window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                // Ask the frontend first: unsaved configuration changes must be
                // saved or discarded explicitly before the window may hide/exit.
                api.prevent_close();
                let _ = window.emit("lxhub://close-requested", ());
            }
        })
        .setup(move |app| {
            // A second launch that lost the single-instance lock asks the
            // primary to bring its window back (including from the tray).
            if let Some(guard) = instance_for_setup {
                let focus_handle = app.handle().clone();
                guard.set_focus_handler(move || {
                    let handle = focus_handle.clone();
                    let show_handle = handle.clone();
                    let _ = handle.run_on_main_thread(move || tray::show_main_window(&show_handle));
                });
            }
            // Build the tray; record failure so the UI can hide the feature
            // instead of reporting a false success.
            let tray_ok = tray::setup(app).is_ok();
            flags.tray_available.store(tray_ok, Ordering::Relaxed);

            let handle = app.handle().clone();
            let macro_handle = handle.clone();
            let macro_emitter: macro_service::MacroEmitter = Box::new(move |event| {
                let payload = view::from_macro_event(event);
                let _ = macro_handle.emit("lxhub://event", payload);
            });
            let macro_worker_tx = tx_cmd.clone();
            let (macro_sender, macro_worker) =
                macro_service::spawn_macro_service(macro_emitter, macro_worker_tx);
            if macro_worker.is_none() {
                eprintln!("LX-Hub-Next: failed to start the macro service thread");
            }
            if let Ok(mut slot) = macro_worker_handle_setup.lock() {
                *slot = macro_worker;
            }
            if let Ok(mut slot) = macro_shutdown_setup.lock() {
                *slot = Some(macro_sender.clone());
            }
            app.manage(ipc::MacroChannel::new(macro_sender.clone()));
            {
                use tauri_plugin_global_shortcut::GlobalShortcutExt;
                match crate::macro_input::KILL_SWITCH_SHORTCUT
                    .parse::<tauri_plugin_global_shortcut::Shortcut>()
                {
                    Ok(shortcut) => {
                        if let Err(err) = app.global_shortcut().register(shortcut) {
                            eprintln!(
                                "LX-Hub-Next: global kill-switch shortcut unavailable: {err}"
                            );
                        }
                    }
                    Err(err) => {
                        eprintln!("LX-Hub-Next: invalid kill-switch shortcut: {err}");
                    }
                }
            }

            let handle = app.handle().clone();
            let emitter: worker::Emitter = Box::new(move |event: Event| {
                match &event {
                    Event::Snapshot(snapshot) => tray::update_tooltip(&handle, Some(snapshot)),
                    Event::Disconnected => tray::update_tooltip(&handle, None),
                    _ => {}
                }
                let payload = view::from_event(event);
                let _ = handle.emit("lxhub://event", payload);
            });
            match worker::spawn_worker(rx_cmd, tx_cmd.clone(), emitter, cancel, Some(macro_sender)) {
                Some(handle) => {
                    if let Ok(mut slot) = worker_handle_setup.lock() {
                        *slot = Some(handle);
                    }
                }
                None => eprintln!("LX-Hub-Next: failed to start the HID++ worker thread"),
            }
            // Kick off initial discovery once the worker is running.
            let _ = tx_cmd.send(Command::RefreshDevices);

            // Show the window unless we were launched hidden *and* the tray exists;
            // a hidden launch without a tray would otherwise strand the user.
            if (!hidden || !tray_ok)
                && let Some(window) = app.get_webview_window("main")
            {
                let _ = window.show();
            }
            // Schedule the delayed, non-blocking background update check.
            update_manager_setup.start_background(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build the LX-Hub-Next window");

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

    // The event loop has stopped; wait for both service threads to finish their
    // cleanup (SIGINT/SIGTERM/atexit use the exact same idempotent routine).
    cleanup_handle();
}

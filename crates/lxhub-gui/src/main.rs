//! LX-Hub desktop entry point (Tauri v2).
//!
//! The WebView never touches HID++ directly: every command handler in `ipc`
//! posts an owned [`Command`] onto a dedicated worker thread, and the worker
//! pushes [`Event`]s back which are mapped to `UiEvent`s and emitted to the
//! frontend as `lxhub://event` Tauri events.

mod actions;
mod backup;
mod ipc;
mod messages;
mod report;
mod session;
mod session_ops;
mod view;
mod worker;

use std::sync::mpsc;

use tauri::Emitter;

use crate::messages::{Command, Event};

fn main() {
    let (tx_cmd, rx_cmd) = mpsc::channel::<Command>();
    let shutdown_tx = tx_cmd.clone();

    let app = tauri::Builder::default()
        .manage(ipc::WorkerChannel::new(tx_cmd.clone()))
        .invoke_handler(tauri::generate_handler![
            ipc::get_bootstrap,
            ipc::refresh_devices,
            ipc::select_device,
            ipc::set_dpi,
            ipc::set_active_stage,
            ipc::edit_stage_dpi,
            ipc::set_rate,
            ipc::assign_action,
            ipc::activate_profile,
            ipc::refresh_profiles,
            ipc::backup_profiles,
            ipc::restore_profiles,
            ipc::apply_lighting,
            ipc::refresh_diagnostics,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let emitter: worker::Emitter = Box::new(move |event: Event| {
                let payload = view::from_event(event);
                let _ = handle.emit("lxhub://event", payload);
            });
            let _worker = worker::spawn_worker(rx_cmd, emitter);
            // Kick off initial discovery once the worker is running.
            let _ = tx_cmd.send(Command::RefreshDevices);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build the LX-Hub window");

    app.run(move |_handle, event| {
        if matches!(event, tauri::RunEvent::ExitRequested { .. }) {
            let _ = shutdown_tx.send(Command::Shutdown);
        }
    });
}

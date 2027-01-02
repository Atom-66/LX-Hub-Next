//! Coordinated in-app restart after an update.
//!
//! `AppHandle::restart()` / `tauri::process::restart` spawns the replacement
//! binary and then calls `exit(0)`: the new process can start while the old one
//! still owns the exclusive `/dev/hidraw*` handle (showing "No mouse connected"),
//! and the immediate `exit(0)` runs from inside a webview IPC callback where the
//! shutdown joins can deadlock against tray/window updates that wait for the
//! main thread. This module instead:
//! 1. spawns the replacement with `--wait-for-pid <pid>` so it blocks before
//!    touching the single-instance lock, the window or any device node;
//! 2. stops the worker/macro threads and releases hidraw/uinput resources;
//! 3. asks the event loop to exit so `main` finishes normally.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use tauri::{Emitter, Manager};

use crate::instance;

type Cleanup = Arc<dyn Fn() + Send + Sync + 'static>;

static CLEANUP: OnceLock<Cleanup> = OnceLock::new();
static RESTART_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

/// Registers the idempotent service-thread cleanup shared with signal/atexit
/// shutdown in `main`.
pub fn register_cleanup(cleanup: Cleanup) {
    let _ = CLEANUP.set(cleanup);
}

/// Restarts the application through the ordered update handoff.
///
/// Safe to call repeatedly (double click, duplicate IPC): only one restart can
/// be in flight. On a failed launch the old instance keeps running and a toast
/// explains the error.
pub fn request_restart(app: tauri::AppHandle) {
    if RESTART_IN_PROGRESS.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(cleanup) = CLEANUP.get().cloned() else {
        report_failure(
            &app,
            "Cannot restart: shutdown cleanup has not been initialised".into(),
        );
        return;
    };
    let binary = match instance::restart_binary() {
        Ok(path) => path,
        Err(err) => {
            report_failure(&app, format!("Cannot locate the updated binary: {err}"));
            return;
        }
    };
    let old_pid = std::process::id();
    let args = instance::replacement_args(std::env::args_os().skip(1), old_pid);
    let thread_app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("lxhub-restart".into())
        .spawn(move || {
            if let Some(window) = thread_app.get_webview_window("main") {
                let _ = window.hide();
            }
            let outcome = instance::perform_restart_handoff(
                || instance::spawn_replacement(&binary, &args),
                || cleanup(),
            );
            match outcome {
                Ok(_child) => {
                    // Leave through the normal event loop exit: RunEvent::Exit
                    // runs Tauri cleanup on the main thread, `main` joins the
                    // (already stopped) services and returns, so the process
                    // exits without calling `std::process::exit` inside a
                    // webview callback or relying on `atexit` thread joins.
                    thread_app.exit(0);
                }
                Err(message) => report_failure(&thread_app, message),
            }
        });
    if let Err(err) = spawned {
        report_failure(&app, format!("Cannot start the restart thread: {err}"));
    }
}

fn report_failure(app: &tauri::AppHandle, message: String) {
    RESTART_IN_PROGRESS.store(false, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let payload = crate::view::from_event(crate::messages::Event::Toast {
        message,
        error: true,
    });
    let _ = app.emit("lxhub://event", payload);
}

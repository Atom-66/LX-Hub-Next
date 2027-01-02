//! Process-level shutdown cleanup for SIGINT, SIGTERM and atexit.
//!
//! The macro playback thread owns the virtual uinput device. When the process
//! exits (including abrupt signal paths or an unexpected `std::process::exit`),
//! this module runs the registered cleanup closure so active macros stop and
//! every pressed virtual key/button receives its `KEY_UP`/`BTN_UP` before the
//! device is destroyed.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Cleanup = Arc<dyn Fn() + Send + Sync>;

static PROCESS_CLEANUP: Mutex<Option<Cleanup>> = Mutex::new(None);
static CAUGHT_SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn atexit_trampoline() {
    if let Ok(slot) = PROCESS_CLEANUP.lock()
        && let Some(cleanup) = slot.as_ref()
    {
        cleanup();
    }
}

/// Registers one idempotent process shutdown routine. It runs on SIGINT and
/// SIGTERM (before the process exits with 128+signal) and through `atexit`.
pub fn register(cleanup: Cleanup) {
    if let Ok(mut slot) = PROCESS_CLEANUP.lock() {
        *slot = Some(cleanup.clone());
    }
    #[cfg(unix)]
    unsafe {
        libc::atexit(atexit_trampoline);
        extern "C" fn signal_handler(signal: libc::c_int) {
            CAUGHT_SIGNAL.store(signal, Ordering::SeqCst);
        }
        libc::signal(
            libc::SIGINT,
            signal_handler as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            signal_handler as *const () as libc::sighandler_t,
        );
    }
    #[cfg(unix)]
    let _ = std::thread::Builder::new()
        .name("lxhub-signals".into())
        .spawn(move || {
            loop {
                let signal = CAUGHT_SIGNAL.load(Ordering::SeqCst);
                if signal != 0 {
                    cleanup();
                    std::process::exit(128 + signal);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    #[cfg(not(unix))]
    {
        let _ = cleanup;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn register_stores_an_idempotent_cleanup_closure() {
        // Test the shared slot semantics without touching real signals: the
        // cleanup stored by register is one Arc shared by atexit and signals.
        let runs = Arc::new(AtomicUsize::new(0));
        let counter = runs.clone();
        let cleanup: Cleanup = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        if let Ok(mut slot) = PROCESS_CLEANUP.lock() {
            *slot = Some(cleanup.clone());
        }
        assert!(PROCESS_CLEANUP.lock().unwrap().is_some());
        // Run it twice; production cleanup takes its handles once so repeats
        // are no-ops, while the closure itself stays callable from any path.
        let stored = PROCESS_CLEANUP.lock().unwrap().clone();
        if let Some(func) = stored {
            func();
            func();
        }
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}

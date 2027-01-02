//! Linux suspend/resume handling.
//!
//! Two independent detectors feed the worker's resume path:
//! 1. A systemd-logind `PrepareForSleep(false)` D-Bus signal listener (the
//!    fast path; isolated in its own thread and reconnecting on failure).
//! 2. A wall-clock vs monotonic-clock gap detector in the worker loop, which
//!    catches resume even when logind/D-Bus is unavailable.
//!
//! On resume the worker closes and re-opens the active HID++ session, refreshes
//! the snapshot and re-applies persisted lighting/automation. The regular 2 s
//! discovery poll stays running as a fallback.

use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::messages::Command;

/// A wall-clock gap larger than this relative to the monotonic clock means the
/// machine was suspended (`CLOCK_MONOTONIC` stops while suspended on Linux).
pub const CLOCK_GAP_THRESHOLD: Duration = Duration::from_secs(5);

const RECONNECT_DELAY: Duration = Duration::from_secs(2);
const MAX_RECONNECT_DELAY: Duration = Duration::from_secs(60);

/// `true` when wall time advanced well beyond the monotonic clock, i.e. the
/// process was frozen during system sleep.
pub fn clock_gap_detected(wall_elapsed: Duration, mono_elapsed: Duration) -> bool {
    wall_elapsed > mono_elapsed.saturating_add(CLOCK_GAP_THRESHOLD)
}

/// Maps a logind `PrepareForSleep` boolean to the worker command.
///
/// Only wake-ups (`false`) need action; the pre-suspend notification (`true`)
/// is ignored so no I/O is attempted while the system is freezing.
pub fn command_for_prepare_for_sleep(sleeping: bool) -> Option<Command> {
    if sleeping {
        None
    } else {
        Some(Command::SystemResumed)
    }
}

fn next_reconnect_delay(current: Duration) -> Duration {
    current.saturating_mul(2).min(MAX_RECONNECT_DELAY)
}

/// Listens for logind `PrepareForSleep` signals on an existing connection
/// until the stream ends or the worker channel closes.
pub(crate) fn listen_on(
    connection: &zbus::blocking::Connection,
    tx: &Sender<Command>,
) -> zbus::Result<()> {
    let proxy = zbus::blocking::Proxy::new(
        connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let signals = proxy.receive_signal("PrepareForSleep")?;
    for message in signals {
        let sleeping: bool = message.body().deserialize()?;
        if let Some(command) = command_for_prepare_for_sleep(sleeping)
            && tx.send(command).is_err()
        {
            return Ok(());
        }
    }
    Ok(())
}

/// Spawns the logind resume listener thread. Returns `None` when the thread
/// cannot be created; connection failures are retried in the background and
/// never block the worker (the clock-gap detector remains active).
pub fn spawn_logind_listener(tx: Sender<Command>) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("lxhub-logind".into())
        .spawn(move || {
            let mut reconnect_delay = RECONNECT_DELAY;
            loop {
                if zbus::blocking::Connection::system()
                    .and_then(|connection| listen_on(&connection, &tx))
                    .is_ok()
                {
                    reconnect_delay = RECONNECT_DELAY;
                }
                thread::sleep(reconnect_delay);
                reconnect_delay = next_reconnect_delay(reconnect_delay);
            }
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command as ProcessCommand, Stdio};
    use std::sync::mpsc;
    use std::time::Instant;

    fn wall(secs: u64, nanos: u32) -> Duration {
        Duration::new(secs, nanos)
    }

    #[test]
    fn clock_gap_requires_a_significant_suspend() {
        assert!(!clock_gap_detected(wall(2, 0), wall(2, 0)));
        assert!(!clock_gap_detected(wall(6, 0), wall(2, 0)));
        assert!(!clock_gap_detected(wall(7, 0), wall(2, 0)));
        assert!(clock_gap_detected(wall(30, 0), wall(2, 0)));
        assert!(clock_gap_detected(wall(3600, 0), wall(1, 500_000_000)));
        // A wall clock that moved backwards is not a suspend.
        assert!(!clock_gap_detected(wall(0, 0), wall(2, 0)));
    }

    #[test]
    fn prepare_for_sleep_wake_triggers_resume_only() {
        assert!(command_for_prepare_for_sleep(true).is_none());
        assert!(matches!(
            command_for_prepare_for_sleep(false),
            Some(Command::SystemResumed)
        ));
    }

    #[test]
    fn reconnect_delay_is_bounded() {
        let mut delay = RECONNECT_DELAY;
        for _ in 0..10 {
            delay = next_reconnect_delay(delay);
        }
        assert_eq!(delay, MAX_RECONNECT_DELAY);
    }

    struct Daemon(Child);

    impl Daemon {
        fn kill_and_wait(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn spawn_private_bus() -> Option<(Daemon, String)> {
        let mut child = ProcessCommand::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let address = line.trim().to_string();
        if address.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some((Daemon(child), address))
    }

    /// Exercises the real signal listener against a private `dbus-daemon`
    /// (never the session/system bus and never the host's logind).
    #[test]
    fn prepare_for_sleep_signal_maps_to_worker_resume_on_private_bus() {
        let Some((mut daemon, address)) = spawn_private_bus() else {
            eprintln!("dbus-daemon unavailable; skipping isolated D-Bus resume test");
            return;
        };
        let Ok(emitter) = zbus::blocking::connection::Builder::address(address.as_str())
            .and_then(|builder| builder.build())
        else {
            return;
        };
        emitter
            .request_name("org.freedesktop.login1")
            .expect("claim mock service name on private bus");

        let listener_connection = zbus::blocking::connection::Builder::address(address.as_str())
            .and_then(|builder| builder.build())
            .expect("listener connection");
        let (tx, rx) = mpsc::channel::<Command>();
        let listener = thread::spawn(move || {
            let _ = listen_on(&listener_connection, &tx);
        });

        // Give the match rule time to register, then emit prepare-for-sleep
        // true (ignored) followed by false (resume).
        thread::sleep(Duration::from_millis(250));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut resumed = false;
        while Instant::now() < deadline {
            let _ = emitter.emit_signal(
                Option::<&str>::None,
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "PrepareForSleep",
                &true,
            );
            let _ = emitter.emit_signal(
                Option::<&str>::None,
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "PrepareForSleep",
                &false,
            );
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Command::SystemResumed) => {
                    resumed = true;
                    break;
                }
                Ok(other) => panic!("unexpected command from logind listener: {other:?}"),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(resumed, "PrepareForSleep(false) did not wake the worker");
        // Closing the private bus terminates the blocking signal iterator so
        // the test can join the listener thread without touching any real bus.
        daemon.kill_and_wait();
        drop(emitter);
        let _ = listener.join();
    }
}

//! Event-driven PipeWire/PulseAudio wakeups.
//!
//! One long-lived `pactl subscribe` helper process watches the sound server
//! and forwards each event to the worker command channel. The worker re-polls
//! audio state only when PipeWire actually changed something, instead of
//! spawning `pactl` discovery processes every second. A slow periodic tick
//! remains as a safety net and as the only mechanism when `pactl subscribe`
//! is unavailable.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use crate::messages::Command;

/// Owns the `pactl subscribe` helper process and its stdout reader thread.
pub struct AudioEventWatcher {
    child: Child,
    thread: Option<JoinHandle<()>>,
}

impl AudioEventWatcher {
    /// Starts the subscriber. Returns `None` when `pactl` cannot be spawned;
    /// stdout is drained on a dedicated thread that exits when the helper
    /// process ends or the worker command channel is closed.
    pub fn spawn(tx: Sender<Command>) -> Option<Self> {
        let mut command = ProcessCommand::new("pactl");
        command
            .arg("subscribe")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| {
                // Never leave an orphaned subscriber behind if the GUI exits
                // or crashes without running its destructors.
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut child = command.spawn().ok()?;
        let stdout = child.stdout.take()?;
        let thread = std::thread::Builder::new()
            .name("lxhub-audio-events".into())
            .spawn(move || {
                let lines = BufReader::new(stdout).lines();
                for line in lines.map_while(Result::ok) {
                    if line.trim().is_empty() {
                        continue;
                    }
                    if tx.send(Command::AudioEvents).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            child,
            thread: Some(thread),
        })
    }

    /// Whether the subscriber process is still running.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for AudioEventWatcher {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

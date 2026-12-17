//! The dedicated HID++ worker thread. It owns the device session and is the
//! only code that ever performs blocking I/O; the UI thread never waits on it.

use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;

use lxhub_devices::DeviceRegistry;
use lxhub_hidpp::{LOGITECH_VID, discover_devices};

use crate::backup;
use crate::messages::{Command, DeviceEntry, Event};
use crate::report::{FeatureLine, KNOWN_FEATURES, ReportInput, build_report};
use crate::session::Session;

/// Delivers one event to the UI thread (wired to `invoke_from_event_loop`).
pub type Emitter = Box<dyn Fn(Event) + Send + 'static>;

/// Spawns the worker thread that consumes `rx` until shutdown.
pub fn spawn_worker(rx: Receiver<Command>, emitter: Emitter) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("lxhub-hidpp".into())
        .spawn(move || Worker::new(emitter).run(rx))
        .ok()
}

struct Worker {
    emitter: Emitter,
    registry: Option<DeviceRegistry>,
    session: Option<Session>,
}

impl Worker {
    fn new(emitter: Emitter) -> Self {
        Self {
            emitter,
            registry: DeviceRegistry::load_default().ok(),
            session: None,
        }
    }

    fn emit(&self, event: Event) {
        (self.emitter)(event);
    }

    fn toast(&self, message: impl Into<String>, error: bool) {
        self.emit(Event::Toast {
            message: message.into(),
            error,
        });
    }

    fn run(mut self, rx: Receiver<Command>) {
        use std::sync::mpsc::RecvTimeoutError;
        use std::time::{Duration, Instant};
        let interval = Duration::from_secs(60);
        let mut deadline = Instant::now() + interval;
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Err(RecvTimeoutError::Timeout) => {
                    self.poll_battery();
                    deadline = Instant::now() + interval;
                }
                Ok(command @ (Command::SelectDevice(_) | Command::RefreshDevices)) => {
                    self.handle(command);
                    deadline = Instant::now() + interval;
                }
                Ok(Command::Shutdown) | Err(_) => break,
                Ok(command) => self.handle(command),
            }
        }
    }

    fn poll_battery(&mut self) {
        if let Some(session) = &mut self.session
            && session.refresh_battery()
        {
            let snapshot = session.snapshot.clone();
            self.emit(Event::Snapshot(snapshot));
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::RefreshDevices => self.refresh_devices(),
            Command::SelectDevice(path) => {
                self.session = None;
                self.open_device(&path);
            }
            Command::SetDpi(dpi) => self.with_session(None, |session| session.set_dpi(dpi)),
            Command::SetActiveStage(index) => {
                self.with_session(None, |session| session.set_active_stage(index))
            }
            Command::EditStageDpi { stage, dpi } => self
                .with_session(Some("DPI stage saved"), |session| {
                    session.edit_stage_dpi(stage, dpi)
                }),
            Command::SetRate(rate) => self.with_session(None, |session| session.set_rate(rate)),
            Command::AssignAction {
                button,
                layer,
                token,
            } => self.with_session(Some("Button binding saved"), |session| {
                session.assign_action(button, layer, &token)
            }),
            Command::AssignKeybind {
                button,
                layer,
                binding,
            } => self.with_session(Some("Button shortcut saved"), |session| {
                session.assign_keybind(button, layer, binding)
            }),
            Command::ActivateProfile(slot) => self
                .with_session(Some("Profile activated"), |session| {
                    session.activate_profile(slot)
                }),
            Command::ApplyLighting {
                zone,
                kind,
                rgb,
                period_ms,
            } => self.with_session(Some("Lighting applied"), |session| {
                session.apply_lighting(zone, kind, rgb, period_ms)
            }),
            Command::SetSmartShift { mode, threshold } => self
                .with_session(Some("SmartShift updated"), |session| {
                    session.set_smart_shift(mode, threshold)
                }),
            Command::SetWheelMode { hi_res, inverted } => self
                .with_session(Some("Wheel mode updated"), |session| {
                    session.set_wheel_mode(hi_res, inverted)
                }),
            Command::SetEqBand { band, gain_db } => {
                self.with_session(None, |session| session.set_eq_band(band, gain_db))
            }
            Command::ApplyEqPreset(name) => self
                .with_session(Some("Equalizer preset applied"), |session| {
                    session.apply_eq_preset(&name)
                }),
            Command::SetSidetone(level) => self.with_session(Some("Sidetone updated"), |session| {
                session.set_sidetone(level)
            }),
            Command::SetMicGain(percent) => self
                .with_session(Some("Microphone gain updated"), |session| {
                    session.set_mic_gain(percent)
                }),
            Command::SetMicMute(muted) => self
                .with_session(Some("Microphone state updated"), |session| {
                    session.set_mic_mute(muted)
                }),
            Command::SetAutoSleep(minutes) => self
                .with_session(Some("Auto-sleep updated"), |session| {
                    session.set_auto_sleep(minutes)
                }),
            Command::RefreshAudio => self.refresh_audio(),
            Command::SetGameMode(enabled) => {
                self.with_session(None, |session| session.set_game_mode(enabled))
            }
            Command::SetGKey { key, pressed } => {
                self.with_session(None, |session| session.set_g_key(key, pressed))
            }
            Command::SetKeyboardBrightness(brightness) => self
                .with_session(None, |session| session.set_keyboard_brightness(brightness)),
            Command::RefreshProfiles => self.refresh_profiles(),
            Command::Backup(path) => self.backup(&path),
            Command::Restore(path) => self.restore(&path),
            Command::BuildDiagnostics => self.build_diagnostics(),
            Command::Shutdown => {}
        }
    }

    fn with_session<F>(&mut self, success: Option<&str>, operation: F)
    where
        F: FnOnce(&mut Session) -> Result<(), String>,
    {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            operation(session).map(|()| session.snapshot.clone())
        };
        match result {
            Ok(snapshot) => {
                self.emit(Event::Snapshot(snapshot));
                if let Some(message) = success {
                    self.toast(message, false);
                }
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn refresh_profiles(&mut self) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            session.read_all_profiles().map(|profiles| {
                let snapshot = session.snapshot.clone();
                let active = session.snapshot.active_profile_slot;
                (profiles, snapshot, active)
            })
        };
        match result {
            Ok((profiles, snapshot, active)) => {
                self.emit(Event::Snapshot(snapshot));
                self.emit(Event::Profiles { profiles, active });
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }
}

impl Worker {
    fn refresh_devices(&mut self) {
        let discovered = discover_devices();
        // Product IDs that expose at least one HID++ node. A device with both a
        // plain HID node and a HID++ node keeps the HID++ node; non-HID++ nodes
        // are still kept when none exist (e.g. the G213, the Blue Yeti).
        let hidpp_pairs: std::collections::HashSet<(u16, u16)> = discovered
            .iter()
            .filter(|info| info.vendor_id == LOGITECH_VID && info.is_hidpp)
            .map(|info| (info.vendor_id, info.product_id))
            .collect();
        let mut entries = Vec::new();
        for info in discovered {
            if info.vendor_id != LOGITECH_VID {
                continue;
            }
            if !info.is_hidpp && hidpp_pairs.contains(&(info.vendor_id, info.product_id)) {
                continue;
            }
            let path = info.path.display().to_string();
            let matched = self.registry.as_ref().and_then(|registry| {
                registry
                    .lookup(info.vendor_id, info.product_id)
                    .into_iter()
                    .next()
            });
            // Keep Logitech HID++ nodes plus registry-matched audio devices
            // that expose no HID++ interface (e.g. the Blue Yeti).
            if !info.is_hidpp && matched.is_none() {
                continue;
            }
            let (label, short, supported) = match matched {
                Some(lookup) => (
                    format!(
                        "{path} · {:04x}:{:04x} · {}",
                        info.vendor_id, info.product_id, lookup.device.name
                    ),
                    lookup.device.id.clone(),
                    true,
                ),
                None => (
                    format!(
                        "{path} · {:04x}:{:04x} · {}",
                        info.vendor_id, info.product_id, info.device_name
                    ),
                    info.name.clone(),
                    false,
                ),
            };
            entries.push(DeviceEntry {
                path,
                short,
                label,
                accessible: info.accessible,
                supported,
            });
        }

        if self.session.as_ref().is_some_and(|s| !entries.iter().any(|e| e.path == s.snapshot.path)) {
            self.session = None;
            self.emit(Event::Disconnected);
        }
        let auto = if self.session.is_none() {
            entries
                .iter()
                .find(|entry| entry.accessible && entry.supported)
                .or_else(|| entries.iter().find(|entry| entry.accessible))
                .map(|entry| entry.path.clone())
        } else {
            None
        };
        let empty = entries.is_empty();
        self.emit(Event::Devices(entries));

        if let Some(path) = auto {
            self.open_device(&path);
        } else if self.session.is_some() {
            self.poll_battery();
        } else if empty && self.session.is_none() {
            self.toast("No supported Logitech device found", true);
        }
    }

    /// Re-probes audio state (battery/mixer) for the active device.
    fn refresh_audio(&mut self) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            session.refresh_audio().map(|()| session.snapshot.clone())
        };
        match result {
            Ok(snapshot) => self.emit(Event::Snapshot(snapshot)),
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn open_device(&mut self, path: &str) {
        self.emit(Event::Busy(true));
        let opened = Session::open(path, self.registry.as_ref());
        match opened {
            Ok(session) => {
                let snapshot = session.snapshot.clone();
                let name = snapshot.device_name.clone();
                self.session = Some(session);
                self.emit(Event::Snapshot(snapshot));
                self.toast(format!("Connected to {name}"), false);
            }
            Err(err) => {
                self.session = None;
                self.emit(Event::Disconnected);
                self.toast(err, true);
            }
        }
        self.emit(Event::Busy(false));
    }

    fn backup(&mut self, path: &str) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = backup::write_backup(self.session.as_mut().expect("checked above"), path);
        match result {
            Ok(message) => self.toast(message, false),
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn restore(&mut self, path: &str) {
        if self.session.is_none() {
            self.toast("No device connected", true);
            return;
        }
        self.emit(Event::Busy(true));
        let result = {
            let session = self.session.as_mut().expect("checked above");
            backup::restore_backup(session, path).map(|message| {
                let profiles = session.read_all_profiles().ok();
                let snapshot = session.snapshot.clone();
                let active = session.snapshot.active_profile_slot;
                (message, snapshot, profiles, active)
            })
        };
        match result {
            Ok((message, snapshot, profiles, active)) => {
                self.emit(Event::Snapshot(snapshot));
                if let Some(profiles) = profiles {
                    self.emit(Event::Profiles { profiles, active });
                }
                self.toast(message, false);
            }
            Err(err) => self.toast(err, true),
        }
        self.emit(Event::Busy(false));
    }

    fn build_diagnostics(&mut self) {
        let nodes = discover_devices();
        let total_nodes = nodes.len();
        let hidpp_nodes = nodes
            .iter()
            .filter(|node| node.vendor_id == LOGITECH_VID && node.is_hidpp)
            .count();
        let registry_count = self.registry.as_ref().map(DeviceRegistry::len).unwrap_or(0);
        let features = KNOWN_FEATURES
            .iter()
            .map(|&(id, name)| FeatureLine {
                id,
                name,
                present: self.session.as_ref().is_some_and(|session| {
                    session
                        .device
                        .as_ref()
                        .is_some_and(|device| device.has_feature(id))
                }),
            })
            .collect();
        let input = ReportInput {
            app_version: env!("CARGO_PKG_VERSION"),
            total_nodes,
            hidpp_nodes,
            registry_count,
            device: self.session.as_ref().map(|session| &session.snapshot),
            features,
            profile_sectors: self
                .session
                .as_ref()
                .map(|session| session.sectors.clone())
                .unwrap_or_default(),
            onboard_format: self.session.as_ref().map(|session| {
                (
                    session.profile_format,
                    session.sector_size,
                    session.profile_count,
                )
            }),
        };
        let report = build_report(&input);
        self.emit(Event::Diagnostics(report));
    }
}

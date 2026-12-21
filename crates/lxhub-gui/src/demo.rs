//! Opt-in virtual demo device for hardware-less previews, screenshots and UI tests.
//!
//! Enabled with `LXHUB_DEMO_DEVICE=<model-id>` (for example `LXHUB_DEMO_DEVICE=g903-hero`).
//! The demo worker never touches `/dev/hidraw*`, Sysfs or PipeWire: it answers the
//! same worker [`Command`] messages as the real HID++ worker and publishes the same
//! [`Event`]s, so the unmodified frontend renders a fully populated, interactive
//! device built from the real TOML descriptor. Values are synthetic demo data.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lxhub_core::{
    BatteryReading, BatteryStatus, ButtonAction, ButtonAssignment, DpiLevel,
    KeyboardBinding, Key, KeyModifiers, LightingConfig, LightingEffect, MediaKey, MouseAction,
    PollingRate, Profile,
};
use lxhub_devices::DeviceRegistry;

use crate::actions::token_to_action;
use crate::messages::{Command, DeviceEntry, DeviceSnapshot, Event};
use crate::worker::Emitter;

/// Pseudo path used for the virtual device in the device switcher.
pub const DEMO_PATH: &str = "demo://lxhub-virtual-device";
const DEFAULT_MODEL: &str = "g903-hero";

/// Spawns the demo worker thread (used instead of the HID++ worker when the
/// `LXHUB_DEMO_DEVICE` environment variable is set).
pub fn spawn_worker(
    rx: Receiver<Command>,
    emitter: Emitter,
    model: String,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("lxhub-demo".into())
        .spawn(move || DemoWorker::new(emitter, model).run(rx))
        .ok()
}

struct DemoWorker {
    emitter: Emitter,
    model_id: String,
    opened: bool,
    announced: bool,
    snapshot: DeviceSnapshot,
    profiles: Vec<Profile>,
    active: u8,
    max_profiles: u8,
    max_stages: usize,
}

impl DemoWorker {
    fn new(emitter: Emitter, model: String) -> Self {
        let registry = DeviceRegistry::load_default().ok();
        let requested = if model.is_empty() { DEFAULT_MODEL.to_string() } else { model };
        let descriptor = registry
            .as_ref()
            .and_then(|registry| registry.get(&requested))
            .cloned()
            .or_else(|| {
                registry
                    .as_ref()
                    .and_then(|registry| {
                    registry
                        .devices()
                        .iter()
                        .find(|d| !d.category.is_audio() && !d.category.is_keyboard())
                        .cloned()
                })
            });

        let mut capabilities = descriptor
            .as_ref()
            .and_then(|d| d.capabilities().ok())
            .unwrap_or_default();
        let model_id = descriptor.as_ref().map(|d| d.id.clone()).unwrap_or_else(|| "demo-mouse".into());
        let model_name = descriptor.as_ref().map(|d| d.name.clone()).unwrap_or_else(|| "Demo Mouse".into());
        let (photo_url, spots) = descriptor
            .as_ref()
            .and_then(|d| d.visual.as_ref())
            .map(|visual| (visual.photo_url.clone(), visual.spots.clone()))
            .unwrap_or((None, Vec::new()));

        // The demo device always advertises the features it can simulate.
        capabilities.dpi = lxhub_core::DpiRange::new(100, 25600, 50);
        capabilities.polling_rates = vec![
            PollingRate::Hz125,
            PollingRate::Hz250,
            PollingRate::Hz500,
            PollingRate::Hz1000,
        ];
        capabilities.has_smartshift = false;
        // The demo device always exposes five onboard slots so empty-slot flows
        // (create / init / copy) can be exercised regardless of the descriptor.
        capabilities.onboard_profiles = 5;
        let max_profiles = 5;

        let profiles = default_profiles(&model_id);
        let active = 0u8;

        let mut snapshot = DeviceSnapshot::default();
        snapshot.path = DEMO_PATH.into();
        snapshot.device_name = format!("{model_name} (demo)");
        snapshot.model_id = model_id.clone();
        snapshot.model_name = model_name;
        snapshot.connection = "LIGHTSPEED · demo".into();
        snapshot.firmware = "43.01.0007 · 14.02.0000".into();
        snapshot.capabilities = capabilities;
        snapshot.battery = Some(BatteryReading { percent: Some(78), status: BatteryStatus::Discharging });
        snapshot.battery_text = "78% · discharging".into();
        snapshot.photo_url = photo_url;
        snapshot.spots = spots;
        snapshot.smartshift_mode = 0;
        snapshot.smartshift_threshold = 0;
        snapshot.has_hi_res_wheel = false;
        snapshot.has_dpi = true;
        snapshot.has_report_rate = true;
        snapshot.has_onboard_profiles = true;
        snapshot.supports_profile_auto_init = true;
        snapshot.keyboard_brightness = 100;

        let mut worker = Self {
            emitter,
            model_id,
            opened: false,
            announced: false,
            snapshot,
            profiles,
            active,
            max_profiles,
            max_stages: 5,
        };
        worker.apply_active_profile();
        worker
    }

    fn emit(&self, event: Event) {
        (self.emitter)(event);
    }

    fn toast(&self, message: impl Into<String>, error: bool) {
        self.emit(Event::Toast { message: message.into(), error });
    }

    fn run(mut self, rx: Receiver<Command>) {
        let interval = Duration::from_secs(60);
        let mut deadline = Instant::now() + interval;
        // Publish the device list immediately, exactly like the real worker's
        // first `RefreshDevices` (which the UI also sends on startup).
        self.refresh_devices();
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Err(RecvTimeoutError::Timeout) => {
                    deadline = Instant::now() + interval;
                }
                Ok(Command::Shutdown) | Err(_) => return,
                Ok(command) => self.handle(command),
            }
        }
    }

    fn refresh_devices(&mut self) {
        if !self.announced {
            self.announced = true;
            self.emit(Event::Devices(vec![DeviceEntry {
                path: DEMO_PATH.into(),
                short: self.model_id.clone(),
                label: format!("{DEMO_PATH} · demo · {}", self.snapshot.model_name),
                accessible: true,
                supported: true,
            }]));
        }
        if !self.opened {
            self.open();
        }
    }

    fn open(&mut self) {
        self.opened = true;
        self.emit(Event::Busy(true));
        self.apply_active_profile();
        self.emit(Event::Snapshot(self.snapshot.clone()));
        self.emit(Event::Profiles { profiles: self.profiles.clone(), active: self.active });
        self.emit(Event::Busy(false));
    }

    fn active_profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.index == self.active)
    }

    fn active_profile_mut(&mut self) -> Option<&mut Profile> {
        let active = self.active;
        self.profiles.iter_mut().find(|p| p.index == active)
    }

    /// Mirrors the active profile into the snapshot (stages, bindings, rate).
    fn apply_active_profile(&mut self) {
        let Some(profile) = self.active_profile().cloned() else { return };
        self.snapshot.active_profile_slot = self.active;
        self.snapshot.active_profile_name = profile.name.clone();
        self.snapshot.active_stage = profile.active_dpi;
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        self.snapshot.current_rate = profile.polling_rate;
        if let Some(level) = profile.dpi_levels.get(usize::from(profile.active_dpi)) {
            self.snapshot.current_dpi = level.x;
        }
    }

    fn publish_snapshot(&mut self) {
        self.apply_active_profile();
        self.emit(Event::Snapshot(self.snapshot.clone()));
    }

    fn publish_profiles(&mut self) {
        self.apply_active_profile();
        self.emit(Event::Profiles { profiles: self.profiles.clone(), active: self.active });
    }

    fn publish_both(&mut self) {
        self.apply_active_profile();
        let snapshot = self.snapshot.clone();
        let profiles = self.profiles.clone();
        let active = self.active;
        self.emit(Event::Profiles { profiles, active });
        self.emit(Event::Snapshot(snapshot));
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Shutdown => {}
            Command::RefreshDevices | Command::SelectDevice(_) => {
                // The UI sends RefreshDevices on startup (and after device
                // switches); re-publish the demo device every time so a late
                // listener always receives the full snapshot + profile list.
                self.opened = false;
                self.refresh_devices();
            }
            Command::SetDpi(dpi) => {
                let dpi = clamp_dpi(self.snapshot.capabilities.dpi, dpi);
                self.snapshot.current_dpi = dpi;
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetActiveStage(index) => {
                let Some(profile) = self.active_profile_mut() else { return };
                if usize::from(index) < profile.dpi_levels.len() {
                    profile.active_dpi = index;
                }
                self.publish_both();
            }
            Command::EditStageDpi { stage, dpi } => {
                let dpi = clamp_dpi(self.snapshot.capabilities.dpi, dpi);
                let Some(profile) = self.active_profile_mut() else { return };
                if let Some(level) = profile.dpi_levels.get_mut(usize::from(stage)) {
                    level.x = dpi;
                    level.y = dpi;
                }
                self.publish_both();
            }
            Command::AddDpiLevel => {
                let active = self.active;
                let max_stages = self.max_stages;
                let range = self.snapshot.capabilities.dpi;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active) {
                    if profile.dpi_levels.len() < max_stages {
                        let last = profile
                            .dpi_levels
                            .last()
                            .map(|level| level.x)
                            .unwrap_or(800);
                        let next = clamp_dpi(range, last.saturating_mul(2).max(last + 100));
                        profile.dpi_levels.push(DpiLevel::uniform(next));
                        profile.active_dpi = (profile.dpi_levels.len() - 1) as u8;
                    }
                }
                self.publish_both();
            }
            Command::RemoveDpiLevel { index } => {
                let active = self.active;
                let mut changed = false;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active) {
                    if profile.dpi_levels.len() > 1 && usize::from(index) < profile.dpi_levels.len() {
                        profile.dpi_levels.remove(usize::from(index));
                        if usize::from(profile.active_dpi) >= profile.dpi_levels.len() {
                            profile.active_dpi = (profile.dpi_levels.len() - 1) as u8;
                        }
                        changed = true;
                    }
                }
                if changed {
                    self.publish_both();
                }
            }
            Command::ResetDpiLevels => {
                let defaults = default_profiles(&self.model_id);
                let active = self.active;
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active) {
                    if let Some(source) = defaults.get(usize::from(active)) {
                        profile.dpi_levels = source.dpi_levels.clone();
                        profile.active_dpi = 0;
                    }
                }
                self.publish_both();
            }
            Command::SetRate(rate) => {
                if !self.snapshot.capabilities.polling_rates.contains(&rate) {
                    return;
                }
                if let Some(profile) = self.active_profile_mut() {
                    profile.polling_rate = rate;
                }
                self.snapshot.current_rate = rate;
                self.publish_profiles();
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::AssignAction { button, layer, token } => {
                let Some(action) = token_to_action(&token) else {
                    self.toast(format!("Unknown action token: {token}"), true);
                    return;
                };
                self.assign(button, layer, action);
            }
            Command::AssignKeybind { button, layer, binding } => {
                self.assign(button, layer, ButtonAction::Keyboard(binding));
            }
            Command::ActivateProfile(slot) => {
                if self.profiles.iter().any(|p| p.index == slot) {
                    self.active = slot;
                    self.publish_both();
                }
            }
            Command::CreateProfile(name) => {
                if let Some(slot) = (0..self.max_profiles).find(|slot| !self.profiles.iter().any(|p| p.index == *slot)) {
                    let base = default_profiles(&self.model_id);
                    let mut profile = base.first().cloned().unwrap_or_default();
                    profile.index = slot;
                    profile.name = if name.trim().is_empty() { format!("Profile {}", slot + 1) } else { name.trim().to_string() };
                    profile.active_dpi = 0;
                    self.profiles.push(profile);
                    self.profiles.sort_by_key(|p| p.index);
                    self.active = slot;
                    self.publish_both();
                    self.toast("Profile created", false);
                } else {
                    self.toast("All onboard profile slots are in use", true);
                }
            }
            Command::DeleteProfile { slot } => {
                if self.profiles.len() <= 1 {
                    self.toast("At least one profile must remain", true);
                    return;
                }
                self.profiles.retain(|p| p.index != slot);
                if self.active == slot {
                    self.active = self.profiles.first().map(|p| p.index).unwrap_or(0);
                }
                self.publish_both();
                self.toast("Profile deleted", false);
            }
            Command::CopyProfile { source, target } => {
                let Some(mut copy) = self.profiles.iter().find(|p| p.index == source).cloned() else {
                    return;
                };
                copy.index = target;
                copy.name = format!("{} (copy)", copy.name);
                self.profiles.retain(|p| p.index != target);
                self.profiles.push(copy);
                self.profiles.sort_by_key(|p| p.index);
                self.publish_both();
                self.toast("Profile copied", false);
            }
            Command::InitProfile { slot } => {
                if slot >= self.max_profiles {
                    return;
                }
                let base = default_profiles(&self.model_id);
                let mut profile = base.first().cloned().unwrap_or_default();
                profile.index = slot;
                profile.name = format!("Profile {}", slot + 1);
                self.profiles.retain(|p| p.index != slot);
                self.profiles.push(profile);
                self.profiles.sort_by_key(|p| p.index);
                self.publish_both();
                self.toast("Profile initialized", false);
            }
            Command::RestoreDefaultProfiles => {
                self.profiles = default_profiles(&self.model_id);
                self.active = 0;
                self.publish_both();
                self.toast("Default profiles restored", false);
            }
            Command::RefreshProfiles => self.publish_profiles(),
            Command::Backup(_) | Command::Restore(_) | Command::ExportProfile { .. } | Command::ImportProfile { .. } => {
                self.toast("Profile files are not written by the demo device", false);
            }
            Command::SetSmartShift { mode, threshold } => {
                self.snapshot.smartshift_mode = mode.min(2);
                self.snapshot.smartshift_threshold = threshold.min(50);
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::SetWheelMode { hi_res, inverted } => {
                self.snapshot.wheel_hi_res = hi_res;
                self.snapshot.wheel_inverted = inverted;
                self.emit(Event::Snapshot(self.snapshot.clone()));
            }
            Command::ApplyLighting { .. } => {
                // Lighting is applied immediately on the virtual device; the UI keeps
                // its own managed colour/effect selection, so a short confirmation is enough.
                self.toast("Lighting applied to demo device", false);
            }
            Command::RefreshAudio => self.emit(Event::Snapshot(self.snapshot.clone())),
            Command::BuildDiagnostics => {
                let text = format!(
                    "LX-Hub demo device report\nmodel: {} ({})\nconnection: virtual demo transport\nfirmware: {}\nprofiles: {} / {} slots\nDPI stages: {}\npolling rates: {}\n",
                    self.snapshot.model_name,
                    self.model_id,
                    self.snapshot.firmware,
                    self.profiles.len(),
                    self.max_profiles,
                    self.snapshot.dpi_stages.len(),
                    self.snapshot
                        .capabilities
                        .polling_rates
                        .iter()
                        .map(|r| r.as_hz().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                self.emit(Event::Diagnostics(text));
            }
            // Audio, keyboard, automation and macro commands are outside the mouse demo surface.
            _ => {}
        }
    }

    fn assign(&mut self, button: u8, layer: u8, action: ButtonAction) {
        let active = self.active;
        let Some(profile) = self.profiles.iter_mut().find(|p| p.index == active) else {
            return;
        };
        let list = if layer == 1 { &mut profile.gshift_buttons } else { &mut profile.buttons };
        if let Some(existing) = list.iter_mut().find(|b| b.button == button) {
            existing.action = action;
        } else {
            list.push(ButtonAssignment::new(button, action));
        }
        self.publish_profiles();
        let snapshot = self.snapshot.clone();
        self.emit(Event::Snapshot(snapshot));
        self.toast("Button binding saved", false);
    }
}

fn clamp_dpi(range: lxhub_core::DpiRange, dpi: u16) -> u16 {
    let min = range.min.max(100);
    let max = range.max.max(min);
    let step = range.step.max(1);
    let clamped = dpi.clamp(min, max);
    let snapped = min + ((clamped - min) / step) * step;
    snapped.min(max)
}

/// Factory-style profiles for the demo device.
fn default_profiles(model_id: &str) -> Vec<Profile> {
    let _ = model_id;
    let dpi_default = |dpi: u16| DpiLevel::uniform(dpi);
    let profile = |index: u8, name: &str, stages: Vec<DpiLevel>, rate: PollingRate, buttons: Vec<ButtonAssignment>, gshift: Vec<ButtonAssignment>| Profile {
        index,
        name: name.into(),
        dpi_levels: stages,
        active_dpi: 0,
        polling_rate: rate,
        buttons,
        gshift_buttons: gshift,
        lighting: LightingConfig { brightness: 100, effect: LightingEffect::Off },
    };

    let primary = vec![
        ButtonAssignment::new(1, ButtonAction::Mouse(MouseAction::Left)),
        ButtonAssignment::new(2, ButtonAction::Mouse(MouseAction::Right)),
        ButtonAssignment::new(3, ButtonAction::Mouse(MouseAction::Middle)),
        ButtonAssignment::new(4, ButtonAction::Mouse(MouseAction::Back)),
        ButtonAssignment::new(5, ButtonAction::Mouse(MouseAction::Forward)),
        ButtonAssignment::new(6, ButtonAction::GShift),
        ButtonAssignment::new(7, ButtonAction::Mouse(MouseAction::DpiDown)),
        ButtonAssignment::new(8, ButtonAction::Mouse(MouseAction::DpiUp)),
        ButtonAssignment::new(9, ButtonAction::Mouse(MouseAction::DpiCycle)),
        ButtonAssignment::new(10, ButtonAction::Mouse(MouseAction::ScrollLeft)),
        ButtonAssignment::new(11, ButtonAction::Mouse(MouseAction::ScrollRight)),
    ];
    let shifted = vec![
        ButtonAssignment::new(6, ButtonAction::Mouse(MouseAction::ProfileCycleUp)),
        ButtonAssignment::new(7, ButtonAction::Media(MediaKey::Previous)),
        ButtonAssignment::new(8, ButtonAction::Media(MediaKey::Next)),
        ButtonAssignment::new(9, ButtonAction::Media(MediaKey::PlayPause)),
        ButtonAssignment::new(
            10,
            ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::new(true, true, false, false),
                Key::C,
            )),
        ),
        ButtonAssignment::new(
            11,
            ButtonAction::Keyboard(KeyboardBinding::new(KeyModifiers::NONE, Key::Escape)),
        ),
    ];

    vec![
        profile(
            0,
            "FPS Apex",
            vec![
                dpi_default(800).with_default(),
                dpi_default(1600),
                dpi_default(3200),
                dpi_default(6400),
                dpi_default(1000).with_sniper(),
            ],
            PollingRate::Hz1000,
            primary.clone(),
            shifted.clone(),
        ),
        profile(
            1,
            "Productivity",
            vec![dpi_default(1000).with_default(), dpi_default(2000), dpi_default(4000)],
            PollingRate::Hz500,
            primary.clone(),
            shifted.clone(),
        ),
        profile(
            2,
            "Editing",
            vec![dpi_default(1200), dpi_default(2400).with_default(), dpi_default(4800)],
            PollingRate::Hz500,
            primary,
            shifted,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::DpiRange;

    #[test]
    fn demo_profiles_cover_real_slots_stages_and_layers() {
        let profiles = default_profiles("g903-hero");
        assert_eq!(profiles.len(), 3);
        assert_eq!(
            profiles.iter().map(|p| p.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let first = &profiles[0];
        assert_eq!(first.dpi_levels.len(), 5);
        assert!(first.dpi_levels[0].is_default);
        assert!(first.dpi_levels.iter().any(|level| level.is_sniper));
        assert!(first.buttons.iter().any(|b| b.action == ButtonAction::GShift));
        assert!(!first.gshift_buttons.is_empty());
        for profile in &profiles {
            assert!(profile.dpi_levels.iter().all(|level| level.x == level.y));
            assert!(profile.buttons.len() <= 11);
        }
    }

    #[test]
    fn demo_dpi_clamp_snaps_to_step_and_range() {
        let range = DpiRange::new(100, 25600, 50);
        assert_eq!(clamp_dpi(range, 50), 100);
        assert_eq!(clamp_dpi(range, 800), 800);
        assert_eq!(clamp_dpi(range, 805), 800);
        assert_eq!(clamp_dpi(range, u16::MAX), 25600);
    }
}

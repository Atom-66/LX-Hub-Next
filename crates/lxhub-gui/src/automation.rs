//! Background automation: persisted rules, live lighting, and Valve GSI.
//!
//! The automation thread owns timers, host sampling and the GSI listener. All
//! HID++ work stays on the GUI worker thread; action requests and lighting
//! frames travel back through the worker command channel.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lxhub_core::RgbColor;
use lxhub_daemon::lighting::sampler::Sampler;
use lxhub_daemon::{
    AppContext, AppMatcher, CommandSampler, DEFAULT_GSI_PORT, DaemonError, GsiConfig, GsiServer,
    GsiSummary, LightingEngine, LiveEffect, SampleFrame, SampleKind,
};
use serde::{Deserialize, Serialize};

use crate::messages::Command;

const TICK_INTERVAL: Duration = Duration::from_millis(200);
const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);
const GSI_STALE_AFTER: Duration = Duration::from_secs(30);
const WAVE_PERIOD_MS: u16 = 4000;

/// Host-driven live lighting mode exposed in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LiveLightingMode {
    #[default]
    Off,
    Screen,
    Audio,
    Wave,
    Dpi,
    Game,
}

impl LiveLightingMode {
    /// Stable lowercase identifier used by the frontend view.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Screen => "screen",
            Self::Audio => "audio",
            Self::Wave => "wave",
            Self::Dpi => "dpi",
            Self::Game => "game",
        }
    }
}

/// What a matched automation rule should do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RuleTarget {
    Profile { slot: u8 },
    Lighting { mode: LiveLightingMode },
}

impl Default for RuleTarget {
    fn default() -> Self {
        Self::Profile { slot: 0 }
    }
}

fn default_enabled() -> bool {
    true
}

/// A persisted trigger -> action rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub matcher: AppMatcher,
    pub target: RuleTarget,
}

impl Default for AutomationRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            matcher: AppMatcher::default(),
            target: RuleTarget::default(),
        }
    }
}

/// Frontend/worker rule draft. Empty `id` creates a new rule; a non-empty id
/// updates an existing one.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuleDraft {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub process: Option<String>,
    pub window_title: Option<String>,
    pub steam_app_id: Option<u32>,
    pub target: String,
    pub profile_slot: Option<u8>,
    pub lighting_mode: Option<LiveLightingMode>,
}

impl Default for RuleDraft {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            process: None,
            window_title: None,
            steam_app_id: None,
            target: "profile".to_string(),
            profile_slot: None,
            lighting_mode: None,
        }
    }
}

/// Persisted automation settings stored as `lx-hub/automation.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationSettings {
    pub enabled: bool,
    pub live_lighting: LiveLightingMode,
    pub gsi: GsiConfig,
    pub rules: Vec<AutomationRule>,
}

impl Default for AutomationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            live_lighting: LiveLightingMode::Off,
            gsi: GsiConfig {
                port: DEFAULT_GSI_PORT,
                ..GsiConfig::default()
            },
            rules: Vec::new(),
        }
    }
}

impl AutomationSettings {
    /// Path of the persisted automation settings inside `dir`.
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join("automation.json")
    }

    /// Loads settings from `dir/automation.json`; a missing file yields defaults.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = Self::path_in(dir);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(format!("Failed to read {}: {err}", path.display())),
        };
        serde_json::from_str(&text)
            .map_err(|err| format!("Invalid automation config at {}: {err}", path.display()))
    }

    /// Saves settings atomically (write temporary file, then rename).
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir)
            .map_err(|err| format!("Failed to create {}: {err}", dir.display()))?;
        let path = Self::path_in(dir);
        let temp = dir.join(format!("automation.json.tmp.{}", std::process::id()));
        let body = serde_json::to_string_pretty(self)
            .map_err(|err| format!("Failed to encode automation config: {err}"))?;
        if let Err(err) = fs::write(&temp, body) {
            let _ = fs::remove_file(&temp);
            return Err(format!("Failed to write {}: {err}", temp.display()));
        }
        if let Err(err) = fs::rename(&temp, &path) {
            let _ = fs::remove_file(&temp);
            return Err(format!("Failed to replace {}: {err}", path.display()));
        }
        Ok(())
    }

    /// Creates or updates a rule from the frontend draft and returns its id.
    pub fn save_rule(&mut self, draft: RuleDraft) -> Result<String, String> {
        let process = clean_field(draft.process);
        let window_title = clean_field(draft.window_title);
        let matcher = AppMatcher {
            process,
            window_title,
            steam_app_id: draft.steam_app_id,
        };
        if matcher.is_empty() {
            return Err(
                "A rule needs at least one trigger (process, window title, or Steam app id)"
                    .to_string(),
            );
        }
        let target = match draft.target.as_str() {
            "" | "profile" => RuleTarget::Profile {
                slot: draft.profile_slot.unwrap_or(0),
            },
            "lighting" => RuleTarget::Lighting {
                mode: draft.lighting_mode.unwrap_or_default(),
            },
            other => return Err(format!("Unknown rule target: {other}")),
        };
        let existing = if draft.id.trim().is_empty() {
            None
        } else {
            Some(
                self.rules
                    .iter()
                    .position(|rule| rule.id == draft.id)
                    .ok_or_else(|| format!("Unknown rule id: {}", draft.id))?,
            )
        };
        let id = match existing {
            Some(index) => self.rules[index].id.clone(),
            None => self.next_rule_id(),
        };
        let name = match draft.name.trim() {
            "" => format!("Rule {}", self.rules.len() + 1),
            value => value.to_string(),
        };
        let rule = AutomationRule {
            id: id.clone(),
            name,
            enabled: draft.enabled,
            matcher,
            target,
        };
        match existing {
            Some(index) => self.rules[index] = rule,
            None => self.rules.push(rule),
        }
        Ok(id)
    }

    /// Deletes a rule by id.
    pub fn delete_rule(&mut self, id: &str) -> Result<(), String> {
        let Some(index) = self.rules.iter().position(|rule| rule.id == id) else {
            return Err(format!("Unknown rule id: {id}"));
        };
        self.rules.remove(index);
        Ok(())
    }

    /// Resolves the highest-specificity enabled rule; ties keep declaration order.
    pub fn resolve<'a>(&'a self, ctx: &AppContext<'_>) -> Option<&'a AutomationRule> {
        let mut best: Option<(u32, &AutomationRule)> = None;
        for rule in &self.rules {
            if !rule.enabled || !rule.matcher.matches(ctx) {
                continue;
            }
            let score = rule.matcher.specificity();
            match best {
                Some((best_score, _)) if score <= best_score => {}
                _ => best = Some((score, rule)),
            }
        }
        best.map(|(_, rule)| rule)
    }

    fn next_rule_id(&self) -> String {
        let mut max = 0u32;
        for rule in &self.rules {
            if let Some(rest) = rule.id.strip_prefix("rule-")
                && let Ok(value) = rest.parse::<u32>()
            {
                max = max.max(value);
            }
        }
        loop {
            max = max.saturating_add(1);
            let candidate = format!("rule-{max}");
            if !self.rules.iter().any(|rule| rule.id == candidate) {
                return candidate;
            }
        }
    }
}

fn clean_field(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Preserves an unreadable automation config before a successful save replaces
/// it, so malformed user data is never silently destroyed.
fn preserve_corrupt_config(dir: &Path) -> Result<(), String> {
    let source = AutomationSettings::path_in(dir);
    if !source.exists() {
        return Ok(());
    }
    let mut backup = dir.join("automation.json.corrupt");
    let mut suffix = 1u32;
    while backup.exists() {
        backup = dir.join(format!("automation.json.corrupt.{suffix}"));
        suffix = suffix.saturating_add(1);
    }
    fs::copy(&source, &backup).map(|_| ()).map_err(|err| {
        format!(
            "Failed to preserve unreadable config at {}: {err}",
            backup.display()
        )
    })
}

fn load_or_default(dir: Option<&Path>) -> (AutomationSettings, Option<String>) {
    match dir {
        Some(dir) => match AutomationSettings::load(dir) {
            Ok(settings) => (settings, None),
            Err(err) => (AutomationSettings::default(), Some(err)),
        },
        None => (
            AutomationSettings::default(),
            Some("Cannot locate the XDG config directory (HOME is unset)".to_string()),
        ),
    }
}

/// Current GSI listener state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GsiRuntimeStatus {
    pub enabled: bool,
    pub listening: bool,
    pub bind: String,
    pub port: u16,
    pub last_game: Option<String>,
    pub error: Option<String>,
}

/// A projection of automation configuration and runtime state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationSnapshot {
    pub enabled: bool,
    pub running: bool,
    pub rules: Vec<AutomationRule>,
    pub live_lighting: LiveLightingMode,
    pub effective_lighting: LiveLightingMode,
    pub active_rule_id: Option<String>,
    pub active_rule_name: Option<String>,
    pub active_game: Option<String>,
    pub gsi: GsiRuntimeStatus,
    pub context_available: bool,
    pub context_source: Option<String>,
    pub context_error: Option<String>,
    pub sampler_active: bool,
    pub sampler_available: bool,
    pub sampler_error: Option<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

impl AutomationSnapshot {
    fn from_settings(settings: &AutomationSettings, running: bool, error: Option<&str>) -> Self {
        Self {
            enabled: settings.enabled,
            running,
            rules: settings.rules.clone(),
            live_lighting: settings.live_lighting,
            effective_lighting: settings.live_lighting,
            active_rule_id: None,
            active_rule_name: None,
            active_game: None,
            gsi: GsiRuntimeStatus {
                enabled: settings.gsi.enabled,
                listening: false,
                bind: settings.gsi.bind.clone(),
                port: settings.gsi.port,
                last_game: None,
                error: None,
            },
            context_available: false,
            context_source: None,
            context_error: Some(
                "Focused-window detection is unavailable; waiting for a GSI payload.".to_string(),
            ),
            sampler_active: false,
            sampler_available: false,
            sampler_error: None,
            warnings: Vec::new(),
            error: error.map(str::to_string),
        }
    }
}

/// Device facts the automation runtime needs, mirroring the active session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceState {
    pub connected: bool,
    pub rgb_zones: u8,
    pub profile_slots: u8,
    pub current_dpi: u16,
}

/// A lighting command applied to the device on the worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightingFrame {
    On(Vec<RgbColor>),
    Off,
}

/// Coalescing mailbox for lighting frames; only the latest frame is kept.
#[derive(Debug, Clone, Default)]
pub struct LightingMailbox {
    latest: Arc<Mutex<Option<LightingFrame>>>,
    pending: Arc<AtomicBool>,
}

impl LightingMailbox {
    /// Publishes `frame`, returning true when a worker notification is needed.
    pub fn publish(&self, frame: LightingFrame) -> bool {
        if let Ok(mut slot) = self.latest.lock() {
            *slot = Some(frame);
        }
        !self.pending.swap(true, Ordering::SeqCst)
    }

    /// Takes the latest frame and clears the pending notification flag.
    pub fn take(&self) -> Option<LightingFrame> {
        self.pending.store(false, Ordering::SeqCst);
        self.latest.lock().ok().and_then(|mut slot| slot.take())
    }
}

/// Maps a UI lighting mode to the daemon lighting engine effect.
pub fn effect_for_mode(mode: LiveLightingMode, summary: Option<&GsiSummary>) -> LiveEffect {
    match mode {
        LiveLightingMode::Off => LiveEffect::Off,
        LiveLightingMode::Screen => LiveEffect::ScreenSample,
        LiveLightingMode::Audio => LiveEffect::AudioSample,
        LiveLightingMode::Wave => LiveEffect::Wave {
            period_ms: WAVE_PERIOD_MS,
        },
        LiveLightingMode::Dpi => LiveEffect::DpiColor,
        LiveLightingMode::Game => LiveEffect::Static(game_color(summary)),
    }
}

fn game_color(summary: Option<&GsiSummary>) -> RgbColor {
    let Some(summary) = summary else {
        return RgbColor::new(34, 211, 238);
    };
    let health = summary.player_health;
    if summary.player_alive == Some(false) || health == Some(0) {
        return RgbColor::new(239, 68, 68);
    }
    match health {
        Some(value) if value <= 25 => RgbColor::new(239, 68, 68),
        Some(value) if value <= 60 => RgbColor::new(245, 158, 11),
        Some(_) => RgbColor::new(34, 197, 94),
        None if summary.player_alive == Some(true) => RgbColor::new(34, 197, 94),
        None => RgbColor::new(34, 211, 238),
    }
}

struct ModeSampler {
    kind: SampleKind,
    program: String,
    args: Vec<String>,
    timeout: String,
    accept_timeout: bool,
    width: u32,
    height: u32,
}

impl ModeSampler {
    fn for_mode(mode: LiveLightingMode) -> Option<Self> {
        match mode {
            LiveLightingMode::Screen => Some(Self {
                kind: SampleKind::Screen,
                program: "grim".to_string(),
                args: vec!["-t".into(), "raw".into(), "-".into()],
                timeout: "2s".to_string(),
                accept_timeout: false,
                width: 1,
                height: u32::MAX,
            }),
            LiveLightingMode::Audio => Some(Self {
                kind: SampleKind::Audio,
                program: "pw-cat".to_string(),
                args: vec![
                    "--record".into(),
                    "--format".into(),
                    "s16".into(),
                    "--rate".into(),
                    "48000".into(),
                    "--channels".into(),
                    "1".into(),
                    "-".into(),
                ],
                timeout: "0.25s".to_string(),
                accept_timeout: true,
                width: 0,
                height: 0,
            }),
            _ => None,
        }
    }
}

impl Sampler for ModeSampler {
    fn capture(&mut self) -> lxhub_daemon::Result<SampleFrame> {
        let output = ProcessCommand::new("timeout")
            .arg(&self.timeout)
            .arg(&self.program)
            .args(&self.args)
            .output()
            .map_err(|err| DaemonError::Sampler(format!("spawn {}: {err}", self.program)))?;
        let code = output.status.code();
        if !(output.status.success() || (self.accept_timeout && code == Some(124))) {
            return Err(DaemonError::Sampler(format!(
                "{} exited with {}",
                self.program, output.status
            )));
        }
        Ok(CommandSampler::decode(
            self.kind,
            self.width,
            self.height,
            &output.stdout,
        ))
    }
}

struct SamplerState {
    mode: LiveLightingMode,
    sampler: Box<dyn Sampler>,
    last_capture: Option<Instant>,
}

struct GsiHandle {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

enum RuntimeMessage {
    Stop,
    UpdateSettings(AutomationSettings),
    Device(DeviceState),
    GsiSummary(GsiSummary),
    /// System resumed from suspend: republish the current frame and reapply
    /// the active profile rule even if nothing else changed.
    Resume,
}

struct RuntimeWorker {
    settings: AutomationSettings,
    base_error: Option<String>,
    tx_cmd: Sender<Command>,
    shared: Arc<Mutex<AutomationSnapshot>>,
    mailbox: LightingMailbox,
    self_tx: Sender<RuntimeMessage>,
    device: DeviceState,
    gsi: Option<GsiHandle>,
    gsi_status: GsiRuntimeStatus,
    gsi_summary: Option<GsiSummary>,
    gsi_last: Option<Instant>,
    engine: LightingEngine,
    sampler: Option<SamplerState>,
    active_rule_id: Option<String>,
    active_rule_name: Option<String>,
    applied_profile_request: Option<(String, u8, bool, u8)>,
    effective_mode: LiveLightingMode,
    last_mode: Option<LiveLightingMode>,
    last_published: Option<Vec<RgbColor>>,
    driving: bool,
    apply_warning: Option<String>,
    context_available: bool,
    context_source: Option<String>,
    context_error: Option<String>,
    sampler_active: bool,
    sampler_available: bool,
    sampler_error: Option<String>,
    started: Instant,
    /// Set after an idle status was published; cleared on any runtime message
    /// so idle ticks skip snapshot allocation and equality checks.
    idle_published: bool,
}

impl RuntimeWorker {
    fn new(
        settings: AutomationSettings,
        tx_cmd: Sender<Command>,
        shared: Arc<Mutex<AutomationSnapshot>>,
        mailbox: LightingMailbox,
        self_tx: Sender<RuntimeMessage>,
        base_error: Option<String>,
    ) -> Self {
        let gsi_status = GsiRuntimeStatus {
            enabled: settings.gsi.enabled,
            listening: false,
            bind: settings.gsi.bind.clone(),
            port: settings.gsi.port,
            last_game: None,
            error: None,
        };
        Self {
            settings,
            base_error,
            tx_cmd,
            shared,
            mailbox,
            self_tx,
            device: DeviceState::default(),
            gsi: None,
            gsi_status,
            gsi_summary: None,
            gsi_last: None,
            engine: LightingEngine::new(0),
            sampler: None,
            active_rule_id: None,
            active_rule_name: None,
            applied_profile_request: None,
            effective_mode: LiveLightingMode::Off,
            last_mode: None,
            last_published: None,
            driving: false,
            apply_warning: None,
            context_available: false,
            context_source: None,
            context_error: Some(
                "Focused-window detection is unavailable; waiting for a GSI payload.".to_string(),
            ),
            sampler_active: false,
            sampler_available: false,
            sampler_error: None,
            started: Instant::now(),
            idle_published: false,
        }
    }

    fn run(mut self, rx: Receiver<RuntimeMessage>) {
        use std::sync::mpsc::RecvTimeoutError;
        self.ensure_gsi();
        self.tick(Instant::now());
        loop {
            match rx.recv_timeout(TICK_INTERVAL) {
                Ok(RuntimeMessage::Stop) => break,
                Ok(message) => {
                    self.handle(message);
                    self.tick(Instant::now());
                }
                Err(RecvTimeoutError::Timeout) => self.tick(Instant::now()),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.stop_gsi();
        self.publish_off_if_driving();
    }

    fn handle(&mut self, message: RuntimeMessage) {
        self.idle_published = false;
        match message {
            RuntimeMessage::Stop => {}
            RuntimeMessage::UpdateSettings(settings) => {
                let gsi_changed = settings.gsi != self.settings.gsi;
                self.settings = settings;
                if gsi_changed {
                    self.stop_gsi();
                    self.gsi_summary = None;
                    self.gsi_last = None;
                    self.gsi_status.last_game = None;
                    self.ensure_gsi();
                }
            }
            RuntimeMessage::Device(state) => {
                let zones_changed = state.rgb_zones != self.device.rgb_zones;
                self.device = state;
                if zones_changed {
                    self.engine = LightingEngine::new(self.device.rgb_zones);
                    self.last_published = None;
                    self.last_mode = None;
                    self.sampler = None;
                    self.sampler_available = false;
                }
            }
            RuntimeMessage::GsiSummary(summary) => {
                self.gsi_status.last_game = summary.game.clone();
                self.gsi_status.error = None;
                self.gsi_status.listening = self.gsi.is_some();
                self.gsi_summary = Some(summary);
                self.gsi_last = Some(Instant::now());
            }
            RuntimeMessage::Resume => {
                // Firmware lighting/profile state may have been reset while
                // suspended; force the next tick to resend lighting frames and
                // re-activate a rule-selected onboard profile.
                self.last_published = None;
                self.last_mode = None;
                self.applied_profile_request = None;
            }
        }
    }

    fn tick(&mut self, now: Instant) {
        if self.idle_published && self.is_idle() {
            return;
        }
        self.refresh_stale_gsi(now);
        self.recompute_rule();
        self.update_lighting(now);
        self.publish_status();
        self.idle_published = self.is_idle();
    }

    /// True when no rule, GSI payload, sampler or lighting animation can
    /// change the published status; idle ticks then do no work at all.
    fn is_idle(&self) -> bool {
        self.settings.live_lighting == LiveLightingMode::Off
            && self.effective_mode == LiveLightingMode::Off
            && self.last_mode == Some(LiveLightingMode::Off)
            && self.active_rule_id.is_none()
            && self.active_rule_name.is_none()
            && self.applied_profile_request.is_none()
            && self.apply_warning.is_none()
            && self.gsi_summary.is_none()
            && self.gsi_last.is_none()
            && self.sampler.is_none()
            && !self.sampler_active
            && !self.driving
            && self.last_published.is_none()
    }

    fn refresh_stale_gsi(&mut self, now: Instant) {
        if let Some(last) = self.gsi_last
            && now.duration_since(last) > GSI_STALE_AFTER
        {
            self.gsi_summary = None;
            self.gsi_last = None;
            self.gsi_status.last_game = None;
        }
    }

    fn recompute_rule(&mut self) {
        let game = self.gsi_summary.as_ref().and_then(|s| s.game.clone());
        if let Some(game) = &game {
            self.context_available = true;
            self.context_source = Some("Valve GSI".to_string());
            self.context_error = None;
            let _ = game;
        } else {
            self.context_available = false;
            self.context_source = None;
            self.context_error = Some(
                "Focused-window detection is unavailable; waiting for a GSI payload.".to_string(),
            );
        }
        let resolved = {
            let ctx = AppContext {
                process: None,
                window_title: game.as_deref(),
                steam_app_id: None,
            };
            self.settings
                .resolve(&ctx)
                .map(|rule| (rule.id.clone(), rule.name.clone(), rule.target.clone()))
        };
        let profile_request = resolved.as_ref().and_then(|(id, _, target)| match target {
            RuleTarget::Profile { slot } => Some((
                id.clone(),
                *slot,
                self.device.connected,
                self.device.profile_slots,
            )),
            RuleTarget::Lighting { .. } => None,
        });
        if profile_request != self.applied_profile_request {
            self.applied_profile_request = profile_request.clone();
            if let Some((_, slot, connected, slots)) = profile_request
                && connected
                && slot < slots
            {
                let _ = self
                    .tx_cmd
                    .send(Command::AutomationActivateProfile { slot });
            }
        }
        self.active_rule_id = resolved.as_ref().map(|(id, _, _)| id.clone());
        self.active_rule_name = resolved.as_ref().map(|(_, name, _)| name.clone());
        self.effective_mode = resolved
            .as_ref()
            .map(|(_, _, target)| match target {
                RuleTarget::Lighting { mode } => *mode,
                RuleTarget::Profile { .. } => self.settings.live_lighting,
            })
            .unwrap_or(self.settings.live_lighting);
        self.apply_warning = match resolved.as_ref().map(|(_, _, target)| target) {
            Some(RuleTarget::Profile { slot }) => {
                if !self.device.connected {
                    Some("No device is connected for profile automation.".to_string())
                } else if self.device.profile_slots == 0 || *slot >= self.device.profile_slots {
                    Some(format!(
                        "Profile slot {} is not available on the connected device.",
                        u16::from(*slot) + 1
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
    }

    fn update_lighting(&mut self, now: Instant) {
        let mode = self.effective_mode;
        if self.last_mode != Some(mode) {
            self.last_mode = Some(mode);
            self.last_published = None;
            if !matches!(mode, LiveLightingMode::Screen | LiveLightingMode::Audio) {
                self.sampler = None;
            }
        }
        if self.device.rgb_zones == 0 {
            self.sampler = None;
            self.sampler_active = false;
            self.sampler_available = false;
            self.sampler_error = None;
            self.publish_off_if_driving();
            return;
        }

        let needs_sampler = matches!(mode, LiveLightingMode::Screen | LiveLightingMode::Audio);
        self.sampler_active = needs_sampler;
        if needs_sampler {
            if self.sampler.as_ref().map(|state| state.mode) != Some(mode) {
                self.sampler = ModeSampler::for_mode(mode).map(|sampler| SamplerState {
                    mode,
                    sampler: Box::new(sampler),
                    last_capture: None,
                });
                self.sampler_available = false;
                self.sampler_error = None;
            }
            let due = self.sampler.as_ref().is_some_and(|state| {
                state
                    .last_capture
                    .is_none_or(|last| now.duration_since(last) >= SAMPLE_INTERVAL)
            });
            if due {
                let captured = self.sampler.as_mut().map(|state| {
                    state.last_capture = Some(now);
                    state.sampler.capture()
                });
                match captured {
                    Some(Ok(frame)) => {
                        self.engine.feed_sample(frame);
                        self.sampler_available = true;
                        self.sampler_error = None;
                    }
                    Some(Err(err)) => {
                        self.sampler_available = false;
                        self.sampler_error = Some(err.to_string());
                    }
                    None => {
                        self.sampler_available = false;
                    }
                }
            }
        } else {
            self.sampler = None;
            self.sampler_active = false;
            self.sampler_available = false;
            self.sampler_error = None;
        }

        let desired = effect_for_mode(mode, self.gsi_summary.as_ref());
        if self.engine.effect() != desired {
            self.engine.set_effect(desired);
            self.last_published = None;
        }
        let can_render = match mode {
            LiveLightingMode::Off => false,
            LiveLightingMode::Screen | LiveLightingMode::Audio => {
                self.sampler.is_some() && self.sampler_available
            }
            _ => true,
        };
        if !can_render {
            if mode == LiveLightingMode::Off {
                self.publish_off_if_driving();
            }
            return;
        }
        let dpi = if self.device.current_dpi == 0 {
            800
        } else {
            self.device.current_dpi
        };
        let colors = self
            .engine
            .frame(self.started.elapsed().as_millis() as u64, dpi);
        if colors.is_empty() {
            return;
        }
        if self.last_published.as_ref() != Some(&colors) {
            self.publish_frame(LightingFrame::On(colors.clone()));
            self.last_published = Some(colors);
            self.driving = true;
        }
    }

    fn publish_frame(&self, frame: LightingFrame) {
        if self.mailbox.publish(frame) {
            let _ = self.tx_cmd.send(Command::AutomationFrameReady);
        }
    }

    fn publish_off_if_driving(&mut self) {
        if self.driving {
            self.publish_frame(LightingFrame::Off);
            self.driving = false;
            self.last_published = None;
        }
    }

    fn ensure_gsi(&mut self) {
        if !self.settings.gsi.enabled {
            self.stop_gsi();
            self.gsi_status.enabled = false;
            self.gsi_status.listening = false;
            self.gsi_status.bind = self.settings.gsi.bind.clone();
            self.gsi_status.port = self.settings.gsi.port;
            self.gsi_status.error = None;
            return;
        }
        self.gsi_status.enabled = true;
        self.gsi_status.bind = self.settings.gsi.bind.clone();
        self.gsi_status.port = self.settings.gsi.port;
        if self.gsi.is_some() {
            return;
        }
        let raw = format!("{}:{}", self.settings.gsi.bind, self.settings.gsi.port);
        let addr: SocketAddr = match raw.parse() {
            Ok(addr) => addr,
            Err(err) => {
                self.gsi_status.listening = false;
                self.gsi_status.error = Some(format!("Invalid GSI listen address {raw}: {err}"));
                return;
            }
        };
        let server = match GsiServer::bind(addr) {
            Ok(server) => server,
            Err(err) => {
                self.gsi_status.listening = false;
                self.gsi_status.error = Some(format!("GSI listener unavailable: {err}"));
                return;
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let tx = self.self_tx.clone();
        let spawned = thread::Builder::new()
            .name("lxhub-gsi".to_string())
            .spawn(move || {
                server.serve(stop_thread, move |summary| {
                    let _ = tx.send(RuntimeMessage::GsiSummary(summary));
                });
            });
        match spawned {
            Ok(handle) => {
                self.gsi = Some(GsiHandle { stop, handle });
                self.gsi_status.listening = true;
                self.gsi_status.error = None;
            }
            Err(err) => {
                self.gsi_status.listening = false;
                self.gsi_status.error = Some(format!("Failed to start GSI listener thread: {err}"));
            }
        }
    }

    fn stop_gsi(&mut self) {
        if let Some(handle) = self.gsi.take() {
            handle.stop.store(true, Ordering::SeqCst);
            let _ = handle.handle.join();
        }
        self.gsi_status.listening = false;
    }

    fn build_snapshot(&self) -> AutomationSnapshot {
        let mut warnings = Vec::new();
        if let Some(warning) = &self.apply_warning {
            warnings.push(warning.clone());
        }
        if self.effective_mode != LiveLightingMode::Off && self.device.rgb_zones == 0 {
            warnings.push("Live lighting is idle: no RGB-capable device is connected.".into());
        }
        AutomationSnapshot {
            enabled: self.settings.enabled,
            running: true,
            rules: self.settings.rules.clone(),
            live_lighting: self.settings.live_lighting,
            effective_lighting: self.effective_mode,
            active_rule_id: self.active_rule_id.clone(),
            active_rule_name: self.active_rule_name.clone(),
            active_game: self.gsi_summary.as_ref().and_then(|s| s.game.clone()),
            gsi: self.gsi_status.clone(),
            context_available: self.context_available,
            context_source: self.context_source.clone(),
            context_error: self.context_error.clone(),
            sampler_active: self.sampler_active,
            sampler_available: self.sampler_available,
            sampler_error: self.sampler_error.clone(),
            warnings,
            error: self.base_error.clone(),
        }
    }

    fn publish_status(&self) {
        let next = self.build_snapshot();
        let changed = match self.shared.lock() {
            Ok(mut guard) => {
                if *guard == next {
                    false
                } else {
                    *guard = next;
                    true
                }
            }
            Err(_) => false,
        };
        if changed {
            let _ = self.tx_cmd.send(Command::AutomationStatusUpdated);
        }
    }
}

struct AutomationRuntime {
    control: Sender<RuntimeMessage>,
    handle: Option<JoinHandle<()>>,
}

impl AutomationRuntime {
    fn spawn(
        settings: AutomationSettings,
        tx_cmd: Sender<Command>,
        shared: Arc<Mutex<AutomationSnapshot>>,
        mailbox: LightingMailbox,
        base_error: Option<String>,
    ) -> Result<Self, String> {
        let (control, rx) = mpsc::channel();
        let self_tx = control.clone();
        let handle = thread::Builder::new()
            .name("lxhub-automation".to_string())
            .spawn(move || {
                RuntimeWorker::new(settings, tx_cmd, shared, mailbox, self_tx, base_error).run(rx);
            })
            .map_err(|err| format!("Failed to start automation thread: {err}"))?;
        Ok(Self {
            control,
            handle: Some(handle),
        })
    }

    fn stop(&mut self) {
        let _ = self.control.send(RuntimeMessage::Stop);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AutomationRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Worker-owned automation manager. It persists settings synchronously on the
/// worker thread and owns the optional background runtime.
pub struct AutomationManager {
    settings: AutomationSettings,
    config_dir: Option<PathBuf>,
    load_error: Option<String>,
    runtime: Option<AutomationRuntime>,
    shared: Arc<Mutex<AutomationSnapshot>>,
    mailbox: LightingMailbox,
    tx_cmd: Sender<Command>,
}

impl AutomationManager {
    /// Loads saved settings and starts automation when enabled.
    pub fn new(config_dir: Option<PathBuf>, tx_cmd: Sender<Command>) -> Self {
        let (settings, load_error) = load_or_default(config_dir.as_deref());
        let shared = Arc::new(Mutex::new(AutomationSnapshot::from_settings(
            &settings,
            false,
            load_error.as_deref(),
        )));
        let mut manager = Self {
            settings,
            config_dir,
            load_error,
            runtime: None,
            shared,
            mailbox: LightingMailbox::default(),
            tx_cmd,
        };
        if manager.settings.enabled {
            manager.start_runtime();
        }
        manager
    }

    /// Latest automation status.
    pub fn snapshot(&self) -> AutomationSnapshot {
        self.shared
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| {
                AutomationSnapshot::from_settings(&self.settings, false, self.load_error.as_deref())
            })
    }

    /// Takes the latest coalesced lighting frame, if any.
    pub fn take_frame(&self) -> Option<LightingFrame> {
        self.mailbox.take()
    }

    /// Enables or disables background automation, starting/stopping its thread.
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if enabled == self.settings.enabled {
            if enabled && self.runtime.is_none() {
                self.start_runtime();
            }
            return Ok(());
        }
        let mut next = self.settings.clone();
        next.enabled = enabled;
        self.save_candidate(&next)?;
        self.settings = next;
        self.load_error = None;
        if enabled {
            self.start_runtime();
        } else {
            self.stop_runtime();
        }
        Ok(())
    }

    /// Updates the global live lighting mode.
    pub fn set_live_lighting_mode(&mut self, mode: LiveLightingMode) -> Result<(), String> {
        let mut next = self.settings.clone();
        next.live_lighting = mode;
        self.commit(next)
    }

    /// Enables or disables the Valve GSI listener.
    pub fn set_gsi_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let mut next = self.settings.clone();
        next.gsi.enabled = enabled;
        self.commit(next)
    }

    /// Creates or updates a rule and persists it.
    pub fn save_rule(&mut self, draft: RuleDraft) -> Result<String, String> {
        let mut next = self.settings.clone();
        let id = next.save_rule(draft)?;
        self.commit(next)?;
        Ok(id)
    }

    /// Deletes a rule and persists the change.
    pub fn delete_rule(&mut self, id: &str) -> Result<(), String> {
        let mut next = self.settings.clone();
        next.delete_rule(id)?;
        self.commit(next)
    }

    /// Forwards active-device facts to the runtime.
    pub fn set_device_state(&self, state: DeviceState) {
        if let Some(runtime) = &self.runtime {
            let _ = runtime.control.send(RuntimeMessage::Device(state));
        }
    }

    /// Tells the automation runtime the system resumed from suspend so it
    /// resends live lighting and re-applies profile rules on the repaired session.
    pub fn notify_resume(&self) {
        if let Some(runtime) = &self.runtime {
            let _ = runtime.control.send(RuntimeMessage::Resume);
        }
    }

    /// Stops background automation and joins its threads.
    pub fn stop(&mut self) {
        if self.runtime.is_some() {
            self.stop_runtime();
        }
    }

    fn start_runtime(&mut self) {
        if self.runtime.is_some() {
            return;
        }
        let base_error = self.load_error.clone();
        match AutomationRuntime::spawn(
            self.settings.clone(),
            self.tx_cmd.clone(),
            Arc::clone(&self.shared),
            self.mailbox.clone(),
            base_error.clone(),
        ) {
            Ok(runtime) => {
                self.runtime = Some(runtime);
                self.replace_shared(AutomationSnapshot::from_settings(
                    &self.settings,
                    true,
                    base_error.as_deref(),
                ));
            }
            Err(err) => {
                let next = AutomationSnapshot::from_settings(&self.settings, false, Some(&err));
                self.replace_shared(next);
            }
        }
    }

    fn stop_runtime(&mut self) {
        if let Some(mut runtime) = self.runtime.take() {
            runtime.stop();
        }
        let next =
            AutomationSnapshot::from_settings(&self.settings, false, self.load_error.as_deref());
        self.replace_shared(next);
    }

    fn save_candidate(&self, candidate: &AutomationSettings) -> Result<(), String> {
        let Some(dir) = &self.config_dir else {
            return Err("Cannot locate the XDG config directory (HOME is unset)".to_string());
        };
        if self.load_error.is_some() {
            preserve_corrupt_config(dir)?;
        }
        candidate.save(dir)
    }

    fn commit(&mut self, mut next: AutomationSettings) -> Result<(), String> {
        self.save_candidate(&next)?;
        next.enabled = self.settings.enabled;
        self.settings = next;
        self.load_error = None;
        self.propagate();
        Ok(())
    }

    fn propagate(&mut self) {
        if let Some(runtime) = &self.runtime {
            let _ = runtime
                .control
                .send(RuntimeMessage::UpdateSettings(self.settings.clone()));
        } else {
            let next = AutomationSnapshot::from_settings(
                &self.settings,
                false,
                self.load_error.as_deref(),
            );
            self.replace_shared(next);
        }
    }

    fn replace_shared(&self, next: AutomationSnapshot) {
        if let Ok(mut guard) = self.shared.lock() {
            *guard = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lxhub-gui-automation-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn missing_config_loads_defaults() {
        let dir = temp_dir("missing");
        let settings = AutomationSettings::load(&dir).unwrap();
        assert_eq!(settings, AutomationSettings::default());
        assert_eq!(settings.gsi.port, DEFAULT_GSI_PORT);
        assert_eq!(settings.live_lighting, LiveLightingMode::Off);
        assert!(!settings.enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_round_trip_and_overwrite() {
        let dir = temp_dir("round-trip");
        let mut settings = AutomationSettings {
            enabled: true,
            live_lighting: LiveLightingMode::Wave,
            ..AutomationSettings::default()
        };
        settings.gsi.enabled = true;
        settings.gsi.port = 3100;
        settings
            .save_rule(RuleDraft {
                name: "CS2".into(),
                steam_app_id: Some(730),
                target: "profile".into(),
                profile_slot: Some(1),
                ..RuleDraft::default()
            })
            .unwrap();
        settings.save(&dir).unwrap();
        let loaded = AutomationSettings::load(&dir).unwrap();
        assert_eq!(loaded, settings);

        let mut updated = loaded;
        updated.live_lighting = LiveLightingMode::Dpi;
        updated.save(&dir).unwrap();
        let reloaded = AutomationSettings::load(&dir).unwrap();
        assert_eq!(reloaded.live_lighting, LiveLightingMode::Dpi);
        assert_eq!(reloaded.rules.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_config_reports_error_and_falls_back() {
        let dir = temp_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        fs::write(AutomationSettings::path_in(&dir), "{ not json").unwrap();
        assert!(AutomationSettings::load(&dir).is_err());
        let (settings, error) = load_or_default(Some(&dir));
        assert_eq!(settings, AutomationSettings::default());
        assert!(error.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_config_is_preserved_before_a_successful_save() {
        let dir = temp_dir("corrupt-backup");
        fs::create_dir_all(&dir).unwrap();
        let bad = b"{ not json";
        fs::write(AutomationSettings::path_in(&dir), bad).unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut manager = AutomationManager::new(Some(dir.clone()), tx);
        assert!(manager.load_error.is_some());

        manager
            .set_live_lighting_mode(LiveLightingMode::Wave)
            .unwrap();

        let backup = dir.join("automation.json.corrupt");
        assert_eq!(fs::read(&backup).unwrap(), bad);
        let saved = AutomationSettings::load(&dir).unwrap();
        assert_eq!(saved.live_lighting, LiveLightingMode::Wave);
        assert!(manager.load_error.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rule_crud_validates_and_preserves_order() {
        let mut settings = AutomationSettings::default();
        let first = settings
            .save_rule(RuleDraft {
                name: "Game".into(),
                process: Some("  cs2  ".into()),
                profile_slot: Some(2),
                ..RuleDraft::default()
            })
            .unwrap();
        assert_eq!(first, "rule-1");
        assert_eq!(settings.rules[0].matcher.process.as_deref(), Some("cs2"));
        assert!(settings.rules[0].enabled);

        let second = settings
            .save_rule(RuleDraft {
                id: first.clone(),
                name: "Renamed".into(),
                process: Some("cs2".into()),
                target: "lighting".into(),
                lighting_mode: Some(LiveLightingMode::Game),
                ..RuleDraft::default()
            })
            .unwrap();
        assert_eq!(second, first);
        assert_eq!(settings.rules.len(), 1);
        assert_eq!(settings.rules[0].name, "Renamed");
        assert_eq!(
            settings.rules[0].target,
            RuleTarget::Lighting {
                mode: LiveLightingMode::Game
            }
        );

        assert!(
            settings
                .save_rule(RuleDraft {
                    name: "Empty".into(),
                    ..RuleDraft::default()
                })
                .is_err()
        );
        assert!(
            settings
                .save_rule(RuleDraft {
                    id: "missing".into(),
                    process: Some("x".into()),
                    ..RuleDraft::default()
                })
                .is_err()
        );

        let third = settings
            .save_rule(RuleDraft {
                process: Some("dota2".into()),
                profile_slot: Some(0),
                enabled: false,
                ..RuleDraft::default()
            })
            .unwrap();
        assert_eq!(third, "rule-2");
        assert_eq!(settings.rules.len(), 2);
        settings.delete_rule(&first).unwrap();
        assert_eq!(settings.rules.len(), 1);
        assert_eq!(settings.rules[0].id, "rule-2");
        assert!(settings.delete_rule(&first).is_err());
    }

    #[test]
    fn rules_resolve_most_specific_and_tie_by_declaration() {
        let mut settings = AutomationSettings::default();
        settings
            .save_rule(RuleDraft {
                name: "title".into(),
                window_title: Some("Counter".into()),
                profile_slot: Some(1),
                ..RuleDraft::default()
            })
            .unwrap();
        settings
            .save_rule(RuleDraft {
                name: "process".into(),
                process: Some("cs2".into()),
                profile_slot: Some(2),
                ..RuleDraft::default()
            })
            .unwrap();
        settings
            .save_rule(RuleDraft {
                name: "process-dup".into(),
                process: Some("cs2".into()),
                profile_slot: Some(3),
                ..RuleDraft::default()
            })
            .unwrap();
        settings
            .save_rule(RuleDraft {
                name: "disabled".into(),
                steam_app_id: Some(730),
                enabled: false,
                ..RuleDraft::default()
            })
            .unwrap();

        let ctx = AppContext {
            process: Some("cs2"),
            window_title: Some("Counter-Strike 2"),
            steam_app_id: None,
        };
        let resolved = settings.resolve(&ctx).expect("rule matches");
        assert_eq!(resolved.name, "process");
        assert_eq!(resolved.target, RuleTarget::Profile { slot: 2 });
        assert!(settings.resolve(&AppContext::default()).is_none());
    }

    #[test]
    fn lighting_modes_map_to_daemon_effects() {
        assert_eq!(
            effect_for_mode(LiveLightingMode::Off, None),
            LiveEffect::Off
        );
        assert_eq!(
            effect_for_mode(LiveLightingMode::Screen, None),
            LiveEffect::ScreenSample
        );
        assert_eq!(
            effect_for_mode(LiveLightingMode::Audio, None),
            LiveEffect::AudioSample
        );
        assert_eq!(
            effect_for_mode(LiveLightingMode::Wave, None),
            LiveEffect::Wave {
                period_ms: WAVE_PERIOD_MS
            }
        );
        assert_eq!(
            effect_for_mode(LiveLightingMode::Dpi, None),
            LiveEffect::DpiColor
        );
        let alive = GsiSummary {
            player_health: Some(100),
            player_alive: Some(true),
            ..GsiSummary::default()
        };
        let dead = GsiSummary {
            player_health: Some(0),
            player_alive: Some(false),
            ..GsiSummary::default()
        };
        assert_eq!(
            effect_for_mode(LiveLightingMode::Game, Some(&alive)),
            LiveEffect::Static(RgbColor::new(34, 197, 94))
        );
        assert_eq!(
            effect_for_mode(LiveLightingMode::Game, Some(&dead)),
            LiveEffect::Static(RgbColor::new(239, 68, 68))
        );
        assert_eq!(
            effect_for_mode(LiveLightingMode::Game, None),
            LiveEffect::Static(RgbColor::new(34, 211, 238))
        );
    }

    #[test]
    fn lighting_mailbox_coalesces_to_latest_frame() {
        let mailbox = LightingMailbox::default();
        let first = LightingFrame::On(vec![RgbColor::new(1, 2, 3)]);
        let last = LightingFrame::Off;
        assert!(mailbox.publish(first));
        assert!(!mailbox.publish(last.clone()));
        assert_eq!(mailbox.take(), Some(last));
        assert_eq!(mailbox.take(), None);
    }

    #[test]
    fn disabled_manager_starts_no_runtime_and_stops_idempotently() {
        let dir = temp_dir("disabled");
        let (tx, _rx) = mpsc::channel();
        let mut manager = AutomationManager::new(Some(dir.clone()), tx);
        assert!(!manager.snapshot().running);
        assert!(!manager.snapshot().enabled);
        manager.stop();
        manager.stop();
        assert!(!manager.snapshot().running);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enabled_manager_starts_from_persisted_config_and_stops_cleanly() {
        let dir = temp_dir("enabled");
        let settings = AutomationSettings {
            enabled: true,
            ..AutomationSettings::default()
        };
        settings.save(&dir).unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut manager = AutomationManager::new(Some(dir.clone()), tx);
        assert!(manager.snapshot().enabled);
        assert!(manager.snapshot().running);
        manager.stop();
        assert!(!manager.snapshot().running);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enabling_and_disabling_round_trips_and_persists() {
        let dir = temp_dir("toggle");
        let (tx, _rx) = mpsc::channel();
        let mut manager = AutomationManager::new(Some(dir.clone()), tx);
        manager.set_enabled(true).unwrap();
        assert!(manager.snapshot().running);
        assert!(AutomationSettings::load(&dir).unwrap().enabled);
        manager
            .set_live_lighting_mode(LiveLightingMode::Wave)
            .unwrap();
        manager.set_gsi_enabled(true).unwrap();
        let saved = AutomationSettings::load(&dir).unwrap();
        assert_eq!(saved.live_lighting, LiveLightingMode::Wave);
        assert!(saved.gsi.enabled);
        manager.set_enabled(false).unwrap();
        assert!(!manager.snapshot().running);
        assert!(!AutomationSettings::load(&dir).unwrap().enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gsi_port_collision_degrades_without_stopping_runtime() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = temp_dir("gsi-collision");
        let settings = AutomationSettings {
            enabled: true,
            gsi: GsiConfig {
                enabled: true,
                bind: "127.0.0.1".into(),
                port,
            },
            ..AutomationSettings::default()
        };
        settings.save(&dir).unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut manager = AutomationManager::new(Some(dir.clone()), tx);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let snapshot = manager.snapshot();
            if snapshot.gsi.error.is_some() {
                assert!(snapshot.running);
                assert!(!snapshot.gsi.listening);
                manager.stop();
                let _ = fs::remove_dir_all(&dir);
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        manager.stop();
        let _ = fs::remove_dir_all(&dir);
        panic!("GSI bind failure was not reported");
    }

    #[test]
    fn resume_resets_lighting_and_profile_dedup_so_state_is_republished() {
        let settings = AutomationSettings {
            enabled: true,
            live_lighting: LiveLightingMode::Wave,
            ..AutomationSettings::default()
        };
        let (tx_cmd, _rx_cmd) = mpsc::channel();
        let shared = Arc::new(Mutex::new(AutomationSnapshot::from_settings(
            &settings, true, None,
        )));
        let mailbox = LightingMailbox::default();
        let (self_tx, _self_rx) = mpsc::channel();
        let mut worker = RuntimeWorker::new(
            settings,
            tx_cmd,
            shared,
            mailbox.clone(),
            self_tx,
            None,
        );
        worker.handle(RuntimeMessage::Device(DeviceState {
            connected: true,
            rgb_zones: 1,
            profile_slots: 1,
            current_dpi: 800,
        }));
        worker.tick(Instant::now());
        assert!(
            matches!(mailbox.take(), Some(LightingFrame::On(_))),
            "live lighting frame must be published for an active mode"
        );
        worker.last_published = Some(worker.last_published.clone().unwrap_or_default());
        worker.applied_profile_request = Some(("rule".into(), 0, true, 1));

        worker.handle(RuntimeMessage::Resume);
        assert!(worker.last_published.is_none());
        assert!(worker.last_mode.is_none());
        assert!(worker.applied_profile_request.is_none());

        worker.tick(Instant::now());
        assert!(
            matches!(mailbox.take(), Some(LightingFrame::On(_))),
            "resume must force live lighting to be re-applied after wake"
        );
    }
}

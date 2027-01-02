//! Owned, `Send` message types crossing the UI/worker boundary.
//!
//! Nothing in here borrows UI state or holds a Slint handle, so the worker
//! thread can build and publish them without ever touching the UI thread.

use lxhub_core::{
    ButtonAssignment, DeviceCapabilities, DpiLevel, KeyboardBinding, PollingRate, Profile,
    ZoneLightingSetting,
};
use lxhub_devices::{ButtonDef, ButtonSpotDef, Visual};

use crate::automation::{AutomationSnapshot, LiveLightingMode, RuleDraft};

/// Requests sent from the UI thread to the HID++ worker thread.
#[derive(Debug, Clone)]
pub enum Command {
    /// Rescan `/dev/hidraw*` and (re)populate the device switcher.
    RefreshDevices,
    /// Open the given hidraw node (or `receiver:<path>:<slot>` selector) as the
    /// active device. `device_index` is the HID++ device index (`0xFF` for
    /// direct devices, `1..=6` for receiver slots). `epoch` identifies the
    /// selection so a stale queued request can be skipped and in-flight I/O
    /// for an older device can be cancelled promptly.
    SelectDevice {
        path: String,
        device_index: u8,
        epoch: u64,
    },
    /// Apply a live sensor DPI value.
    SetDpi(u16),
    /// Switch the active onboard DPI stage (0-based).
    SetActiveStage(u8),
    /// Persist a new value for one onboard DPI stage.
    EditStageDpi { stage: u8, dpi: u16 },
    /// Append one DPI level to the active profile (bounded by the onboard format).
    AddDpiLevel,
    /// Remove the DPI level at `index` from the active profile.
    RemoveDpiLevel { index: u8 },
    /// Restore the factory-style DPI ladder for the active profile.
    ResetDpiLevels,
    /// Apply a live polling rate.
    SetRate(PollingRate),
    /// Rebind one physical button using an action token (layer 0 = primary, 1 = G-Shift).
    AssignAction {
        button: u8,
        layer: u8,
        token: String,
    },
    /// Rebind one physical button to a keyboard shortcut (layer 0 = primary, 1 = G-Shift).
    AssignKeybind {
        button: u8,
        layer: u8,
        binding: KeyboardBinding,
    },
    /// Remove a software macro binding and restore the hardware action.
    UnassignMacro { button: u8, layer: u8 },
    /// Make an onboard profile slot active.
    ActivateProfile(u8),
    /// Create a profile in the first free onboard slot and activate it.
    CreateProfile(String),
    /// Disable the profile in `slot` (at least one profile always stays active).
    DeleteProfile { slot: u8 },
    /// Copy one enabled onboard profile into another enabled slot.
    CopyProfile { source: u8, target: u8 },
    /// Export one onboard profile as a native portability JSON file.
    ExportProfile { slot: u8, path: String },
    /// Import a single-profile file into an enabled onboard slot.
    ImportProfile { slot: u8, path: String },
    /// Initialize an empty, disabled, or unreadable slot with factory defaults.
    InitProfile { slot: u8 },
    /// Restore factory-style defaults into every onboard profile slot.
    RestoreDefaultProfiles,
    /// Read every onboard profile from the device.
    RefreshProfiles,
    /// Write a JSON backup of every onboard profile to the given path.
    Backup(String),
    /// Restore profiles from a JSON backup at the given path.
    Restore(String),
    /// Push a lighting effect to one RGB zone (kind: 0 off, 1 static, 2 breathing, 3 cycle, 4 wave).
    /// `rgb` is the unscaled colour; `brightness` (0..=100) is folded in by the backend.
    ApplyLighting {
        zone: u8,
        kind: u8,
        rgb: (u8, u8, u8),
        brightness: u8,
        period_ms: u16,
    },
    /// Set the SmartShift wheel mode (0 adaptive, 1 free-spin, 2 ratchet) and threshold (0..=50).
    SetSmartShift { mode: u8, threshold: u8 },
    /// Set the HiRes wheel mode (high-resolution scrolling and/or inverted direction).
    SetWheelMode { hi_res: bool, inverted: bool },
    /// Enable or disable the equalizer (disabling tears down the virtual sink).
    SetEqEnabled(bool),
    /// Set one equalizer band (0-based index, gain in dB, clamped by the core model).
    SetEqBand { band: u8, gain_db: i8 },
    /// Configure equalizer preamp attenuation (auto headroom or manual gain in dB).
    SetEqPreamp { preamp_db: f32, auto_preamp: bool },
    /// Apply a built-in equalizer preset by name (flat, fps, bass, voice).
    ApplyEqPreset(String),
    /// Save the current curve as a custom equalizer profile (overwrites a same-named custom).
    SaveEqProfile { name: String, bands: Vec<i8> },
    /// Rename and/or update the bands of an existing custom equalizer profile.
    UpdateEqProfile {
        id: String,
        name: String,
        bands: Vec<i8>,
    },
    /// Delete a custom equalizer profile (built-in presets are rejected).
    DeleteEqProfile { id: String },
    /// Apply an equalizer profile (built-in or custom) by id.
    ApplyEqProfile { id: String },
    /// Reset an equalizer profile (built-in: factory curve; custom: flat).
    ResetEqProfile { id: String },
    /// Remove all custom equalizer profiles and restore factory presets.
    RestoreDefaultEqProfiles,
    /// Set the headset sidetone (mic monitoring) level, 0..=100.
    SetSidetone(u8),
    /// Set the microphone gain as a percentage, 0..=100.
    SetMicGain(u8),
    /// Mute or unmute the microphone.
    SetMicMute(bool),
    /// Set playback volume as a percentage, 0..=100.
    SetOutputVolume(u8),
    /// Mute or unmute playback output.
    SetOutputMute(bool),
    /// Enable or disable virtual surround when supported.
    SetSurround(bool),
    /// Rediscover matching PipeWire sinks and sources.
    RefreshAudioNodes,
    /// Select an explicit matching PipeWire node (`sink` or `source`).
    SelectAudioNode { kind: String, node_name: String },
    /// Rewrite and reload the PipeWire EQ filter-chain graph.
    ReloadEqGraph,
    /// Set the headset inactivity auto-sleep timer in minutes (0 = never).
    SetAutoSleep(u8),
    /// Re-probe audio state (battery / mixer) for the active device.
    RefreshAudio,
    /// Enable or disable keyboard Game Mode (blocks Windows/Menu keys while gaming).
    SetGameMode(bool),
    /// Press or release one G-key (0-based index) as a software hotkey.
    SetGKey { key: u8, pressed: bool },
    /// Press or release one M-key (0-based index) as a mode key.
    SetMKey { key: u8, pressed: bool },
    /// Set one per-key RGB zone and commit the frame.
    SetPerKeyColor { zone: u8, r: u8, g: u8, b: u8 },
    /// Set keyboard backlight brightness, 0..=100.
    SetKeyboardBrightness(u8),
    /// Switch the 0x1982 backlight between automatic (`true`) and held manual
    /// (`false`) mode.
    SetKeyboardBacklightMode(bool),
    /// Toggle 0x1982 battery power saving for the backlight.
    SetKeyboardBacklightPowerSave(bool),
    /// Set the 0x1982 backlight fade-out duration in seconds (multiple of 5).
    SetKeyboardBacklightDuration(u16),
    /// Set hardware brightness (0..=100) through 0x8040 BrightnessControl.
    SetBrightness(u8),
    /// Publish the current automation status and rule list.
    GetAutomationState,
    /// Start or stop background automation.
    SetAutomationEnabled(bool),
    /// Publish the current rule list.
    ListRules,
    /// Create or update an automation rule.
    SaveRule(RuleDraft),
    /// Delete an automation rule by id.
    DeleteRule(String),
    /// Change the global live lighting mode.
    SetLiveLightingMode(LiveLightingMode),
    /// Enable or disable the Valve GSI listener.
    SetGsiEnabled(bool),
    /// Build a privacy-safe diagnostics report from the current session.
    BuildDiagnostics,
    /// Internal: the automation runtime published fresh status.
    AutomationStatusUpdated,
    /// Internal: a coalesced live lighting frame is ready to apply.
    AutomationFrameReady,
    /// Internal: a background asset cache update finished for `model_id`.
    AssetsReady { model_id: String, success: bool },
    /// Internal: the sound server reported an event; re-poll audio state soon.
    AudioEvents,
    /// Internal: activate an onboard profile slot selected by a rule.
    AutomationActivateProfile { slot: u8 },
    /// Internal: a macro was deleted; restore any button assignments that
    /// referenced it on the active profile to their previous action/default.
    RestoreDeletedMacroBindings {
        entries: Vec<crate::macro_bindings::MacroBindingEntry>,
    },
    /// Internal: the system resumed from suspend (logind `PrepareForSleep(false)`
    /// or a detected wall-clock gap); reopen the active session and restore state.
    SystemResumed,
    /// Internal: the udev hotplug monitor saw a HID/input device event; rescan
    /// after a short debounce (the 2 s polling loop remains the fallback).
    DevicesChanged,
    /// Stop the worker loop.
    Shutdown,
}

/// Notifications sent from the worker thread back to the UI thread.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // Event DTO variants are forwarded as-is; boxing would ripple through callers.
pub enum Event {
    /// Worker is busy with a device operation.
    Busy(bool),
    /// Discovered Logitech HID++ nodes for the device switcher.
    Devices(Vec<DeviceEntry>),
    /// Full device state snapshot; drives every capability-gated control.
    Snapshot(DeviceSnapshot),
    Disconnected,
    /// Onboard profiles read from the device, plus the active slot index.
    Profiles {
        profiles: Vec<Profile>,
        active: u8,
    },
    /// Privacy-safe diagnostics text.
    Diagnostics(String),
    /// Background automation status and saved rules.
    Automation(AutomationSnapshot),
    /// A short user-facing status / error message.
    Toast {
        message: String,
        error: bool,
    },
}

/// One discovered device node shown in the switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    /// Unique device selector: the hidraw path for direct devices, or
    /// `receiver:<hidraw-path>:<slot>` for a receiver slot.
    pub path: String,
    /// HID++ device index (`0xFF` direct, `1..=6` receiver slot).
    pub device_index: u8,
    /// Human-readable device name for the switcher card.
    pub name: String,
    pub short: String,
    pub label: String,
    pub accessible: bool,
    pub supported: bool,
    /// Device category (`mouse`, `headset`, `microphone`, `keyboard`, `device`).
    pub category: String,
    /// Front-view thumbnail URL from the visual asset pack, when available.
    pub photo_url: Option<String>,
}

/// A complete snapshot of the currently open device.
///
/// Every field is owned so the snapshot can be cloned cheaply and moved across
/// threads. Capability flags come from hardware probes (with the model
/// descriptor filling in static details), never guessed.
#[derive(Debug, Clone)]
pub struct DeviceSnapshot {
    pub path: String,
    pub device_name: String,
    pub model_id: String,
    pub model_name: String,
    pub connection: String,
    pub firmware: String,
    pub capabilities: DeviceCapabilities,
    pub current_dpi: u16,
    pub current_rate: PollingRate,
    pub active_stage: u8,
    pub active_profile_slot: u8,
    pub active_profile_name: String,
    pub battery: Option<lxhub_core::BatteryReading>,
    pub battery_text: String,
    pub dpi_stages: Vec<DpiLevel>,
    pub buttons: Vec<ButtonAssignment>,
    /// Bindings for the G-Shift layer of the active profile.
    pub gshift_buttons: Vec<ButtonAssignment>,
    /// Product photo URL declared by the model's `[visual]` block, if any.
    pub photo_url: Option<String>,
    /// Per-model hotspot coordinates relative to the bundled photo.
    pub spots: Vec<ButtonSpotDef>,
    /// Complete visual asset metadata (status, zones, credit) for the model.
    pub visual: Option<Visual>,
    /// Physical button labels declared by the descriptor.
    pub button_defs: Vec<ButtonDef>,
    /// SmartShift mode (0 adaptive, 1 free-spin, 2 ratchet) when supported.
    pub smartshift_mode: u8,
    /// SmartShift threshold (0..=50, higher = ratchet engages sooner).
    pub smartshift_threshold: u8,
    /// Whether the device advertises HiResWheel (0x2121).
    pub has_hi_res_wheel: bool,
    /// Whether the device exposes AdjustableDpi (0x2201); probed live.
    pub has_dpi: bool,
    /// Whether the device exposes Adjustable/Extended Report Rate (0x8060/0x8061); probed live.
    pub has_report_rate: bool,
    /// Whether the device exposes OnboardProfiles (0x8100); probed live.
    pub has_onboard_profiles: bool,
    /// Whether empty slots can be auto-initialized from factory defaults.
    pub supports_profile_auto_init: bool,
    /// Whether high-resolution scrolling is enabled on the HiRes wheel.
    pub wheel_hi_res: bool,
    /// Whether the HiRes wheel scroll direction is inverted.
    pub wheel_inverted: bool,
    /// Whether the live PipeWire equalizer graph is loaded and routed.
    pub eq_active: bool,
    /// Whether the equalizer feature is enabled by the user.
    pub eq_enabled: bool,
    /// Equalizer band gains in dB (empty when the device has no equalizer).
    pub eq_gains: Vec<i8>,
    /// Effective equalizer preamp gain in dB applied ahead of the biquad chain.
    pub eq_preamp_db: f32,
    /// Whether automatic headroom attenuation (auto-preamp) is enabled.
    pub eq_auto_preamp: bool,
    /// Equalizer profiles: read-only factory presets plus user custom profiles.
    pub eq_profiles: Vec<lxhub_audio::EqProfile>,
    /// Id of the active equalizer profile (empty when the device has no equalizer).
    pub eq_active_profile_id: String,
    /// Current sidetone (mic monitoring) level, 0..=100.
    pub sidetone: u8,
    /// Current microphone gain percentage, 0..=100.
    pub mic_gain: u8,
    /// Whether the microphone is currently muted.
    pub mic_muted: bool,
    /// Playback volume percentage, 0..=100.
    pub output_volume: u8,
    /// Whether playback output is muted.
    pub output_muted: bool,
    /// Whether virtual surround is enabled.
    pub surround_enabled: bool,
    /// Matching PipeWire playback sinks for this device.
    pub audio_sinks: Vec<lxhub_audio::AudioNode>,
    /// Matching PipeWire capture sources for this device.
    pub audio_sources: Vec<lxhub_audio::AudioNode>,
    /// Selected playback sink node name, empty when unresolved.
    pub selected_sink: String,
    /// Selected capture source node name, empty when unresolved.
    pub selected_source: String,
    /// Last PipeWire node discovery error, empty when healthy.
    pub node_error: String,
    /// Last EQ config write or graph load error, empty when healthy.
    pub eq_error: String,
    /// Inactivity auto-sleep timer in minutes (0 = never).
    pub auto_sleep_minutes: u8,
    /// Whether keyboard Game Mode is currently enabled.
    pub game_mode: bool,
    /// Per-G-key pressed states, length-matched to the advertised G-key count.
    pub g_key_states: Vec<bool>,
    /// Live M-key count from feature 0x8020; 0 hides the M-key surface.
    pub m_key_count: u8,
    /// Per-M-key pressed states, length-matched to `m_key_count`.
    pub m_key_states: Vec<bool>,
    /// Current keyboard backlight brightness, 0..=100.
    pub keyboard_brightness: u8,
    /// Full 0x1982 backlight state (mode, options, timers, capabilities).
    pub keyboard_backlight: Option<KeyboardBacklightState>,
    /// Current hardware brightness percentage from 0x8040 (0 when absent).
    pub hardware_brightness: u8,
    /// Reprog controls (0x1b04) advertised by the device.
    pub reprog_controls: Vec<ReprogControlSummary>,
    /// Per-zone RGB lighting state restored from the saved configuration and
    /// each zone's advertised effect kinds.
    pub lighting: Vec<LightingZoneState>,
    /// Per-key zone IDs reported by feature 0x8081 presence pages. Legacy
    /// 0x8080-only keyboards expose the single whole-keyboard zone `0`.
    pub per_key_zones: Vec<u8>,
    /// Saved per-key colours (zone ID plus RGB) for this device.
    pub per_key_colors: Vec<PerKeyColorState>,
}

/// Saved colour of one per-key zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerKeyColorState {
    pub zone: u8,
    pub color: lxhub_core::RgbColor,
}

/// Mutable keyboard backlight state read from HID++ Backlight2 (0x1982).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardBacklightState {
    pub enabled: bool,
    /// Raw `BacklightControlMode` byte (0 none, 1 automatic, 2 temporary
    /// manual, 3 permanent manual).
    pub mode: u8,
    /// Raw status byte from `getBacklightInfo`.
    pub status: u8,
    pub nb_levels: u8,
    pub level: u8,
    pub power_save: bool,
    pub supports_automatic: bool,
    pub supports_level: bool,
    pub supports_power_save: bool,
    pub supports_duration: bool,
    /// Hands-out fade-out in seconds (0 when not supported or unset).
    pub duration_seconds: u16,
}

/// Saved RGB state of one zone plus the effects the hardware advertises.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightingZoneState {
    pub setting: ZoneLightingSetting,
    /// UI effect kinds (0 off, 1 static, 2 breathing, 3 cycle, 4 wave) the
    /// device reports for this zone.
    pub supported_effects: Vec<u8>,
}

/// One 0x1b04 control row and its reporting state, for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReprogControlSummary {
    pub cid: u16,
    pub task_id: u16,
    pub flags: u16,
    pub position: u8,
    pub group: u8,
    pub group_mask: u8,
    pub diverted: bool,
    pub persistently_diverted: bool,
    pub raw_xy: bool,
    pub force_raw_xy: bool,
    pub remap: Option<u16>,
    pub analytics_key_events: bool,
    pub raw_wheel: bool,
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            path: String::new(),
            device_name: "No device connected".into(),
            model_id: String::new(),
            model_name: String::new(),
            connection: String::new(),
            firmware: String::new(),
            capabilities: DeviceCapabilities::default(),
            current_dpi: 800,
            current_rate: PollingRate::Hz1000,
            active_stage: 0,
            active_profile_slot: 0,
            active_profile_name: String::new(),
            battery: None,
            battery_text: String::new(),
            dpi_stages: Vec::new(),
            buttons: Vec::new(),
            gshift_buttons: Vec::new(),
            photo_url: None,
            spots: Vec::new(),
            visual: None,
            button_defs: Vec::new(),
            smartshift_mode: 0,
            smartshift_threshold: 0,
            has_hi_res_wheel: false,
            has_dpi: false,
            has_report_rate: false,
            has_onboard_profiles: false,
            supports_profile_auto_init: false,
            wheel_hi_res: false,
            wheel_inverted: false,
            eq_active: false,
            eq_enabled: true,
            eq_gains: Vec::new(),
            eq_preamp_db: 0.0,
            eq_auto_preamp: true,
            eq_profiles: Vec::new(),
            eq_active_profile_id: String::new(),
            sidetone: 0,
            mic_gain: 100,
            mic_muted: false,
            output_volume: 100,
            output_muted: false,
            surround_enabled: false,
            audio_sinks: Vec::new(),
            audio_sources: Vec::new(),
            selected_sink: String::new(),
            selected_source: String::new(),
            node_error: String::new(),
            eq_error: String::new(),
            auto_sleep_minutes: 0,
            game_mode: false,
            g_key_states: Vec::new(),
            m_key_count: 0,
            m_key_states: Vec::new(),
            keyboard_brightness: 0,
            keyboard_backlight: None,
            hardware_brightness: 0,
            reprog_controls: Vec::new(),
            lighting: Vec::new(),
            per_key_zones: Vec::new(),
            per_key_colors: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_snapshot_disconnects_cleanly() {
        let snap = DeviceSnapshot::default();
        assert_eq!(snap.device_name, "No device connected");
        assert_eq!(snap.current_rate, PollingRate::Hz1000);
        assert!(!snap.capabilities.supports_rgb());
        assert!(snap.buttons.is_empty());
        assert!(snap.eq_gains.is_empty());
        assert!(snap.eq_profiles.is_empty());
        assert!(snap.eq_active_profile_id.is_empty());
        assert_eq!(snap.mic_gain, 100);
        assert!(!snap.mic_muted);
        assert!(!snap.game_mode);
        assert!(snap.g_key_states.is_empty());
        assert_eq!(snap.m_key_count, 0);
        assert!(snap.m_key_states.is_empty());
        assert_eq!(snap.keyboard_brightness, 0);
        assert!(snap.keyboard_backlight.is_none());
        assert_eq!(snap.hardware_brightness, 0);
        assert!(snap.lighting.is_empty());
    }

    #[test]
    fn command_and_event_are_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Command>();
        assert_send::<Event>();
        assert_send::<DeviceSnapshot>();
    }
}

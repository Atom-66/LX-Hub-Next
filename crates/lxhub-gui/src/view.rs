//! Frontend-facing view types and the `Event -> UiEvent` mapping.
//!
//! These plain `Serialize` DTOs are what cross the Tauri boundary to the WebView.
//! Nothing here performs I/O or holds device handles; it is a pure projection of
//! the owned worker [`Event`]s into camelCase JSON the React app understands.

use serde::Serialize;

use lxhub_core::{ButtonAssignment, Profile, ProfileSummary, eq_band_labels};
use lxhub_devices::ButtonSpotDef;

use crate::actions::{action_label, assignable_actions, button_spots};
use crate::automation::{AutomationRule, AutomationSnapshot, RuleTarget};
use crate::macro_service::{MacroEvent, MacroState};
use crate::macros::MacroStep;
use crate::messages::{DeviceEntry, DeviceSnapshot, Event};

/// One discovered device node shown in the top-bar switcher.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub label: String,
    pub name: String,
    pub short: String,
    pub path: String,
    pub device_index: u8,
    pub accessible: bool,
    pub supported: bool,
    pub category: String,
    pub photo_url: Option<String>,
}

/// One onboard DPI stage on the sensitivity ruler.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DpiStageView {
    pub index: usize,
    pub dpi: u16,
    pub active: bool,
    pub is_default: bool,
    pub is_sniper: bool,
}

/// One selectable polling-rate pill.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RateView {
    pub hz: u16,
    pub selected: bool,
}

/// Structured keyboard shortcut attached to a physical button, so the UI can
/// show and highlight the exact key without decoding the human label.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardBindingView {
    pub key: lxhub_core::Key,
    pub modifiers: lxhub_core::KeyModifiers,
}

/// One physical button in the assignments list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonView {
    pub button: u8,
    pub label: String,
    pub action: String,
    /// Macro id when this button is bound to a software macro.
    pub macro_id: Option<String>,
    /// Keyboard shortcut when the button is bound to a key press.
    pub keyboard: Option<KeyboardBindingView>,
}

/// One button hotspot on the mouse stage, positioned as a percentage of the
/// rendered product photo (or the vector fallback) rather than absolute pixels.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotView {
    pub button: u8,
    pub x: f32,
    pub y: f32,
    pub side: String,
    pub label: String,
    /// Physical button outline as `[x%, y%]` vertices; empty means badge-only.
    pub polygon: Vec<[f32; 2]>,
    /// Explicit `[x%, y%]` badge position (negative `x` anchors side thumbs in the gutter).
    pub badge: Option<[f32; 2]>,
}

/// One assignable action option offered by the picker.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOptionView {
    pub token: String,
    pub label: String,
    /// Group heading the picker files this option under.
    pub category: String,
}

/// One onboard profile card.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    pub index: u8,
    pub name: String,
    pub summary: String,
    pub dpi: u16,
    pub active_dpi: u8,
    pub dpi_levels: Vec<u16>,
    pub rate: String,
    pub active: bool,
}

/// One selectable equalizer profile (factory preset or user custom profile).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioProfileView {
    #[serde(flatten)]
    pub summary: ProfileSummary,
    /// Stored per-band gains, length-matched to the device's band count.
    pub bands: Vec<i8>,
}

/// One matching PipeWire sink or source shown in the routing picker.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioNodeView {
    pub name: String,
    pub description: String,
    pub label: String,
}

/// Audio controls projected from the device descriptor and live audio state.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioView {
    /// Whether a live PipeWire equalizer graph is loaded and routed.
    pub eq_active: bool,
    /// Whether the equalizer is enabled by the user.
    pub eq_enabled: bool,
    /// Whether an equalizer curve is available.
    pub has_eq: bool,
    /// Number of equalizer bands (0 when `has_eq` is false).
    pub eq_bands: u8,
    /// Current per-band gains in dB, always length-matched to `eq_bands`.
    pub eq_gains: Vec<i8>,
    /// Effective equalizer preamp gain in dB applied ahead of the biquad chain.
    pub eq_preamp_db: f32,
    /// Whether automatic headroom attenuation (auto-preamp) is enabled.
    pub eq_auto_preamp: bool,
    /// Human-readable centre-frequency labels for each band.
    pub eq_labels: Vec<String>,
    /// Available equalizer profiles: read-only factory presets plus custom profiles.
    pub profiles: Vec<AudioProfileView>,
    /// Id of the active equalizer profile (empty when no equalizer is present).
    pub active_profile_id: String,
    pub has_sidetone: bool,
    pub has_mic_gain: bool,
    pub has_mic_mute: bool,
    pub has_auto_sleep: bool,
    pub has_surround: bool,
    pub sidetone: u8,
    pub mic_gain: u8,
    pub mic_muted: bool,
    pub output_volume: u8,
    pub output_muted: bool,
    pub surround_enabled: bool,
    pub sinks: Vec<AudioNodeView>,
    pub sources: Vec<AudioNodeView>,
    pub selected_sink: String,
    pub selected_source: String,
    pub node_error: String,
    pub eq_error: String,
    pub auto_sleep_minutes: u8,
}

/// A single RGB zone mask overlay mapped onto the device photo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualZoneView {
    pub zone: u8,
    pub name: String,
    pub mask: String,
    pub kind: String,
}

/// Attribution and license of a bundled device photograph.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualCreditView {
    pub source: String,
    pub author: String,
    pub license: String,
    pub license_url: String,
    pub source_url: String,
    pub retrieved: String,
    pub modifications: String,
}

/// Visual asset pack metadata rendered by the GUI for every device category.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualView {
    /// `verified`, `partial` or `needs_asset`.
    pub status: String,
    pub photo_url: Option<String>,
    pub photo_width: u32,
    pub photo_height: u32,
    pub view: String,
    pub credit: Option<VisualCreditView>,
    pub zones_source: Option<String>,
    pub zones: Vec<VisualZoneView>,
    /// Optional second render (side/thumb view) and its hotspots.
    pub side_photo_url: Option<String>,
    pub side_width: u32,
    pub side_height: u32,
    pub side_spots: Vec<SpotView>,
    pub reason: Option<String>,
}

fn visual_view(
    visual: Option<&lxhub_devices::Visual>,
    button_defs: &[lxhub_devices::ButtonDef],
) -> VisualView {
    match visual {
        Some(visual) => VisualView {
            status: match visual.status {
                lxhub_devices::VisualStatus::Verified => "verified".into(),
                lxhub_devices::VisualStatus::Partial => "partial".into(),
                lxhub_devices::VisualStatus::NeedsAsset => "needs_asset".into(),
            },
            photo_url: visual.photo_url.clone(),
            photo_width: visual.photo_width,
            photo_height: visual.photo_height,
            view: visual.view.clone(),
            credit: visual.credit.as_ref().map(|credit| VisualCreditView {
                source: credit.source.clone(),
                author: credit.author.clone(),
                license: credit.license.clone(),
                license_url: credit.license_url.clone(),
                source_url: credit.source_url.clone(),
                retrieved: credit.retrieved.clone(),
                modifications: credit.modifications.clone(),
            }),
            zones_source: visual.zones_source.clone(),
            zones: visual
                .zones
                .iter()
                .map(|zone| VisualZoneView {
                    zone: zone.zone,
                    name: zone.name.clone(),
                    mask: zone.mask.clone(),
                    kind: match zone.kind {
                        lxhub_devices::VisualZoneKind::Rgb => "rgb".into(),
                        lxhub_devices::VisualZoneKind::Indicator => "indicator".into(),
                    },
                })
                .collect(),
            side_photo_url: visual.side_photo_url.clone(),
            side_width: visual.side_width,
            side_height: visual.side_height,
            side_spots: visual
                .side_spots
                .iter()
                .map(|spot| SpotView {
                    button: spot.button,
                    x: spot.x,
                    y: spot.y,
                    side: spot.side.as_str().to_string(),
                    label: canonical_button_label(spot.button, &spot.label, button_defs),
                    polygon: spot.polygon.clone(),
                    badge: spot.badge,
                })
                .collect(),
            reason: visual.reason.clone(),
        },
        None => VisualView {
            status: "needs_asset".into(),
            photo_url: None,
            photo_width: 0,
            photo_height: 0,
            view: "top".into(),
            credit: None,
            zones_source: None,
            zones: Vec::new(),
            side_photo_url: None,
            side_width: 0,
            side_height: 0,
            side_spots: Vec::new(),
            reason: None,
        },
    }
}

/// Keyboard controls projected from descriptor capabilities and live keyboard state.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardView {
    /// Whether the board exposes per-key RGB lighting.
    pub has_per_key_rgb: bool,
    /// Whether Game Mode (feature 0x4522) is available.
    pub has_game_mode: bool,
    /// Whether Game Mode is currently enabled.
    pub game_mode: bool,
    /// Number of dedicated G-keys; 0 hides the G-keys surface.
    pub g_key_count: u8,
    /// Per-G-key pressed states, always length-matched to `g_key_count`.
    pub g_key_states: Vec<bool>,
    /// Live M-key count from feature 0x8020; 0 hides the M-key surface.
    pub m_key_count: u8,
    /// Per-M-key pressed states, always length-matched to `m_key_count`.
    pub m_key_states: Vec<bool>,
    /// Physical layout family (`full` or `tkl`).
    pub layout: String,
    /// Current backlight brightness, 0..=100.
    pub brightness: u8,
    /// Whether the keyboard exposes software-adjustable backlight brightness.
    pub has_backlight: bool,
    /// Whether the 0x1982 backlight system is currently enabled.
    pub backlight_enabled: bool,
    /// Backlight control mode (0 none, 1 automatic, 2 temporary manual, 3 permanent manual).
    pub backlight_mode: u8,
    /// Raw 0x1982 status byte.
    pub backlight_status: u8,
    /// Current manual level index (`0..backlight_levels`).
    pub backlight_level: u8,
    /// Number of selectable levels reported by the keyboard.
    pub backlight_levels: u8,
    /// Whether battery power saving is enabled on the backlight.
    pub backlight_power_save: bool,
    /// Whether the keyboard supports automatic (ambient light) mode.
    pub backlight_supports_auto: bool,
    /// Whether the keyboard supports a software-selected manual level.
    pub backlight_supports_level: bool,
    /// Whether the keyboard supports battery power saving.
    pub backlight_supports_power_save: bool,
    /// Whether the keyboard supports fade-out timers.
    pub backlight_supports_duration: bool,
    /// Current fade-out timer in seconds (0 when unsupported or unset).
    pub backlight_duration_seconds: u16,
    /// Present per-key zone IDs reported by the device (0 = legacy whole
    /// keyboard fallback).
    pub per_key_zones: Vec<u8>,
    /// Saved per-key colours, indexed by zone.
    pub per_key_colors: Vec<PerKeyColorView>,
}

/// Saved colour of one per-key zone.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerKeyColorView {
    pub zone: u8,
    pub color: lxhub_core::RgbColor,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryView {
    pub percent: Option<u8>,
    pub status: lxhub_core::BatteryStatus,
    pub is_charging: bool,
}

/// Per-zone RGB setting and the effects the hardware advertises for it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightingZoneView {
    /// UI effect kind: 0 off, 1 static, 2 breathing, 3 cycle, 4 wave.
    pub effect: u8,
    pub color: lxhub_core::RgbColor,
    /// Brightness percentage 0..=100 applied to the colour.
    pub brightness: u8,
    /// Animation period in milliseconds.
    pub period: u16,
    /// Effect kinds this zone advertises (0..=4).
    pub supported_effects: Vec<u8>,
}

/// A complete snapshot driving every capability-gated control.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotView {
    pub connected: bool,
    pub path: String,
    pub device_name: String,
    pub model_id: String,
    pub model_name: String,
    pub connection: String,
    pub firmware: String,
    /// Product category (`mouse`, `headset`, `microphone`, `keyboard`).
    pub category: String,
    pub has_battery: bool,
    pub battery: Option<BatteryView>,
    pub battery_text: String,
    pub has_rgb: bool,
    pub rgb_zones: u8,
    /// True when the device exposes HID++ BrightnessControl (0x8040).
    pub has_brightness_control: bool,
    /// Current hardware brightness percentage from 0x8040 (0 when absent).
    pub hardware_brightness: u8,
    pub has_gshift: bool,
    pub has_smartshift: bool,
    pub has_hi_res_wheel: bool,
    pub has_onboard_profiles: bool,
    pub supports_profile_auto_init: bool,
    pub has_dpi: bool,
    pub has_report_rate: bool,
    /// Maximum DPI stages the onboard profile format can store.
    pub max_dpi_stages: u8,
    /// Maximum number of onboard profiles the device advertises.
    pub max_profiles: u8,
    pub smartshift_mode: u8,
    pub smartshift_threshold: u8,
    pub wheel_hi_res: bool,
    pub wheel_inverted: bool,
    pub button_count: u8,
    pub dpi_min: u16,
    pub dpi_max: u16,
    pub dpi_step: u16,
    pub current_dpi: u16,
    pub current_rate: u16,
    pub active_stage: u8,
    pub active_profile_slot: u8,
    pub active_profile_name: String,
    pub led_zones: u8,
    pub lighting: Vec<LightingZoneView>,
    pub dpi_stages: Vec<DpiStageView>,
    pub rates: Vec<RateView>,
    pub buttons: Vec<ButtonView>,
    pub gshift_buttons: Vec<ButtonView>,
    pub spots: Vec<SpotView>,
    pub photo_url: Option<String>,
    /// Complete visual asset pack metadata (photo, RGB masks, credit).
    pub visual: VisualView,
    pub actions: Vec<ActionOptionView>,
    pub audio: AudioView,
    pub keyboard: KeyboardView,
}

/// Static brand / capability metadata fetched once on startup.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapView {
    pub app_name: String,
    pub app_version: String,
    pub app_id: String,
    pub maintainer: String,
    pub site_url: String,
    pub repo_url: String,
    pub license: String,
    pub actions: Vec<ActionOptionView>,
}

impl BootstrapView {
    /// Builds the one-time bootstrap payload from core constants and the picker table.
    pub fn new() -> Self {
        Self {
            app_name: lxhub_core::APP_NAME.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            app_id: lxhub_core::APP_ID.into(),
            maintainer: lxhub_core::MAINTAINER.into(),
            site_url: lxhub_core::SITE_URL.into(),
            repo_url: lxhub_core::REPO_URL.into(),
            license: "GPL-3.0-or-later".into(),
            actions: assignable_actions().iter().map(action_option).collect(),
        }
    }
}

impl Default for BootstrapView {
    fn default() -> Self {
        Self::new()
    }
}

/// Autostart / system-tray capability report shown on the Settings page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartView {
    /// Whether "Start LX-Hub at login" is currently enabled.
    pub enabled: bool,
    /// Whether autostart can be toggled on this platform.
    pub supported: bool,
    /// Whether the system tray icon was created for this run.
    pub tray_available: bool,
}

/// One automation rule projected with flat trigger fields for the form.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRuleView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub process: Option<String>,
    pub window_title: Option<String>,
    pub steam_app_id: Option<u32>,
    /// `profile` or `lighting`.
    pub target: String,
    pub profile_slot: Option<u8>,
    pub lighting_mode: Option<String>,
}

/// Valve GSI listener state shown on the Automation page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsiStatusView {
    pub enabled: bool,
    pub listening: bool,
    pub bind: String,
    pub port: u16,
    pub last_game: Option<String>,
    pub error: Option<String>,
}

/// Complete automation state delivered to the frontend.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationView {
    pub enabled: bool,
    pub running: bool,
    pub rules: Vec<AutomationRuleView>,
    pub live_lighting: String,
    pub effective_lighting: String,
    pub active_rule_id: Option<String>,
    pub active_rule_name: Option<String>,
    pub active_game: Option<String>,
    pub gsi: GsiStatusView,
    pub context_available: bool,
    pub context_source: Option<String>,
    pub context_error: Option<String>,
    pub sampler_active: bool,
    pub sampler_available: bool,
    pub sampler_error: Option<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

/// The event envelope pushed to the WebView over the `lxhub://event` channel.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)] // Wire DTO variants stay unboxed to preserve the existing JSON shape and callers.
pub enum UiEvent {
    Busy {
        busy: bool,
    },
    Devices {
        devices: Vec<DeviceView>,
    },
    Snapshot(SnapshotView),
    Disconnected,
    Profiles {
        profiles: Vec<ProfileView>,
        active: u8,
    },
    Diagnostics {
        text: String,
        lines: usize,
    },
    Automation(AutomationView),
    Macros {
        state: MacroState,
    },
    MacroCapture {
        steps: Vec<MacroStep>,
        skipped: u32,
    },
    ButtonSpy {
        button: Option<u8>,
        code: u16,
        pressed: bool,
    },
    Toast {
        message: String,
        error: bool,
    },
}

/// Projects a macro-subsystem event into the shared frontend event envelope.
pub fn from_macro_event(event: MacroEvent) -> UiEvent {
    match event {
        MacroEvent::State(state) => UiEvent::Macros { state },
        MacroEvent::Capture { steps, skipped } => UiEvent::MacroCapture { steps, skipped },
        MacroEvent::ButtonSpy {
            button,
            code,
            pressed,
        } => UiEvent::ButtonSpy {
            button,
            code,
            pressed,
        },
        MacroEvent::Toast { message, error } => UiEvent::Toast { message, error },
    }
}

/// Projects one worker [`Event`] into its serializable frontend counterpart.
pub fn from_event(event: Event) -> UiEvent {
    match event {
        Event::Busy(busy) => UiEvent::Busy { busy },
        Event::Devices(entries) => UiEvent::Devices {
            devices: entries.into_iter().map(device_view).collect(),
        },
        Event::Profiles { profiles, active } => UiEvent::Profiles {
            profiles: profiles
                .iter()
                .map(|profile| profile_view(profile, active))
                .collect(),
            active,
        },
        Event::Diagnostics(text) => {
            let lines = text.lines().count();
            UiEvent::Diagnostics { text, lines }
        }
        Event::Automation(snapshot) => UiEvent::Automation(automation_view(&snapshot)),
        Event::Toast { message, error } => UiEvent::Toast { message, error },
        Event::Disconnected => UiEvent::Disconnected,
        Event::Snapshot(snapshot) => UiEvent::Snapshot(snapshot_view(&snapshot)),
    }
}

fn automation_rule_view(rule: &AutomationRule) -> AutomationRuleView {
    let (target, profile_slot, lighting_mode) = match &rule.target {
        RuleTarget::Profile { slot } => ("profile".to_string(), Some(*slot), None),
        RuleTarget::Lighting { mode } => (
            "lighting".to_string(),
            None,
            Some(mode.as_str().to_string()),
        ),
    };
    AutomationRuleView {
        id: rule.id.clone(),
        name: rule.name.clone(),
        enabled: rule.enabled,
        process: rule.matcher.process.clone(),
        window_title: rule.matcher.window_title.clone(),
        steam_app_id: rule.matcher.steam_app_id,
        target,
        profile_slot,
        lighting_mode,
    }
}

fn automation_view(snapshot: &AutomationSnapshot) -> AutomationView {
    AutomationView {
        enabled: snapshot.enabled,
        running: snapshot.running,
        rules: snapshot.rules.iter().map(automation_rule_view).collect(),
        live_lighting: snapshot.live_lighting.as_str().to_string(),
        effective_lighting: snapshot.effective_lighting.as_str().to_string(),
        active_rule_id: snapshot.active_rule_id.clone(),
        active_rule_name: snapshot.active_rule_name.clone(),
        active_game: snapshot.active_game.clone(),
        gsi: GsiStatusView {
            enabled: snapshot.gsi.enabled,
            listening: snapshot.gsi.listening,
            bind: snapshot.gsi.bind.clone(),
            port: snapshot.gsi.port,
            last_game: snapshot.gsi.last_game.clone(),
            error: snapshot.gsi.error.clone(),
        },
        context_available: snapshot.context_available,
        context_source: snapshot.context_source.clone(),
        context_error: snapshot.context_error.clone(),
        sampler_active: snapshot.sampler_active,
        sampler_available: snapshot.sampler_available,
        sampler_error: snapshot.sampler_error.clone(),
        warnings: snapshot.warnings.clone(),
        error: snapshot.error.clone(),
    }
}

fn device_view(entry: DeviceEntry) -> DeviceView {
    DeviceView {
        label: entry.label,
        name: entry.name,
        short: entry.short,
        path: entry.path,
        device_index: entry.device_index,
        accessible: entry.accessible,
        supported: entry.supported,
        category: entry.category,
        photo_url: entry.photo_url,
    }
}

fn action_option(option: &crate::actions::ActionOption) -> ActionOptionView {
    ActionOptionView {
        token: option.token.into(),
        label: option.label.into(),
        category: option.category.into(),
    }
}

/// Descriptor physical button labels are the source of truth; runtime G HUB
/// marker metadata can only fill in a label when the descriptor has none.
fn canonical_button_label(button: u8, fallback: &str, defs: &[lxhub_devices::ButtonDef]) -> String {
    defs.iter()
        .find(|def| def.button == button)
        .map(|def| def.label.clone())
        .unwrap_or_else(|| {
            if fallback.trim().is_empty() {
                format!("Physical button {button}")
            } else {
                fallback.to_string()
            }
        })
}

/// Projects one binding table into per-physical-button rows for the picker.
fn button_views(
    assignments: &[ButtonAssignment],
    spots: &[SpotView],
    button_count: u8,
    button_defs: &[lxhub_devices::ButtonDef],
) -> Vec<ButtonView> {
    (1..=button_count)
        .map(|button| {
            let assignment = assignments
                .iter()
                .find(|assignment| assignment.button == button);
            let action = assignment
                .map(|assignment| action_label(&assignment.action))
                .unwrap_or_else(|| "Unassigned".to_string());
            let macro_id = assignment.and_then(|assignment| match &assignment.action {
                lxhub_core::ButtonAction::Macro(id) => Some(id.clone()),
                _ => None,
            });
            let keyboard = assignment.and_then(|assignment| match &assignment.action {
                lxhub_core::ButtonAction::Keyboard(binding) => Some(KeyboardBindingView {
                    key: binding.key,
                    modifiers: binding.modifiers,
                }),
                _ => None,
            });
            let spot_label = spots
                .iter()
                .find(|spot| spot.button == button)
                .map(|spot| spot.label.as_str());
            let label = canonical_button_label(button, spot_label.unwrap_or(""), button_defs);
            ButtonView {
                button,
                label,
                action,
                macro_id,
                keyboard,
            }
        })
        .collect()
}

fn snapshot_view(snapshot: &DeviceSnapshot) -> SnapshotView {
    let caps = &snapshot.capabilities;
    let profile_name = if snapshot.active_profile_name.trim().is_empty() {
        format!("Profile {}", snapshot.active_profile_slot + 1)
    } else {
        snapshot.active_profile_name.clone()
    };

    let default_stage = snapshot
        .dpi_stages
        .iter()
        .position(|level| level.is_default)
        .unwrap_or(usize::from(snapshot.active_stage));
    let dpi_stages = snapshot
        .dpi_stages
        .iter()
        .enumerate()
        .map(|(index, level)| DpiStageView {
            index,
            dpi: level.x,
            active: index == usize::from(snapshot.active_stage),
            is_default: index == default_stage,
            is_sniper: level.is_sniper,
        })
        .collect();

    let rates = caps
        .polling_rates
        .iter()
        .map(|rate| RateView {
            hz: rate.as_hz(),
            selected: *rate == snapshot.current_rate,
        })
        .collect();

    let has_photo = snapshot
        .visual
        .as_ref()
        .is_some_and(|visual| visual.has_photo());
    let mut spots = visual_spots(
        &snapshot.spots,
        &snapshot.button_defs,
        caps.button_count,
        caps.has_gshift,
        has_photo,
    );
    for spot in &mut spots {
        spot.label = canonical_button_label(spot.button, &spot.label, &snapshot.button_defs);
    }

    let mut visual = visual_view(snapshot.visual.as_ref(), &snapshot.button_defs);
    for spot in &mut visual.side_spots {
        spot.label = canonical_button_label(spot.button, &spot.label, &snapshot.button_defs);
    }
    let buttons = button_views(
        &snapshot.buttons,
        &spots,
        caps.button_count,
        &snapshot.button_defs,
    );
    let gshift_buttons = button_views(
        &snapshot.gshift_buttons,
        &spots,
        caps.button_count,
        &snapshot.button_defs,
    );

    let actions = assignable_actions()
        .iter()
        .filter(|option| option.token != "gshift" || caps.has_gshift)
        .map(action_option)
        .collect();

    let audio = audio_view(snapshot);
    let keyboard = keyboard_view(snapshot);

    SnapshotView {
        connected: true,
        path: snapshot.path.clone(),
        device_name: snapshot.device_name.clone(),
        model_id: snapshot.model_id.clone(),
        model_name: snapshot.model_name.clone(),
        connection: snapshot.connection.clone(),
        firmware: snapshot.firmware.clone(),
        category: caps.category.as_str().to_string(),
        has_battery: caps.supports_battery(),
        battery: snapshot.battery.map(|b| BatteryView {
            percent: b.percent,
            status: b.status,
            is_charging: b.is_charging(),
        }),
        battery_text: snapshot.battery_text.clone(),
        has_rgb: caps.supports_rgb(),
        rgb_zones: caps.rgb_zones,
        has_brightness_control: caps.has_brightness_control,
        hardware_brightness: snapshot.hardware_brightness.min(100),
        has_gshift: caps.has_gshift,
        has_smartshift: caps.has_smartshift,
        has_hi_res_wheel: snapshot.has_hi_res_wheel,
        has_onboard_profiles: snapshot.has_onboard_profiles,
        supports_profile_auto_init: snapshot.supports_profile_auto_init,
        has_dpi: snapshot.has_dpi,
        has_report_rate: snapshot.has_report_rate,
        max_dpi_stages: lxhub_hidpp::profiles::levels::MAX_DPI_LEVELS as u8,
        max_profiles: caps.onboard_profiles,
        smartshift_mode: snapshot.smartshift_mode,
        smartshift_threshold: snapshot.smartshift_threshold,
        wheel_hi_res: snapshot.wheel_hi_res,
        wheel_inverted: snapshot.wheel_inverted,
        button_count: caps.button_count,
        dpi_min: caps.dpi.min,
        dpi_max: caps.dpi.max,
        dpi_step: caps.dpi.step.max(1),
        current_dpi: snapshot.current_dpi,
        current_rate: snapshot.current_rate.as_hz(),
        active_stage: snapshot.active_stage,
        active_profile_slot: snapshot.active_profile_slot,
        active_profile_name: profile_name,
        led_zones: caps.rgb_zones,
        lighting: lighting_view(snapshot, caps.rgb_zones),
        dpi_stages,
        rates,
        buttons,
        gshift_buttons,
        spots,
        photo_url: snapshot.photo_url.clone(),
        visual,
        actions,
        audio,
        keyboard,
    }
}

/// Projects saved per-zone lighting state for the UI, defaulting missing zones
/// to a static cyan zone with every effect enabled.
fn lighting_view(snapshot: &DeviceSnapshot, zones: u8) -> Vec<LightingZoneView> {
    (0..zones)
        .map(|index| match snapshot.lighting.get(usize::from(index)) {
            Some(state) => {
                let setting = state.setting.clamped();
                LightingZoneView {
                    effect: setting.effect,
                    color: setting.color,
                    brightness: setting.brightness,
                    period: setting.period_ms,
                    supported_effects: state.supported_effects.clone(),
                }
            }
            None => {
                let setting = lxhub_core::ZoneLightingSetting::default_static();
                LightingZoneView {
                    effect: setting.effect,
                    color: setting.color,
                    brightness: setting.brightness,
                    period: setting.period_ms,
                    supported_effects: vec![0, 1, 2, 3, 4],
                }
            }
        })
        .collect()
}

/// Projects audio capabilities and live audio state into length-matched bands.
fn audio_view(snapshot: &DeviceSnapshot) -> AudioView {
    let caps = snapshot.capabilities.audio().copied().unwrap_or_default();
    let bands = if caps.supports_eq() { caps.eq_bands } else { 0 };
    let mut eq_gains = snapshot.eq_gains.clone();
    eq_gains.resize(usize::from(bands), 0);
    let eq_labels = eq_labels(bands);
    let profiles = eq_profile_views(snapshot, bands);
    let active_profile_id = if caps.supports_eq() {
        snapshot.eq_active_profile_id.clone()
    } else {
        String::new()
    };
    AudioView {
        eq_active: snapshot.eq_active,
        eq_enabled: snapshot.eq_enabled,
        has_eq: caps.supports_eq(),
        eq_bands: bands,
        eq_gains,
        eq_preamp_db: snapshot.eq_preamp_db,
        eq_auto_preamp: snapshot.eq_auto_preamp,
        eq_labels,
        profiles,
        active_profile_id,
        has_sidetone: caps.has_sidetone,
        has_mic_gain: caps.has_mic_gain,
        has_mic_mute: caps.has_mic_mute,
        has_auto_sleep: caps.has_auto_sleep,
        has_surround: caps.has_surround,
        sidetone: snapshot.sidetone,
        mic_gain: snapshot.mic_gain,
        mic_muted: snapshot.mic_muted,
        output_volume: snapshot.output_volume,
        output_muted: snapshot.output_muted,
        surround_enabled: snapshot.surround_enabled,
        sinks: snapshot.audio_sinks.iter().map(audio_node_view).collect(),
        sources: snapshot.audio_sources.iter().map(audio_node_view).collect(),
        selected_sink: snapshot.selected_sink.clone(),
        selected_source: snapshot.selected_source.clone(),
        node_error: snapshot.node_error.clone(),
        eq_error: snapshot.eq_error.clone(),
        auto_sleep_minutes: snapshot.auto_sleep_minutes,
    }
}

fn audio_node_view(node: &lxhub_audio::AudioNode) -> AudioNodeView {
    AudioNodeView {
        name: node.name.clone(),
        description: node.description.clone(),
        label: node.label(),
    }
}

/// Projects stored EQ profiles through the shared `ProfileSummary` contract.
fn eq_profile_views(snapshot: &DeviceSnapshot, bands: u8) -> Vec<AudioProfileView> {
    if bands == 0 {
        return Vec::new();
    }
    let active_id = snapshot.eq_active_profile_id.as_str();
    snapshot
        .eq_profiles
        .iter()
        .map(|profile| {
            let gains = (0..usize::from(bands))
                .map(|index| {
                    lxhub_core::clamp_eq_db(profile.bands.get(index).copied().unwrap_or(0))
                })
                .collect();
            AudioProfileView {
                summary: ProfileSummary {
                    id: profile.id.clone(),
                    name: profile.name.clone(),
                    is_builtin: profile.is_builtin,
                    is_active: profile.id == active_id,
                },
                bands: gains,
            }
        })
        .collect()
}

/// Projects keyboard capabilities and live state into length-matched G-key states.
fn keyboard_view(snapshot: &DeviceSnapshot) -> KeyboardView {
    let caps = snapshot
        .capabilities
        .keyboard()
        .copied()
        .unwrap_or_default();
    let g_key_count = if caps.supports_g_keys() {
        caps.g_key_count
    } else {
        0
    };
    let mut g_key_states = snapshot.g_key_states.clone();
    g_key_states.resize(usize::from(g_key_count), false);
    let m_key_count = snapshot.m_key_count;
    let mut m_key_states = snapshot.m_key_states.clone();
    m_key_states.resize(usize::from(m_key_count), false);
    let backlight = snapshot.keyboard_backlight;
    KeyboardView {
        has_per_key_rgb: caps.has_per_key_rgb,
        has_game_mode: caps.supports_game_mode(),
        game_mode: snapshot.game_mode,
        g_key_count,
        g_key_states,
        m_key_count,
        m_key_states,
        layout: caps.layout.as_str().to_string(),
        brightness: snapshot.keyboard_brightness.min(100),
        has_backlight: caps.has_backlight,
        backlight_enabled: backlight.is_some_and(|state| state.enabled),
        backlight_mode: backlight.map(|state| state.mode).unwrap_or(0),
        backlight_status: backlight.map(|state| state.status).unwrap_or(0),
        backlight_level: backlight.map(|state| state.level).unwrap_or(0),
        backlight_levels: backlight.map(|state| state.nb_levels).unwrap_or(0),
        backlight_power_save: backlight.is_some_and(|state| state.power_save),
        backlight_supports_auto: backlight.is_some_and(|state| state.supports_automatic),
        backlight_supports_level: backlight.is_some_and(|state| state.supports_level),
        backlight_supports_power_save: backlight.is_some_and(|state| state.supports_power_save),
        backlight_supports_duration: backlight.is_some_and(|state| state.supports_duration),
        backlight_duration_seconds: backlight.map(|state| state.duration_seconds).unwrap_or(0),
        per_key_zones: snapshot.per_key_zones.clone(),
        per_key_colors: snapshot
            .per_key_colors
            .iter()
            .map(|entry| PerKeyColorView {
                zone: entry.zone,
                color: entry.color,
            })
            .collect(),
    }
}

/// Formats band frequency labels (`"80 Hz"`, `"1 kHz"`, ...) for the UI.
fn eq_labels(bands: u8) -> Vec<String> {
    eq_band_labels(bands)
        .into_iter()
        .map(|label| match label.strip_suffix('k') {
            Some(kilo) => format!("{kilo} kHz"),
            None => format!("{label} Hz"),
        })
        .collect()
}

/// Projects declared `[visual]` spots, falling back to the generic layout when
/// a model has none.
fn visual_spots(
    spots: &[ButtonSpotDef],
    button_defs: &[lxhub_devices::ButtonDef],
    button_count: u8,
    has_gshift: bool,
    has_photo: bool,
) -> Vec<SpotView> {
    if spots.is_empty() && has_photo {
        // A real render with no verified hotspots must never receive guessed
        // generic hotspots: show the photo alone until markers are mapped.
        return Vec::new();
    }
    if spots.is_empty() {
        let mut generic = generic_spots(button_count, has_gshift);
        for spot in &mut generic {
            if let Some(def) = button_defs.iter().find(|def| def.button == spot.button) {
                spot.label = def.label.clone();
                spot.side = def.side.as_str().to_string();
            }
        }
        return generic;
    }
    spots
        .iter()
        .map(|spot| SpotView {
            button: spot.button,
            x: spot.x,
            y: spot.y,
            side: spot.side.as_str().to_string(),
            label: spot.label.clone(),
            polygon: spot.polygon.clone(),
            badge: spot.badge,
        })
        .collect()
}

/// Re-centres the generic viewbox hotspots into photo-percentage coordinates.
fn generic_spots(button_count: u8, has_gshift: bool) -> Vec<SpotView> {
    button_spots(button_count, has_gshift)
        .into_iter()
        .map(|spot| {
            let x = (spot.x + spot.w / 2.0) / 300.0 * 100.0;
            let y = (spot.y + spot.h / 2.0) / 420.0 * 100.0;
            let side = if x < 50.0 { "left" } else { "right" };
            SpotView {
                button: spot.button,
                x,
                y,
                side: side.to_string(),
                label: spot.label,
                polygon: Vec::new(),
                badge: None,
            }
        })
        .collect()
}

fn profile_view(profile: &Profile, active: u8) -> ProfileView {
    let active_dpi = profile.active_dpi_level().map(|level| level.x).unwrap_or(0);
    let name = if profile.name.trim().is_empty() {
        format!("Profile {}", profile.index + 1)
    } else {
        profile.name.clone()
    };
    let summary = format!(
        "{active_dpi} DPI · {} stage(s) · {} binding(s)",
        profile.dpi_levels.len(),
        profile.buttons.len()
    );
    ProfileView {
        index: profile.index,
        name,
        summary,
        dpi: active_dpi,
        active_dpi: profile.active_dpi,
        dpi_levels: profile.dpi_levels.iter().map(|level| level.x).collect(),
        rate: format!("{} Hz", profile.polling_rate.as_hz()),
        active: profile.index == active,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{ButtonAction, ButtonAssignment, DeviceCapabilities, DpiLevel, PollingRate};

    fn test_snapshot() -> DeviceSnapshot {
        let capabilities = DeviceCapabilities {
            rgb_zones: 2,
            has_battery: true,
            button_count: 6,
            has_gshift: true,
            ..DeviceCapabilities::default()
        };
        DeviceSnapshot {
            path: "/dev/hidraw3".into(),
            device_name: "G502".into(),
            model_id: "g502".into(),
            model_name: "G502 HERO".into(),
            connection: "wired".into(),
            firmware: "1.0".into(),
            capabilities,
            current_dpi: 1600,
            current_rate: PollingRate::Hz1000,
            active_stage: 1,
            active_profile_slot: 0,
            active_profile_name: "Default".into(),
            battery_text: "80%".into(),
            dpi_stages: vec![DpiLevel::uniform(400), DpiLevel::uniform(1600)],
            buttons: vec![ButtonAssignment::new(6, ButtonAction::GShift)],
            gshift_buttons: vec![ButtonAssignment::new(
                6,
                ButtonAction::Mouse(lxhub_core::MouseAction::ProfileCycleUp),
            )],
            photo_url: None,
            spots: Vec::new(),
            smartshift_mode: 0,
            smartshift_threshold: 0,
            has_hi_res_wheel: false,
            has_dpi: true,
            has_report_rate: true,
            has_onboard_profiles: true,
            wheel_hi_res: false,
            wheel_inverted: false,
            ..DeviceSnapshot::default()
        }
    }

    #[test]
    fn snapshot_view_projects_capabilities_and_layout() {
        let view = snapshot_view(&test_snapshot());
        assert!(view.connected);
        assert!(view.has_rgb);
        assert_eq!(view.rgb_zones, 2);
        assert_eq!(view.led_zones, 2);
        assert!(view.has_battery);
        assert!(view.has_gshift);
        assert!(view.has_dpi);
        assert!(view.has_report_rate);
        assert!(view.has_onboard_profiles);
        assert_eq!(view.dpi_stages.len(), 2);
        assert!(view.dpi_stages[1].active);
        assert_eq!(view.buttons.len(), 6);
        assert_eq!(view.spots.len(), 6);
        // The G-Shift layer is projected in parallel and stays independent of the primary layer.
        assert_eq!(view.gshift_buttons.len(), 6);
        assert_eq!(view.buttons[5].action, "G-Shift");
        assert_eq!(view.gshift_buttons[5].action, "Next Profile");
        // "gshift" is offered only because has_gshift is true.
        assert!(view.actions.iter().any(|option| option.token == "gshift"));
        // Every offered action carries a category for picker grouping.
        assert!(
            view.actions
                .iter()
                .all(|option| !option.category.is_empty())
        );
    }

    #[test]
    fn snapshot_view_exposes_dpi_and_profile_limits() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.onboard_profiles = 5;
        let view = snapshot_view(&snapshot);
        assert_eq!(view.max_dpi_stages, 5);
        assert_eq!(view.max_profiles, 5);

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["maxDpiStages"], 5);
        assert_eq!(json["maxProfiles"], 5);
    }

    #[test]
    fn snapshot_view_projects_default_and_sniper_flags() {
        let mut snapshot = test_snapshot();
        snapshot.dpi_stages = vec![
            DpiLevel::uniform(400).with_default(),
            DpiLevel::uniform(1600).with_sniper(),
            DpiLevel::uniform(3200),
        ];
        let view = snapshot_view(&snapshot);
        assert!(view.dpi_stages[0].is_default);
        assert!(!view.dpi_stages[0].is_sniper);
        assert!(!view.dpi_stages[1].is_default);
        assert!(view.dpi_stages[1].is_sniper);
        assert!(!view.dpi_stages[2].is_default);
        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["dpiStages"][0]["isDefault"], true);
        assert_eq!(json["dpiStages"][1]["isSniper"], true);
    }

    #[test]
    fn snapshot_view_falls_back_to_active_stage_when_default_marker_is_missing() {
        let snapshot = test_snapshot();
        let view = snapshot_view(&snapshot);
        assert!(!view.dpi_stages[0].is_default);
        assert!(view.dpi_stages[1].is_default);
        assert!(view.dpi_stages.iter().all(|stage| !stage.is_sniper));
    }

    #[test]
    fn snapshot_view_projects_visual_photo_and_spots() {
        let mut snapshot = test_snapshot();
        snapshot.photo_url = Some("https://example.test/mouse.png".into());
        snapshot.spots = vec![ButtonSpotDef {
            button: 1,
            label: "G1".into(),
            x: 31.0,
            y: 15.0,
            side: lxhub_devices::SpotSide::Left,
            polygon: vec![[17.0, 5.0], [48.0, 4.0], [49.0, 34.0], [16.0, 36.0]],
            badge: Some([31.0, 15.0]),
        }];
        let view = snapshot_view(&snapshot);
        assert_eq!(
            view.photo_url.as_deref(),
            Some("https://example.test/mouse.png")
        );
        assert_eq!(view.spots.len(), 1);
        assert_eq!(view.spots[0].button, 1);
        assert_eq!(view.spots[0].side, "left");
        assert_eq!(view.spots[0].label, "G1");
        assert_eq!(view.spots[0].polygon.len(), 4);
        assert_eq!(view.spots[0].polygon[0], [17.0, 5.0]);
        assert_eq!(view.spots[0].badge, Some([31.0, 15.0]));
        // Declared spot labels flow into the button list; others keep a neutral fallback.
        assert_eq!(view.buttons[0].label, "G1");
        assert_eq!(view.buttons[1].label, "Physical button 2");

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["photoUrl"], "https://example.test/mouse.png");
        assert_eq!(json["spots"][0]["side"], "left");
        assert_eq!(json["spots"][0]["polygon"][0][0], 17.0);
        assert_eq!(json["spots"][0]["badge"][0], 31.0);
    }

    #[test]
    fn descriptor_physical_labels_override_generic_metadata_labels() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.button_count = 11;
        snapshot.button_defs = vec![
            lxhub_devices::ButtonDef {
                button: 1,
                label: "Left Click".into(),
                side: lxhub_devices::SpotSide::Left,
            },
            lxhub_devices::ButtonDef {
                button: 6,
                label: "Forward".into(),
                side: lxhub_devices::SpotSide::Left,
            },
            lxhub_devices::ButtonDef {
                button: 10,
                label: "DPI Up".into(),
                side: lxhub_devices::SpotSide::Left,
            },
        ];
        snapshot.spots = vec![ButtonSpotDef {
            button: 6,
            label: "Button 6".into(),
            x: 10.0,
            y: 20.0,
            side: lxhub_devices::SpotSide::Left,
            polygon: Vec::new(),
            badge: None,
        }];
        snapshot.buttons = vec![
            ButtonAssignment::new(
                6,
                ButtonAction::Keyboard(lxhub_core::KeyboardBinding::new(
                    lxhub_core::KeyModifiers::NONE,
                    lxhub_core::Key::Raw(0x57),
                )),
            ),
            ButtonAssignment::new(
                10,
                ButtonAction::Keyboard(lxhub_core::KeyboardBinding::new(
                    lxhub_core::KeyModifiers::NONE,
                    lxhub_core::Key::Raw(0x56),
                )),
            ),
        ];
        let view = snapshot_view(&snapshot);
        let button6 = view.buttons.iter().find(|b| b.button == 6).unwrap();
        assert_eq!(button6.label, "Forward");
        assert_eq!(button6.action, "Numpad +");
        let binding = button6.keyboard.as_ref().expect("keyboard binding view");
        assert_eq!(binding.key, lxhub_core::Key::Raw(0x57));
        assert_eq!(binding.modifiers, lxhub_core::KeyModifiers::NONE);
        let button10 = view.buttons.iter().find(|b| b.button == 10).unwrap();
        assert_eq!(button10.label, "DPI Up");
        assert_eq!(button10.action, "Numpad -");
        assert!(view.buttons.iter().all(|b| !b.action.contains("Raw(")));
        let spot = view.spots.iter().find(|s| s.button == 6).unwrap();
        assert_eq!(spot.label, "Forward");
    }

    #[test]
    fn generic_spots_carry_empty_polygon_and_no_badge() {
        let view = snapshot_view(&test_snapshot());
        assert!(view.spots.iter().all(|spot| spot.polygon.is_empty()));
        assert!(view.spots.iter().all(|spot| spot.badge.is_none()));
        let json = serde_json::to_value(from_event(Event::Snapshot(test_snapshot()))).unwrap();
        assert_eq!(json["spots"][0]["polygon"], serde_json::json!([]));
        assert!(json["spots"][0]["badge"].is_null());
    }

    #[test]
    fn snapshot_view_hides_gshift_when_unsupported() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.has_gshift = false;
        snapshot.capabilities.button_count = 5;
        let view = snapshot_view(&snapshot);
        assert!(!view.has_gshift);
        assert!(!view.actions.iter().any(|option| option.token == "gshift"));
    }

    #[test]
    fn snapshot_view_projects_smartshift_and_hires_wheel() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.has_smartshift = true;
        snapshot.has_hi_res_wheel = true;
        snapshot.smartshift_mode = 2;
        snapshot.smartshift_threshold = 30;
        snapshot.wheel_hi_res = true;
        snapshot.wheel_inverted = true;
        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["hasSmartshift"], true);
        assert_eq!(json["hasHiResWheel"], true);
        assert_eq!(json["smartshiftMode"], 2);
        assert_eq!(json["smartshiftThreshold"], 30);
        assert_eq!(json["wheelHiRes"], true);
        assert_eq!(json["wheelInverted"], true);
    }

    #[test]
    fn snapshot_view_hides_smartshift_when_unsupported() {
        let view = snapshot_view(&test_snapshot());
        assert!(!view.has_smartshift);
        assert!(!view.has_hi_res_wheel);
    }

    #[test]
    fn snapshot_view_projects_hires_wheel_without_smartshift() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.has_smartshift = false;
        snapshot.has_hi_res_wheel = true;
        snapshot.wheel_hi_res = true;
        snapshot.wheel_inverted = false;
        let view = snapshot_view(&snapshot);
        assert!(!view.has_smartshift);
        assert!(view.has_hi_res_wheel);
        assert!(view.wheel_hi_res);
        assert!(!view.wheel_inverted);

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["hasSmartshift"], false);
        assert_eq!(json["hasHiResWheel"], true);
        assert_eq!(json["wheelHiRes"], true);
    }

    #[test]
    fn snapshot_view_hides_all_unsupported_mouse_capabilities() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.has_smartshift = false;
        snapshot.has_hi_res_wheel = false;
        snapshot.capabilities.rgb_zones = 0;
        snapshot.capabilities.has_battery = false;
        snapshot.has_dpi = false;
        snapshot.has_report_rate = false;
        snapshot.has_onboard_profiles = false;
        snapshot.wheel_hi_res = false;
        snapshot.wheel_inverted = false;
        let view = snapshot_view(&snapshot);
        assert!(!view.has_smartshift);
        assert!(!view.has_hi_res_wheel);
        assert!(!view.has_rgb);
        assert!(!view.has_battery);
        assert!(!view.has_dpi);
        assert!(!view.has_report_rate);
        assert!(!view.has_onboard_profiles);
        assert_eq!(view.rgb_zones, 0);
        assert_eq!(view.led_zones, 0);

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        for key in [
            "hasSmartshift",
            "hasHiResWheel",
            "hasRgb",
            "hasBattery",
            "hasDpi",
            "hasReportRate",
            "hasOnboardProfiles",
        ] {
            assert_eq!(json[key], false, "{key} should be false");
        }
        assert_eq!(json["rgbZones"], 0);
        assert_eq!(json["ledZones"], 0);
    }

    #[test]
    fn events_serialize_with_camel_case_type_tag() {
        let busy = serde_json::to_value(from_event(Event::Busy(true))).unwrap();
        assert_eq!(busy["type"], "busy");
        assert_eq!(busy["busy"], true);

        let toast = serde_json::to_value(from_event(Event::Toast {
            message: "Saved".into(),
            error: false,
        }))
        .unwrap();
        assert_eq!(toast["type"], "toast");
        assert_eq!(toast["message"], "Saved");

        let snapshot = serde_json::to_value(from_event(Event::Snapshot(test_snapshot()))).unwrap();
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["hasRgb"], true);
        assert_eq!(snapshot["currentDpi"], 1600);
        assert_eq!(snapshot["gshiftButtons"][5]["action"], "Next Profile");
        assert!(
            !snapshot["actions"][0]["category"]
                .as_str()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn macro_events_keep_camel_case_steps_and_step_kinds() {
        use crate::macro_service::{MacroInputStatus, MacroState, MacroUinputStatus};
        use crate::macros::{MacroDefinition, MacroMode};
        use lxhub_core::{Key, KeyModifiers, KeyboardBinding};

        let state = MacroState {
            macros: vec![MacroDefinition {
                id: "m1".into(),
                name: "Type".into(),
                mode: MacroMode::Once,
                steps: vec![MacroStep::Key {
                    binding: KeyboardBinding::new(KeyModifiers::NONE, Key::A),
                    delay_ms: 25,
                }],
                sequence: None,
            }],
            issues: Default::default(),
            recording: false,
            spy_enabled: true,
            input: MacroInputStatus {
                available: true,
                devices: 1,
                denied: 0,
                permission_denied: false,
                message: None,
            },
            uinput: MacroUinputStatus {
                available: false,
                message: Some("denied".into()),
            },
            trigger: crate::macro_service::MacroTriggerStatus {
                ready: false,
                grab_active: false,
                bound_triggers: 0,
                message: None,
            },
            error: None,
            library_locked: false,
        };
        let json = serde_json::to_value(from_macro_event(MacroEvent::State(state))).unwrap();
        assert_eq!(json["type"], "macros");
        assert_eq!(json["state"]["spyEnabled"], true);
        assert_eq!(json["state"]["uinput"]["available"], false);
        assert_eq!(json["state"]["macros"][0]["steps"][0]["kind"], "key");
        assert_eq!(json["state"]["macros"][0]["steps"][0]["delayMs"], 25);

        let spy = serde_json::to_value(from_macro_event(MacroEvent::ButtonSpy {
            button: Some(2),
            code: 0x111,
            pressed: true,
        }))
        .unwrap();
        assert_eq!(spy["type"], "buttonSpy");
        assert_eq!(spy["button"], 2);
        assert_eq!(spy["pressed"], true);
    }

    #[test]
    fn bootstrap_exposes_brand_and_actions() {
        let bootstrap = BootstrapView::new();
        assert_eq!(bootstrap.app_id, "pl.atomicmc.lxhub");
        assert_eq!(bootstrap.license, "GPL-3.0-or-later");
        assert!(
            bootstrap
                .actions
                .iter()
                .any(|option| option.token == "mouse.left")
        );
    }

    #[test]
    fn profile_view_builds_summary() {
        let profile = Profile {
            index: 1,
            name: "FPS".into(),
            dpi_levels: vec![DpiLevel::uniform(400), DpiLevel::uniform(1600)],
            active_dpi: 1,
            polling_rate: PollingRate::Hz500,
            ..Profile::default()
        };
        let view = profile_view(&profile, 1);
        assert!(view.active);
        assert_eq!(view.dpi, 1600);
        assert_eq!(view.rate, "500 Hz");
        assert_eq!(view.dpi_levels, vec![400, 1600]);
    }

    #[test]
    fn snapshot_view_defaults_to_mouse_category_without_audio() {
        let view = snapshot_view(&test_snapshot());
        assert_eq!(view.category, "mouse");
        assert!(!view.audio.has_eq);
        assert_eq!(view.audio.eq_bands, 0);
        assert!(view.audio.eq_gains.is_empty());
        assert!(view.audio.eq_labels.is_empty());
    }

    #[test]
    fn snapshot_view_projects_headset_audio_controls() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.category = lxhub_core::DeviceCategory::Headset;
        snapshot.capabilities.audio = Some(lxhub_core::AudioCapabilities {
            has_eq: true,
            eq_bands: 5,
            has_sidetone: true,
            has_mic_gain: true,
            has_mic_mute: true,
            has_auto_sleep: true,
            has_surround: false,
        });
        snapshot.capabilities.has_battery = true;
        snapshot.eq_gains = vec![3, -2];
        snapshot.sidetone = 40;
        snapshot.mic_gain = 70;
        snapshot.mic_muted = true;
        snapshot.auto_sleep_minutes = 15;
        let view = snapshot_view(&snapshot);
        assert_eq!(view.category, "headset");
        assert!(view.audio.has_eq);
        assert_eq!(view.audio.eq_bands, 5);
        assert_eq!(view.audio.eq_gains, vec![3, -2, 0, 0, 0]);
        assert_eq!(
            view.audio.eq_labels,
            vec!["80 Hz", "240 Hz", "750 Hz", "2200 Hz", "6600 Hz"]
        );
        assert!(view.audio.has_sidetone);
        assert!(view.audio.has_mic_mute);
        assert!(view.audio.has_auto_sleep);
        assert!(!view.audio.has_surround);
        assert_eq!(view.audio.sidetone, 40);
        assert_eq!(view.audio.mic_gain, 70);
        assert!(view.audio.mic_muted);
        assert_eq!(view.audio.auto_sleep_minutes, 15);

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["category"], "headset");
        assert_eq!(json["audio"]["eqGains"][0], 3);
        assert_eq!(json["audio"]["micMuted"], true);
    }

    #[test]
    fn snapshot_view_projects_surround_and_audio_routing_state() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.category = lxhub_core::DeviceCategory::Headset;
        snapshot.capabilities.audio = Some(lxhub_core::AudioCapabilities {
            has_surround: true,
            ..lxhub_core::AudioCapabilities::default()
        });
        snapshot.surround_enabled = true;
        snapshot.output_volume = 64;
        snapshot.output_muted = true;
        snapshot.selected_sink = "sink0".into();
        snapshot.selected_source = "source0".into();
        snapshot.node_error = "no nodes".into();
        snapshot.eq_error = "load failed".into();
        snapshot.audio_sinks = lxhub_audio::pipewire::parse_nodes_json(
            r#"[{"name":"sink0","description":"G PRO X","properties":{}}]"#,
            lxhub_audio::AudioNodeKind::Sink,
        )
        .unwrap();
        snapshot.audio_sources = lxhub_audio::pipewire::parse_nodes_json(
            r#"[{"name":"source0","description":"G PRO X Mic","properties":{}}]"#,
            lxhub_audio::AudioNodeKind::Source,
        )
        .unwrap();

        let view = snapshot_view(&snapshot);
        assert!(view.audio.has_surround);
        assert!(view.audio.surround_enabled);
        assert_eq!(view.audio.output_volume, 64);
        assert!(view.audio.output_muted);
        assert_eq!(view.audio.selected_sink, "sink0");
        assert_eq!(view.audio.selected_source, "source0");
        assert_eq!(view.audio.sinks.len(), 1);
        assert_eq!(view.audio.sources.len(), 1);
        assert_eq!(view.audio.node_error, "no nodes");
        assert_eq!(view.audio.eq_error, "load failed");
    }

    #[test]
    fn snapshot_view_projects_eq_profiles_and_active_profile_id() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.category = lxhub_core::DeviceCategory::Headset;
        snapshot.capabilities.audio = Some(lxhub_core::AudioCapabilities {
            has_eq: true,
            eq_bands: 5,
            has_sidetone: false,
            has_mic_gain: false,
            has_mic_mute: false,
            has_auto_sleep: false,
            has_surround: false,
        });
        snapshot.eq_profiles = vec![
            lxhub_audio::EqProfile {
                id: "flat".into(),
                name: "Flat".into(),
                is_builtin: true,
                bands: vec![0, 0, 0, 0, 0],
                sidetone: None,
                mic_gain: None,
                auto_sleep: None,
            },
            lxhub_audio::EqProfile {
                id: "custom-mine".into(),
                name: "Mine".into(),
                is_builtin: false,
                bands: vec![4, 2],
                sidetone: Some(20),
                mic_gain: Some(80),
                auto_sleep: Some(10),
            },
        ];
        snapshot.eq_active_profile_id = "custom-mine".into();
        let view = snapshot_view(&snapshot);
        assert_eq!(view.audio.active_profile_id, "custom-mine");
        assert_eq!(view.audio.profiles.len(), 2);
        assert!(view.audio.profiles[0].summary.is_builtin);
        assert!(!view.audio.profiles[0].summary.is_active);
        assert!(!view.audio.profiles[1].summary.is_builtin);
        assert!(view.audio.profiles[1].summary.is_active);
        assert_eq!(view.audio.profiles[1].bands, vec![4, 2, 0, 0, 0]);

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["audio"]["activeProfileId"], "custom-mine");
        assert_eq!(json["audio"]["profiles"][0]["isBuiltin"], true);
        assert_eq!(json["audio"]["profiles"][1]["isActive"], true);
        assert_eq!(json["audio"]["profiles"][1]["id"], "custom-mine");
        assert_eq!(json["audio"]["profiles"][1]["bands"][0], 4);
    }

    #[test]
    fn snapshot_view_projects_keyboard_controls() {
        let mut snapshot = test_snapshot();
        snapshot.capabilities.category = lxhub_core::DeviceCategory::Keyboard;
        snapshot.capabilities.keyboard = Some(lxhub_core::KeyboardCapabilities {
            has_per_key_rgb: true,
            has_game_mode: true,
            g_key_count: 5,
            layout: lxhub_core::KeyboardLayout::Full,
            has_backlight: true,
        });
        snapshot.game_mode = true;
        snapshot.g_key_states = vec![true, false];
        snapshot.m_key_count = 3;
        snapshot.m_key_states = vec![false, true];
        snapshot.keyboard_brightness = 60;
        snapshot.keyboard_backlight = Some(crate::messages::KeyboardBacklightState {
            enabled: true,
            mode: 3,
            status: 5,
            nb_levels: 8,
            level: 5,
            power_save: true,
            supports_automatic: true,
            supports_level: true,
            supports_power_save: true,
            supports_duration: true,
            duration_seconds: 30,
        });
        snapshot.hardware_brightness = 75;
        snapshot.capabilities.has_brightness_control = true;
        snapshot.per_key_zones = vec![4, 12, 0];
        snapshot.per_key_colors = vec![crate::messages::PerKeyColorState {
            zone: 4,
            color: lxhub_core::RgbColor::new(1, 2, 3),
        }];
        let view = snapshot_view(&snapshot);
        assert_eq!(view.category, "keyboard");
        assert!(view.keyboard.has_per_key_rgb);
        assert_eq!(view.keyboard.per_key_zones, vec![4, 12, 0]);
        assert_eq!(view.keyboard.per_key_colors.len(), 1);
        assert_eq!(view.keyboard.per_key_colors[0].zone, 4);
        assert_eq!(view.keyboard.per_key_colors[0].color.r, 1);
        assert!(view.keyboard.has_game_mode);
        assert!(view.keyboard.game_mode);
        assert_eq!(view.keyboard.g_key_count, 5);
        assert_eq!(
            view.keyboard.g_key_states,
            vec![true, false, false, false, false]
        );
        assert_eq!(view.keyboard.m_key_count, 3);
        assert_eq!(view.keyboard.m_key_states, vec![false, true, false]);
        assert_eq!(view.keyboard.layout, "full");
        assert_eq!(view.keyboard.brightness, 60);
        assert!(view.keyboard.backlight_enabled);
        assert_eq!(view.keyboard.backlight_mode, 3);
        assert_eq!(view.keyboard.backlight_status, 5);
        assert_eq!(view.keyboard.backlight_level, 5);
        assert_eq!(view.keyboard.backlight_levels, 8);
        assert!(view.keyboard.backlight_power_save);
        assert!(view.keyboard.backlight_supports_auto);
        assert!(view.keyboard.backlight_supports_level);
        assert!(view.keyboard.backlight_supports_power_save);
        assert!(view.keyboard.backlight_supports_duration);
        assert_eq!(view.keyboard.backlight_duration_seconds, 30);
        assert!(view.has_brightness_control);
        assert_eq!(view.hardware_brightness, 75);

        let json = serde_json::to_value(from_event(Event::Snapshot(snapshot))).unwrap();
        assert_eq!(json["hasBrightnessControl"], true);
        assert_eq!(json["hardwareBrightness"], 75);
        assert_eq!(json["keyboard"]["backlightMode"], 3);
        assert_eq!(json["keyboard"]["backlightLevels"], 8);
        assert_eq!(json["keyboard"]["backlightSupportsDuration"], true);
        assert_eq!(json["keyboard"]["backlightDurationSeconds"], 30);
        assert_eq!(json["keyboard"]["gKeyCount"], 5);
        assert_eq!(json["keyboard"]["mKeyCount"], 3);
        assert_eq!(json["keyboard"]["perKeyZones"][0], 4);
        assert_eq!(json["keyboard"]["perKeyColors"][0]["zone"], 4);
        assert_eq!(json["keyboard"]["mKeyStates"][1], true);
        assert_eq!(json["keyboard"]["hasGameMode"], true);
        assert_eq!(json["keyboard"]["brightness"], 60);
    }

    #[test]
    fn automation_event_projects_rules_and_runtime_status() {
        use crate::automation::{
            AutomationSnapshot, GsiRuntimeStatus, LiveLightingMode, RuleTarget,
        };
        use lxhub_daemon::AppMatcher;

        let snapshot = AutomationSnapshot {
            enabled: true,
            running: true,
            rules: vec![AutomationRule {
                id: "rule-1".into(),
                name: "CS2".into(),
                enabled: true,
                matcher: AppMatcher {
                    process: Some("cs2".into()),
                    window_title: None,
                    steam_app_id: Some(730),
                },
                target: RuleTarget::Lighting {
                    mode: LiveLightingMode::Game,
                },
            }],
            live_lighting: LiveLightingMode::Wave,
            effective_lighting: LiveLightingMode::Game,
            active_rule_id: Some("rule-1".into()),
            active_rule_name: Some("CS2".into()),
            active_game: Some("Counter-Strike 2".into()),
            gsi: GsiRuntimeStatus {
                enabled: true,
                listening: true,
                bind: "127.0.0.1".into(),
                port: 3000,
                last_game: Some("Counter-Strike 2".into()),
                error: None,
            },
            context_available: true,
            context_source: Some("Valve GSI".into()),
            context_error: None,
            sampler_active: false,
            sampler_available: false,
            sampler_error: None,
            warnings: vec!["warning".into()],
            error: None,
        };
        let json = serde_json::to_value(from_event(Event::Automation(snapshot))).unwrap();
        assert_eq!(json["type"], "automation");
        assert_eq!(json["running"], true);
        assert_eq!(json["liveLighting"], "wave");
        assert_eq!(json["effectiveLighting"], "game");
        assert_eq!(json["activeRuleId"], "rule-1");
        assert_eq!(json["rules"][0]["steamAppId"], 730);
        assert_eq!(json["rules"][0]["target"], "lighting");
        assert_eq!(json["rules"][0]["lightingMode"], "game");
        assert!(json["rules"][0]["profileSlot"].is_null());
        assert_eq!(json["gsi"]["listening"], true);
        assert_eq!(json["gsi"]["port"], 3000);
        assert_eq!(json["contextSource"], "Valve GSI");
    }

    fn is_generic_placeholder(label: &str) -> bool {
        let rest = label.strip_prefix(['B', 'G']);
        rest.is_some_and(|tail| !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()))
            || label.starts_with("Button ")
            || label.is_empty()
    }

    #[test]
    fn every_supported_mouse_declares_visual_pack_and_readable_spots() {
        use std::collections::{HashMap, HashSet};
        use std::fs;
        use std::hash::{DefaultHasher, Hash, Hasher};
        use std::path::Path;

        let registry = lxhub_devices::DeviceRegistry::load_default().expect("registry loads");
        let mice: Vec<_> = registry
            .devices()
            .iter()
            .filter(|descriptor| descriptor.category == lxhub_core::DeviceCategory::Mouse)
            .collect();
        assert_eq!(mice.len(), 19, "all supported mouse models are covered");
        let mut graphics: HashMap<&str, &str> = HashMap::new();
        let mut graphic_content: HashMap<u64, &str> = HashMap::new();
        for descriptor in &mice {
            let visual = descriptor
                .visual
                .as_ref()
                .unwrap_or_else(|| panic!("{} has no visual metadata", descriptor.id));
            let count = usize::from(descriptor.button_count);
            if visual.has_photo() {
                let photo = visual
                    .photo_url
                    .as_deref()
                    .expect("has_photo implies photo_url");
                assert_eq!(
                    photo,
                    format!("/devices/{}/photo.webp", descriptor.id),
                    "{} must use its own bundled photo",
                    descriptor.id
                );
                assert!(
                    graphics.insert(photo, &descriptor.id).is_none(),
                    "photo {photo} is shared by two models"
                );
                let file = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("frontend/public")
                    .join(photo.trim_start_matches('/'));
                let bytes = fs::read(&file).unwrap_or_else(|err| {
                    panic!("{} missing {}: {err}", descriptor.id, file.display())
                });
                let mut content_hash = DefaultHasher::new();
                bytes.hash(&mut content_hash);
                assert!(
                    graphic_content
                        .insert(content_hash.finish(), descriptor.id.as_str())
                        .is_none(),
                    "{} duplicates another model's photo",
                    descriptor.id
                );

                // One RGB mask per declared HID++ zone.
                assert_eq!(
                    visual.zones.len(),
                    usize::from(descriptor.rgb_zones),
                    "{} RGB masks must match rgb_zones",
                    descriptor.id
                );
                for zone in &visual.zones {
                    let mask = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("frontend/public")
                        .join(zone.mask.trim_start_matches('/'));
                    assert!(
                        mask.is_file(),
                        "{} mask missing {}",
                        descriptor.id,
                        mask.display()
                    );
                }

                assert_eq!(visual.spots.len(), count, "{} spot count", descriptor.id);
                let mut labels = HashSet::new();
                let mut buttons = HashSet::new();
                for spot in &visual.spots {
                    assert!(spot.button >= 1 && usize::from(spot.button) <= count);
                    assert!(
                        buttons.insert(spot.button),
                        "{} duplicate button {}",
                        descriptor.id,
                        spot.button
                    );
                    assert!((0.0..=100.0).contains(&spot.x) && (0.0..=100.0).contains(&spot.y));
                    assert!(
                        !is_generic_placeholder(&spot.label),
                        "{} button {} keeps placeholder label {}",
                        descriptor.id,
                        spot.button,
                        spot.label
                    );
                    assert!(
                        labels.insert(spot.label.clone()),
                        "{} button labels must be distinct ({})",
                        descriptor.id,
                        spot.label
                    );
                }
                assert_eq!(
                    buttons.len(),
                    count,
                    "{} buttons 1..={count}",
                    descriptor.id
                );
            } else {
                assert_eq!(visual.status, lxhub_devices::VisualStatus::NeedsAsset);
                assert!(visual.zones.is_empty() && visual.spots.is_empty());
                assert!(visual.reason.as_deref().is_some_and(|r| !r.is_empty()));
            }

            let mut snapshot = DeviceSnapshot {
                capabilities: descriptor.capabilities().expect("capabilities"),
                model_id: descriptor.id.clone(),
                model_name: descriptor.name.clone(),
                visual: descriptor.visual.clone(),
                ..DeviceSnapshot::default()
            };
            snapshot.photo_url = snapshot
                .visual
                .as_ref()
                .filter(|visual| visual.has_photo())
                .and_then(|visual| visual.photo_url.clone());
            snapshot.spots = snapshot
                .visual
                .as_ref()
                .filter(|visual| visual.has_photo())
                .map(|visual| visual.spots.clone())
                .unwrap_or_default();
            let view = snapshot_view(&snapshot);
            assert_eq!(view.buttons.len(), count);
            if visual.has_photo() {
                assert!(matches!(
                    view.visual.status.as_str(),
                    "partial" | "verified"
                ));
            } else {
                assert_eq!(view.visual.status, "needs_asset");
            }
            if !visual.has_photo() {
                assert!(view.photo_url.is_none());
            }
            if view.visual.status != "needs_asset" {
                assert_eq!(view.spots.len(), count);
                assert!(view.visual.zones.len() <= usize::from(descriptor.rgb_zones));
            }
            for (index, button) in view.buttons.iter().enumerate() {
                assert_eq!(button.button as usize, index + 1);
            }
        }
        assert!(graphics.len() <= 19);
    }

    #[test]
    fn g502x_plus_is_the_demo_default_with_declared_zones() {
        let registry = lxhub_devices::DeviceRegistry::load_default().expect("registry loads");
        let device = registry
            .get(crate::demo::DEFAULT_MODEL)
            .expect("default demo model resolves");
        assert_eq!(device.id, "g502x-plus");
        assert_eq!(device.name, "Logitech G502 X PLUS");
        assert_eq!(device.rgb_zones, 8);
        let visual = device.visual.as_ref().expect("visual metadata");
        assert!(
            visual.reason.as_deref().is_some_and(|r| !r.is_empty())
                || visual.zones.len() == usize::from(device.rgb_zones),
            "visual must either explain the missing asset or map all zones"
        );
        if let Some(photo) = visual.photo_url.as_deref() {
            assert_eq!(photo, "/devices/g502x-plus/photo.webp");
            assert_eq!(visual.zones.len(), usize::from(device.rgb_zones));
            assert_eq!(visual.spots.len(), usize::from(device.button_count));
        }
    }
}

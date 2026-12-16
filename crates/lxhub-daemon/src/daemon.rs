//! Top-level daemon engine coordinating rules, macros, lighting and devices.

use lxhub_core::RgbColor;
use lxhub_devices::DeviceRegistry;

use crate::config::DaemonConfig;
use crate::context::{ContextSnapshot, ContextState};
use crate::error::Result;
use crate::evdev::PlannedStep;
use crate::lighting::LightingEngine;
use crate::lighting::LiveEffect;
use crate::lighting::sampler::{SampleFrame, dominant_color};
use crate::macro_engine::MacroPlanner;
use crate::rules::{AppContext, RuleEngine};

/// Coordinates the rule engine, macro planner, lighting engine and context.
#[derive(Debug)]
pub struct Daemon {
    registry: DeviceRegistry,
    rules: RuleEngine,
    macros: MacroPlanner,
    lighting: LightingEngine,
    context: ContextState,
    last_rule_slot: Option<u8>,
}

impl Daemon {
    /// Builds a daemon from the device registry and configuration.
    ///
    /// The lighting zone count is the maximum `rgb_zones` across loaded
    /// devices, so nothing is faked when no RGB-capable device is present.
    pub fn new(registry: DeviceRegistry, config: DaemonConfig) -> Self {
        let zones = registry
            .devices()
            .iter()
            .map(|d| d.rgb_zones)
            .max()
            .unwrap_or(0);
        Self {
            registry,
            rules: RuleEngine::new(config.rules),
            macros: MacroPlanner::new(config.macros),
            lighting: LightingEngine::new(zones),
            context: ContextState::new(),
            last_rule_slot: None,
        }
    }

    /// The loaded device registry.
    pub fn registry(&self) -> &DeviceRegistry {
        &self.registry
    }

    /// The rule engine.
    pub fn rules(&self) -> &RuleEngine {
        &self.rules
    }

    /// The macro planner.
    pub fn macros(&self) -> &MacroPlanner {
        &self.macros
    }

    /// The lighting engine.
    pub fn lighting(&self) -> &LightingEngine {
        &self.lighting
    }

    /// The shared context state.
    pub fn context(&self) -> &ContextState {
        &self.context
    }

    /// Sets the active onboard profile slot.
    pub fn set_active_profile(&mut self, slot: u8) {
        self.context.set_active_profile(slot);
    }

    /// Returns `true` when at least one loaded device exposes `slot`.
    pub fn accepts_profile_slot(&self, slot: u8) -> bool {
        self.registry
            .devices()
            .iter()
            .any(|d| slot < d.onboard_profiles)
    }

    /// Switches the active live lighting effect.
    pub fn set_effect(&mut self, effect: LiveEffect) {
        self.lighting.set_effect(effect);
        self.context.set_effect(effect);
    }

    /// Feeds a host sample (screen/audio) to the lighting engine and context.
    pub fn feed_sample(&mut self, frame: SampleFrame) {
        self.context.record_sample(dominant_color(&frame));
        self.lighting.feed_sample(frame);
    }

    /// Plans a macro, recording it as the last executed macro on success.
    pub fn plan_macro(&mut self, id: &str) -> Result<Vec<PlannedStep>> {
        let steps = self.macros.plan(id)?;
        self.context.record_macro(id);
        Ok(steps)
    }

    /// Evaluates the rule engine for `ctx` and activates the matched slot.
    ///
    /// Returns `Some(slot)` when a rule matched; the previous profile stays
    /// active otherwise.
    pub fn apply_context(&mut self, ctx: &AppContext<'_>) -> Option<u8> {
        let slot = self.rules.resolve(ctx)?;
        self.set_active_profile(slot);
        self.last_rule_slot = Some(slot);
        Some(slot)
    }

    /// The last profile slot activated by [`Daemon::apply_context`].
    pub fn last_rule_slot(&self) -> Option<u8> {
        self.last_rule_slot
    }

    /// Returns a serializable snapshot of the daemon's context.
    pub fn snapshot(&self) -> ContextSnapshot {
        self.context.snapshot()
    }

    /// Computes per-zone lighting for the current effect at `now_ms` and `dpi`.
    pub fn lighting_frame(&self, now_ms: u64, dpi: u16) -> Vec<RgbColor> {
        self.lighting.frame(now_ms, dpi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppMatcher, WindowRule};
    use lxhub_core::{ButtonAction, Macro, MacroEvent, MouseAction};
    use lxhub_devices::MouseDescriptor;

    fn descriptor(id: &str, profile_slots: u8, zones: u8) -> MouseDescriptor {
        let json = format!(
            r#"{{
                "id": "{id}",
                "name": "Test Mouse",
                "vendor_id": 1133,
                "usb_pids": [1],
                "button_count": 6,
                "onboard_profiles": {profile_slots},
                "dpi": {{ "min": 100, "max": 3200, "step": 100 }},
                "polling_rates": [1000],
                "rgb_zones": {zones}
            }}"#
        );
        serde_json::from_str(&json).unwrap()
    }

    fn daemon_with(profile_slots: u8, zones: u8) -> Daemon {
        let mut registry = DeviceRegistry::new();
        registry
            .insert(descriptor("test-mouse", profile_slots, zones))
            .unwrap();
        Daemon::new(registry, DaemonConfig::default())
    }

    #[test]
    fn empty_registry_reports_no_zones_or_slots() {
        let daemon = Daemon::new(DeviceRegistry::new(), DaemonConfig::default());
        assert_eq!(daemon.lighting().zones(), 0);
        assert!(daemon.lighting_frame(0, 800).is_empty());
        assert!(!daemon.accepts_profile_slot(0));
        assert_eq!(daemon.last_rule_slot(), None);
    }

    #[test]
    fn zones_and_slots_come_from_the_registry() {
        let daemon = daemon_with(5, 3);
        assert_eq!(daemon.lighting().zones(), 3);
        assert_eq!(daemon.lighting_frame(0, 800), vec![RgbColor::BLACK; 3]);
        assert!(daemon.accepts_profile_slot(4));
        assert!(!daemon.accepts_profile_slot(5));
    }

    #[test]
    fn set_effect_updates_context_and_lighting() {
        let mut daemon = daemon_with(1, 2);
        let effect = LiveEffect::Static(RgbColor::new(10, 20, 30));
        daemon.set_effect(effect);
        assert_eq!(daemon.context().effect(), effect);
        assert_eq!(
            daemon.lighting_frame(0, 800),
            vec![RgbColor::new(10, 20, 30); 2]
        );
    }

    #[test]
    fn feed_sample_drives_sampled_effect() {
        let mut daemon = daemon_with(1, 2);
        daemon.set_effect(LiveEffect::ScreenSample);
        daemon.feed_sample(SampleFrame::Screen {
            width: 1,
            height: 1,
            rgba: vec![7, 8, 9, 255],
        });
        assert_eq!(daemon.snapshot().last_sample, Some(RgbColor::new(7, 8, 9)));
        assert_eq!(
            daemon.lighting_frame(0, 800),
            vec![RgbColor::new(7, 8, 9); 2]
        );
    }

    #[test]
    fn apply_context_activates_the_matching_slot() {
        let mut registry = DeviceRegistry::new();
        registry.insert(descriptor("test-mouse", 5, 1)).unwrap();
        let config = DaemonConfig {
            rules: vec![WindowRule {
                name: "CS2".into(),
                matcher: AppMatcher {
                    steam_app_id: Some(730),
                    ..AppMatcher::default()
                },
                profile_slot: 2,
            }],
            ..DaemonConfig::default()
        };
        let mut daemon = Daemon::new(registry, config);
        assert_eq!(daemon.rules().rules().len(), 1);

        let ctx = AppContext {
            steam_app_id: Some(730),
            ..AppContext::default()
        };
        assert_eq!(daemon.apply_context(&ctx), Some(2));
        assert_eq!(daemon.context().active_profile(), 2);
        assert_eq!(daemon.last_rule_slot(), Some(2));

        // No match keeps the previous profile.
        assert_eq!(daemon.apply_context(&AppContext::default()), None);
        assert_eq!(daemon.context().active_profile(), 2);
    }

    #[test]
    fn plan_macro_records_last_macro_and_rejects_unknown() {
        let config = DaemonConfig {
            macros: vec![Macro {
                id: "scroll".into(),
                name: "Scroll".into(),
                events: vec![MacroEvent {
                    action: ButtonAction::Mouse(MouseAction::ScrollUp),
                    delay_ms: 5,
                }],
            }],
            ..DaemonConfig::default()
        };
        let mut registry = DeviceRegistry::new();
        registry.insert(descriptor("test-mouse", 1, 1)).unwrap();
        let mut daemon = Daemon::new(registry, config);

        let steps = daemon.plan_macro("scroll").unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].delay_ms, 5);
        assert_eq!(daemon.context().last_macro(), Some("scroll"));

        assert!(daemon.plan_macro("missing").is_err());
        assert_eq!(daemon.context().last_macro(), Some("scroll"));
    }

    #[test]
    fn snapshot_reflects_daemon_state() {
        let mut daemon = daemon_with(2, 1);
        daemon.set_active_profile(1);
        daemon.set_effect(LiveEffect::DpiColor);
        let snap = daemon.snapshot();
        assert_eq!(snap.active_profile, 1);
        assert_eq!(snap.effect, LiveEffect::DpiColor);
        assert_eq!(snap.last_macro, None);
    }
}

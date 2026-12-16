//! Shared daemon context state exposed over D-Bus and used by the engines.

use lxhub_core::RgbColor;
use serde::{Deserialize, Serialize};

use crate::DaemonError;
use crate::lighting::LiveEffect;

/// A serializable snapshot of the daemon's current context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSnapshot {
    /// Active onboard profile slot.
    pub active_profile: u8,
    /// Active live lighting effect.
    pub effect: LiveEffect,
    /// Most recent macro executed, if any.
    pub last_macro: Option<String>,
    /// Most recent sampled representative color, if any.
    pub last_sample: Option<RgbColor>,
}

/// Mutable daemon context shared across engines and the IPC layer.
#[derive(Debug, Clone, Default)]
pub struct ContextState {
    active_profile: u8,
    effect: LiveEffect,
    last_macro: Option<String>,
    last_sample: Option<RgbColor>,
}

impl ContextState {
    pub fn new() -> Self {
        Self::default()
    }

    /// The active onboard profile slot.
    pub fn active_profile(&self) -> u8 {
        self.active_profile
    }

    /// Sets the active onboard profile slot.
    pub fn set_active_profile(&mut self, slot: u8) {
        self.active_profile = slot;
    }

    /// The active live lighting effect.
    pub fn effect(&self) -> LiveEffect {
        self.effect
    }

    /// Sets the active live lighting effect.
    pub fn set_effect(&mut self, effect: LiveEffect) {
        self.effect = effect;
    }

    /// The most recently executed macro id, if any.
    pub fn last_macro(&self) -> Option<&str> {
        self.last_macro.as_deref()
    }

    /// Records that `id` was the most recently executed macro.
    pub fn record_macro(&mut self, id: impl Into<String>) {
        self.last_macro = Some(id.into());
    }

    /// Records the latest representative sampled color.
    pub fn record_sample(&mut self, color: RgbColor) {
        self.last_sample = Some(color);
    }

    /// Produces a serializable snapshot of the current context.
    pub fn snapshot(&self) -> ContextSnapshot {
        ContextSnapshot {
            active_profile: self.active_profile,
            effect: self.effect,
            last_macro: self.last_macro.clone(),
            last_sample: self.last_sample,
        }
    }

    /// Serializes the current snapshot to JSON.
    pub fn to_json(&self) -> Result<String, DaemonError> {
        Ok(serde_json::to_string(&self.snapshot())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_empty() {
        let state = ContextState::new();
        assert_eq!(state.active_profile(), 0);
        assert_eq!(state.effect(), LiveEffect::Off);
        assert_eq!(state.last_macro(), None);
        assert_eq!(state.snapshot().last_sample, None);
    }

    #[test]
    fn mutations_are_reflected_in_snapshot() {
        let mut state = ContextState::new();
        state.set_active_profile(2);
        state.set_effect(LiveEffect::Wave { period_ms: 4000 });
        state.record_macro("rapid-fire");
        state.record_sample(RgbColor::new(1, 2, 3));

        let snap = state.snapshot();
        assert_eq!(snap.active_profile, 2);
        assert_eq!(snap.effect, LiveEffect::Wave { period_ms: 4000 });
        assert_eq!(snap.last_macro.as_deref(), Some("rapid-fire"));
        assert_eq!(snap.last_sample, Some(RgbColor::new(1, 2, 3)));
    }

    #[test]
    fn snapshot_json_round_trips() {
        let mut state = ContextState::new();
        state.set_active_profile(1);
        state.set_effect(LiveEffect::Static(RgbColor::new(34, 211, 238)));
        let json = state.to_json().unwrap();
        let back: ContextSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, state.snapshot());
    }
}

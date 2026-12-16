//! Onboard profile domain types.

use serde::{Deserialize, Serialize};

use crate::{ButtonAssignment, DpiLevel, LightingConfig, PollingRate};

/// A single onboard profile: DPI stages, report rate, button bindings, lighting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Onboard slot index (0-based).
    pub index: u8,
    pub name: String,
    #[serde(default)]
    pub dpi_levels: Vec<DpiLevel>,
    /// Index into `dpi_levels` of the active stage.
    #[serde(default)]
    pub active_dpi: u8,
    pub polling_rate: PollingRate,
    #[serde(default)]
    pub buttons: Vec<ButtonAssignment>,
    /// Button assignments for the G-Shift layer.
    #[serde(default)]
    pub gshift_buttons: Vec<ButtonAssignment>,
    #[serde(default)]
    pub lighting: LightingConfig,
}

impl Profile {
    /// Returns the currently active DPI stage, if any.
    pub fn active_dpi_level(&self) -> Option<&DpiLevel> {
        self.dpi_levels.get(self.active_dpi as usize)
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            index: 0,
            name: String::new(),
            dpi_levels: vec![DpiLevel::default()],
            active_dpi: 0,
            polling_rate: PollingRate::Hz1000,
            buttons: Vec::new(),
            gshift_buttons: Vec::new(),
            lighting: LightingConfig::default(),
        }
    }
}

/// The set of onboard profiles plus which one is currently active.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OnboardProfileSet {
    #[serde(default)]
    pub profiles: Vec<Profile>,
    /// Index into `profiles` of the active profile.
    #[serde(default)]
    pub active: u8,
}

impl OnboardProfileSet {
    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles.get(self.active as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_defaults_have_one_dpi_stage() {
        let profile = Profile::default();
        assert_eq!(profile.dpi_levels.len(), 1);
        assert_eq!(profile.polling_rate, PollingRate::Hz1000);
        assert_eq!(profile.active_dpi_level(), Some(&DpiLevel::default()));
    }

    #[test]
    fn profile_round_trips() {
        let profile = Profile {
            index: 2,
            name: "FPS".to_string(),
            dpi_levels: vec![DpiLevel::uniform(400), DpiLevel::uniform(1600)],
            active_dpi: 1,
            polling_rate: PollingRate::Hz500,
            buttons: vec![ButtonAssignment::new(6, crate::ButtonAction::GShift)],
            gshift_buttons: vec![ButtonAssignment::new(
                6,
                crate::ButtonAction::Mouse(crate::MouseAction::ProfileCycleUp),
            )],
            lighting: LightingConfig::default(),
        };
        let json = serde_json::to_string(&profile).unwrap();
        let back: Profile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, profile);
    }

    #[test]
    fn profile_deserializes_without_gshift_buttons() {
        let json = r#"{
            "index": 0,
            "name": "Legacy",
            "polling_rate": "1000"
        }"#;
        let profile: Profile = serde_json::from_str(json).unwrap();
        assert!(profile.gshift_buttons.is_empty());
    }

    #[test]
    fn profile_set_active_selection() {
        let set = OnboardProfileSet {
            profiles: vec![
                Profile { index: 0, ..Profile::default() },
                Profile { index: 1, ..Profile::default() },
            ],
            active: 1,
        };
        assert_eq!(set.active_profile().map(|p| p.index), Some(1));
    }
}

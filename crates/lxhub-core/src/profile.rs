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

/// Cross-category summary of one selectable profile.
///
/// Mice (onboard `0x8100`), audio (EQ presets) and future keyboard profiles
/// project their profile lists through this shared contract so the UI can use
/// one consistent selector / toolbar pattern.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    /// Stable profile identifier within its category/feature store.
    pub id: String,
    pub name: String,
    /// Built-in presets are read-only defaults that cannot be deleted.
    #[serde(default)]
    pub is_builtin: bool,
    /// Whether this profile is the currently selected one.
    #[serde(default)]
    pub is_active: bool,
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
    fn profile_summary_round_trips_with_camel_case_fields() {
        let summary = ProfileSummary {
            id: "custom-mine".into(),
            name: "Mine".into(),
            is_builtin: false,
            is_active: true,
        };
        let json = serde_json::to_value(&summary).unwrap();
        assert_eq!(json["id"], "custom-mine");
        assert_eq!(json["isBuiltin"], false);
        assert_eq!(json["isActive"], true);
        let back: ProfileSummary = serde_json::from_value(json).unwrap();
        assert_eq!(back, summary);
    }

    #[test]
    fn profile_set_active_selection() {
        let set = OnboardProfileSet {
            profiles: vec![
                Profile {
                    index: 0,
                    ..Profile::default()
                },
                Profile {
                    index: 1,
                    ..Profile::default()
                },
            ],
            active: 1,
        };
        assert_eq!(set.active_profile().map(|p| p.index), Some(1));
    }
}

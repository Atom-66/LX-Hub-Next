//! Serializable daemon configuration: window/Steam rules, macro library,
//! live lighting selection, GSI server and D-Bus settings.

use lxhub_core::Macro;
use serde::{Deserialize, Serialize};

use crate::DaemonError;
use crate::lighting::LiveEffect;

/// Default TCP port for the Valve Game State Integration endpoint.
pub const DEFAULT_GSI_PORT: u16 = 3000;

/// Default D-Bus bus name for the daemon context service.
pub const DEFAULT_DBUS_NAME: &str = lxhub_core::APP_ID;

/// Criteria that match the focused application. Every populated field must
/// match (logical AND); an empty matcher never matches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppMatcher {
    /// Case-insensitive process name (e.g. `cs2`, `re2`).
    pub process: Option<String>,
    /// Case-insensitive substring of the focused window title.
    pub window_title: Option<String>,
    /// Exact Steam application id (e.g. `730` for CS2).
    pub steam_app_id: Option<u32>,
}

impl AppMatcher {
    /// Returns `true` when no criteria are configured.
    pub fn is_empty(&self) -> bool {
        self.process.is_none() && self.window_title.is_none() && self.steam_app_id.is_none()
    }
}

/// Maps a matched application to an onboard profile slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRule {
    /// Optional human-readable label.
    #[serde(default)]
    pub name: String,
    /// Matching criteria, inlined into the rule table.
    #[serde(flatten)]
    pub matcher: AppMatcher,
    /// Onboard profile slot to activate on match.
    pub profile_slot: u8,
}

/// Valve Game State Integration HTTP endpoint settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GsiConfig {
    pub enabled: bool,
    /// Loopback address to bind.
    pub bind: String,
    pub port: u16,
}

impl Default for GsiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: "127.0.0.1".to_string(),
            port: DEFAULT_GSI_PORT,
        }
    }
}

/// D-Bus IPC service settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DbusConfig {
    pub enabled: bool,
    /// Well-known bus name to claim on the session bus.
    pub bus_name: String,
}

impl Default for DbusConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bus_name: DEFAULT_DBUS_NAME.to_string(),
        }
    }
}

/// Top-level daemon configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    /// Window/Steam rules, evaluated most-specific-first.
    pub rules: Vec<WindowRule>,
    /// User macro library referenced by button bindings.
    pub macros: Vec<Macro>,
    /// Active live lighting effect driven by the lighting engine.
    pub lighting: LiveEffect,
    /// Valve GSI HTTP server settings.
    pub gsi: GsiConfig,
    /// D-Bus IPC settings.
    pub dbus: DbusConfig,
}

impl DaemonConfig {
    /// Parses a configuration from JSON.
    pub fn from_json(json: &str) -> Result<Self, DaemonError> {
        Ok(serde_json::from_str(json)?)
    }

    /// Serializes the configuration to compact JSON.
    pub fn to_json(&self) -> Result<String, DaemonError> {
        Ok(serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::RgbColor;

    #[test]
    fn defaults_are_sane() {
        let cfg = DaemonConfig::default();
        assert!(cfg.rules.is_empty());
        assert!(cfg.macros.is_empty());
        assert_eq!(cfg.gsi.port, DEFAULT_GSI_PORT);
        assert_eq!(cfg.gsi.bind, "127.0.0.1");
        assert!(!cfg.gsi.enabled);
        assert_eq!(cfg.dbus.bus_name, lxhub_core::APP_ID);
        assert_eq!(cfg.lighting, LiveEffect::Off);
    }

    #[test]
    fn rule_fields_are_flattened() {
        let json = r#"{
            "rules": [
                { "name": "CS2", "steam_app_id": 730, "profile_slot": 1 },
                { "process": "re2", "window_title": "Resident", "profile_slot": 2 }
            ]
        }"#;
        let cfg = DaemonConfig::from_json(json).unwrap();
        assert_eq!(cfg.rules.len(), 2);
        assert_eq!(cfg.rules[0].name, "CS2");
        assert_eq!(cfg.rules[0].matcher.steam_app_id, Some(730));
        assert_eq!(cfg.rules[0].profile_slot, 1);
        assert_eq!(cfg.rules[1].matcher.process.as_deref(), Some("re2"));
        assert_eq!(
            cfg.rules[1].matcher.window_title.as_deref(),
            Some("Resident")
        );
    }

    #[test]
    fn config_round_trips_through_json() {
        let mut cfg = DaemonConfig {
            lighting: LiveEffect::Static(RgbColor::new(34, 211, 238)),
            ..DaemonConfig::default()
        };
        cfg.gsi.enabled = true;
        cfg.rules.push(WindowRule {
            name: "Game".into(),
            matcher: AppMatcher {
                steam_app_id: Some(730),
                ..AppMatcher::default()
            },
            profile_slot: 3,
        });
        let json = cfg.to_json().unwrap();
        let back = DaemonConfig::from_json(&json).unwrap();
        assert_eq!(back, cfg);
    }
}

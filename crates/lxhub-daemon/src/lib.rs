//! Background daemon: live lighting effects, macro expansion, window/game
//! rules, Valve GSI ingestion, udev rule generation and optional D-Bus IPC.

pub mod config;
pub mod context;
pub mod daemon;
pub mod error;
pub mod evdev;
pub mod hid;
pub mod lighting;
pub mod macro_engine;
pub mod rules;
pub mod udev;

#[cfg(target_os = "linux")]
pub mod dbus;
#[cfg(target_os = "linux")]
pub mod uinput;

pub use config::{
    AppMatcher, DEFAULT_DBUS_NAME, DEFAULT_GSI_PORT, DaemonConfig, DbusConfig, GsiConfig,
    WindowRule,
};
pub use context::{ContextSnapshot, ContextState};
pub use daemon::Daemon;
pub use error::{DaemonError, Result};
pub use evdev::{InputEvent, PlannedStep, action_events, key_to_evdev};
pub use lighting::gsi::{GsiServer, GsiSummary};
pub use lighting::sampler::{CommandSampler, SampleFrame, SampleKind};
pub use lighting::{LightingEngine, LiveEffect};
pub use macro_engine::MacroPlanner;
pub use rules::{AppContext, RuleEngine};
pub use udev::{
    DEFAULT_RULES_DIR, DeviceAcl, RULES_FILENAME, UdevRule, collect_rules, render_rules,
    write_rules,
};

/// The daemon crate version.
pub fn daemon_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_not_empty() {
        assert!(!super::daemon_version().is_empty());
    }
}

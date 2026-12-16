//! Background engine: live lighting effects, app-run macros, window/game rules, and D-Bus IPC.

pub fn daemon_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

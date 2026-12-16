//! Owned, `Send` message types crossing the UI/worker boundary.
//!
//! Nothing in here borrows UI state or holds a Slint handle, so the worker
//! thread can build and publish them without ever touching the UI thread.

use lxhub_core::{
    ButtonAssignment, DeviceCapabilities, DpiLevel, KeyboardBinding, PollingRate, Profile,
};
use lxhub_devices::ButtonSpotDef;

/// Requests sent from the UI thread to the HID++ worker thread.
#[derive(Debug, Clone)]
pub enum Command {
    /// Rescan `/dev/hidraw*` and (re)populate the device switcher.
    RefreshDevices,
    /// Open the given hidraw node as the active device.
    SelectDevice(String),
    /// Apply a live sensor DPI value.
    SetDpi(u16),
    /// Switch the active onboard DPI stage (0-based).
    SetActiveStage(u8),
    /// Persist a new value for one onboard DPI stage.
    EditStageDpi { stage: u8, dpi: u16 },
    /// Apply a live polling rate.
    SetRate(PollingRate),
    /// Rebind one physical button using an action token (layer 0 = primary, 1 = G-Shift).
    AssignAction { button: u8, layer: u8, token: String },
    /// Rebind one physical button to a keyboard shortcut (layer 0 = primary, 1 = G-Shift).
    AssignKeybind { button: u8, layer: u8, binding: KeyboardBinding },
    /// Make an onboard profile slot active.
    ActivateProfile(u8),
    /// Read every onboard profile from the device.
    RefreshProfiles,
    /// Write a JSON backup of every onboard profile to the given path.
    Backup(String),
    /// Restore profiles from a JSON backup at the given path.
    Restore(String),
    /// Push a lighting effect to one RGB zone (kind: 0 off, 1 static, 2 breathing, 3 cycle, 4 wave).
    ApplyLighting { zone: u8, kind: u8, rgb: (u8, u8, u8), period_ms: u16 },
    /// Set the SmartShift wheel mode (0 adaptive, 1 free-spin, 2 ratchet) and threshold (0..=50).
    SetSmartShift { mode: u8, threshold: u8 },
    /// Set the HiRes wheel mode (high-resolution scrolling and/or inverted direction).
    SetWheelMode { hi_res: bool, inverted: bool },
    /// Build a privacy-safe diagnostics report from the current session.
    BuildDiagnostics,
    /// Stop the worker loop.
    Shutdown,
}

/// Notifications sent from the worker thread back to the UI thread.
#[derive(Debug, Clone)]
pub enum Event {
    /// Worker is busy with a device operation.
    Busy(bool),
    /// Discovered Logitech HID++ nodes for the device switcher.
    Devices(Vec<DeviceEntry>),
    /// Full device state snapshot; drives every capability-gated control.
    Snapshot(DeviceSnapshot),
    /// Onboard profiles read from the device, plus the active slot index.
    Profiles { profiles: Vec<Profile>, active: u8 },
    /// Privacy-safe diagnostics text.
    Diagnostics(String),
    /// A short user-facing status / error message.
    Toast { message: String, error: bool },
}

/// One discovered device node shown in the switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub path: String,
    pub short: String,
    pub label: String,
    pub accessible: bool,
    pub supported: bool,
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
    pub battery_text: String,
    pub led_zones: u8,
    pub dpi_stages: Vec<DpiLevel>,
    pub buttons: Vec<ButtonAssignment>,
    /// Bindings for the G-Shift layer of the active profile.
    pub gshift_buttons: Vec<ButtonAssignment>,
    /// Product photo URL declared by the model's `[visual]` block, if any.
    pub photo_url: Option<String>,
    /// Per-model hotspot coordinates; empty falls back to the generic layout.
    pub spots: Vec<ButtonSpotDef>,
    /// SmartShift mode (0 adaptive, 1 free-spin, 2 ratchet) when supported.
    pub smartshift_mode: u8,
    /// SmartShift threshold (0..=50, higher = ratchet engages sooner).
    pub smartshift_threshold: u8,
    /// Whether the device advertises HiResWheel (0x2121).
    pub has_hi_res_wheel: bool,
    /// Whether high-resolution scrolling is enabled on the HiRes wheel.
    pub wheel_hi_res: bool,
    /// Whether the HiRes wheel scroll direction is inverted.
    pub wheel_inverted: bool,
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            path: String::new(),
            device_name: "No mouse connected".into(),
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
            battery_text: String::new(),
            led_zones: 0,
            dpi_stages: Vec::new(),
            buttons: Vec::new(),
            gshift_buttons: Vec::new(),
            photo_url: None,
            spots: Vec::new(),
            smartshift_mode: 0,
            smartshift_threshold: 0,
            has_hi_res_wheel: false,
            wheel_hi_res: false,
            wheel_inverted: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_snapshot_disconnects_cleanly() {
        let snap = DeviceSnapshot::default();
        assert_eq!(snap.device_name, "No mouse connected");
        assert_eq!(snap.current_rate, PollingRate::Hz1000);
        assert!(!snap.capabilities.supports_rgb());
        assert!(snap.buttons.is_empty());
    }

    #[test]
    fn command_and_event_are_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Command>();
        assert_send::<Event>();
        assert_send::<DeviceSnapshot>();
    }
}

//! Category-aware session opening helpers: the HID++ handshake policy and the
//! audio session builder. Split from `session.rs` to keep modules focused.

use lxhub_core::{DeviceCapabilities, DeviceCategory};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::{CancelToken, HidppDevice, HidppError, HidrawTransport};

use crate::audio::AudioControl;
use crate::messages::DeviceSnapshot;
use crate::session::Session;
use crate::session_probe::read_firmware;

/// Structured failure while opening a device session.
///
/// `cancelled` marks an open aborted because a newer device selection
/// superseded it; the worker must not show an error toast or back off for it.
#[derive(Debug, Clone)]
pub(crate) struct OpenFailure {
    pub message: String,
    pub cancelled: bool,
}

impl OpenFailure {
    fn from_hidpp(context: String, err: &HidppError) -> Self {
        Self {
            message: format!("{context}: {err}"),
            cancelled: matches!(err, HidppError::Cancelled),
        }
    }
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Opens the HID++ handshake for `path`. Mice must succeed; audio categories
/// return `Ok(None)` when the node has no HID++ interface or the handshake fails.
pub(crate) fn open_hidpp(
    path: &str,
    category: DeviceCategory,
    label: &str,
    cancel: Option<CancelToken>,
    device_index: u8,
) -> Result<Option<HidppDevice<HidrawTransport>>, OpenFailure> {
    if category == DeviceCategory::Microphone {
        return Ok(None);
    }
    let opened = HidrawTransport::open_with_cancel(path, cancel)
        .map_err(|err| OpenFailure::from_hidpp(format!("{label} ({path}): open failed"), &err))
        .and_then(|transport| {
            HidppDevice::open(transport, device_index).map_err(|err| {
                OpenFailure::from_hidpp(format!("{label} ({path}): HID++ handshake failed"), &err)
            })
        });
    match opened {
        Ok(device) => Ok(Some(device)),
        // A superseded open must never be downgraded to a generic mixer-only
        // session; abort immediately so the worker can open the new device.
        Err(err) if err.cancelled => Err(err),
        // Audio devices may operate through the system mixer, and keyboards
        // degrade to descriptor-only when they expose no HID++ node (e.g. G213).
        Err(_) if category.is_audio() || category.is_keyboard() => Ok(None),
        Err(err) => Err(err),
    }
}

/// Builds an audio session (headset or microphone) from the opened device and
/// its resolved capabilities.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_audio(
    path: &str,
    pid: u16,
    mut device: Option<HidppDevice<HidrawTransport>>,
    capabilities: DeviceCapabilities,
    descriptor: Option<&MouseDescriptor>,
    info: Option<&lxhub_hidpp::HidrawDeviceInfo>,
    connection: String,
    model_id: String,
    model_name: String,
    preserved: &mut Option<AudioControl>,
) -> Session {
    let device_name = descriptor
        .map(|d| d.name.clone())
        .or_else(|| info.map(|node| node.device_name.clone()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unknown audio device".into());
    // Reuse an already-running controller when returning to this device: the
    // live PipeWire filter-chain stays loaded and its EQ curve/preamp/profile
    // state is not reset or reloaded.
    let mut audio = match preserved
        .take()
        .filter(|control| control.matches_model(&model_id))
    {
        Some(mut control) => {
            let _ = control.refresh_audio_nodes();
            control
        }
        None => {
            let mut audio = AudioControl::new(
                pid,
                capabilities.audio().copied().unwrap_or_default(),
                capabilities.has_battery,
            );
            audio.set_identity(
                lxhub_audio::DeviceIdentity::new(
                    info.map(|node| node.vendor_id),
                    (pid != 0).then_some(pid),
                    vec![model_name.clone(), device_name.clone()],
                )
                .with_product_ids(
                    descriptor
                        .map(|descriptor| descriptor.usb_pids.clone())
                        .unwrap_or_default(),
                ),
            );
            let _ = audio.refresh_audio_nodes();
            audio.load_profiles(&model_id);
            crate::audio::restore_profile_metadata(&mut audio, device.as_mut());
            audio
        }
    };
    if let Some(dev) = device.as_mut() {
        audio.probe_battery(dev);
    }
    let firmware = device.as_mut().map(read_firmware).unwrap_or_default();
    let mut snapshot = DeviceSnapshot {
        path: path.to_string(),
        device_name,
        model_id,
        model_name,
        connection,
        firmware,
        capabilities,
        ..DeviceSnapshot::default()
    };
    audio.apply_snapshot(&mut snapshot);
    Session {
        battery_caps: None,
        device,
        snapshot,
        profile_format: 0,
        sector_size: 0,
        profile_count: 0,
        sectors: Vec::new(),
        directory: Vec::new(),
        factory_directory: Vec::new(),
        user_directory_present: false,
        active_sector: None,
        active_profile: None,
        active_read_only: false,
        profiles: Vec::new(),
        audio: Some(audio),
        reprog_controls: Vec::new(),
        reprog_button_sources: std::collections::HashMap::new(),
        lighting_info: None,
        lighting_lease: None,
        supported_dpi: Vec::new(),
        per_key_mode: crate::session::PerKeyMode::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_error_names_device_path_and_operation() {
        let path =
            std::env::temp_dir().join(format!("lxhub-session-open-error-{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        let path_str = path.display().to_string();
        let err = match Session::open(&path_str, None) {
            Ok(_) => panic!("regular file must not open as HID++ device"),
            Err(err) => err,
        };
        let _ = std::fs::remove_file(&path);
        assert!(err.contains(&path_str), "missing path in error: {err}");
        assert!(
            err.contains("HID++ handshake failed"),
            "missing operation in error: {err}"
        );
        assert!(
            err.contains("Unknown device"),
            "missing device label: {err}"
        );
    }

    #[test]
    fn open_audio_reuses_preserved_controller_without_resetting_eq() {
        let registry = lxhub_devices::DeviceRegistry::load_default().expect("descriptor registry");
        let descriptor = registry
            .get("g-pro-x-headset")
            .expect("G PRO X headset descriptor")
            .clone();
        let capabilities = descriptor.capabilities().expect("headset capabilities");
        let mut control = AudioControl::new(
            descriptor.usb_pids[0],
            capabilities.audio().copied().unwrap_or_default(),
            false,
        );
        control.config_dir = None;
        control.load_profiles(&descriptor.id);
        control.apply_preset("bass").unwrap();
        control.set_eq_preamp(-3.0, false).unwrap();
        control.set_eq_band(2, 6).unwrap();
        control.mark_graph_active_for_test(3);
        let expected_gains = control.eq.gains().to_vec();
        let mut preserved = Some(control);

        let session = open_audio(
            "/dev/hidraw0",
            descriptor.usb_pids[0],
            None,
            capabilities,
            Some(&descriptor),
            None,
            "USB".into(),
            descriptor.id.clone(),
            descriptor.name.clone(),
            &mut preserved,
        );
        assert!(preserved.is_none(), "preserved controller must be consumed");
        let audio = session.audio.as_ref().expect("audio session");
        assert!(audio.eq_active(), "live graph must stay active");
        assert_eq!(audio.eq.gains(), expected_gains.as_slice());
        assert_eq!(audio.profiles.active_id(), "bass");
        assert!(!audio.eq.auto_preamp());
        assert!((audio.eq.effective_preamp_db() + 3.0).abs() < 0.01);
        assert_eq!(session.snapshot.eq_gains, expected_gains);
        assert_eq!(session.snapshot.eq_active_profile_id, "bass");
        assert!(session.snapshot.eq_active);
    }
}

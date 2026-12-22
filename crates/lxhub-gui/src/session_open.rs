//! Category-aware session opening helpers: the HID++ handshake policy and the
//! audio session builder. Split from `session.rs` to keep modules focused.

use lxhub_core::{DeviceCapabilities, DeviceCategory};
use lxhub_devices::MouseDescriptor;
use lxhub_hidpp::{DEVICE_INDEX_DIRECT, HidppDevice, HidrawTransport};

use crate::audio::AudioControl;
use crate::messages::DeviceSnapshot;
use crate::session::Session;
use crate::session_probe::read_firmware;

/// Opens the HID++ handshake for `path`. Mice must succeed; audio categories
/// return `Ok(None)` when the node has no HID++ interface or the handshake fails.
pub(crate) fn open_hidpp(
    path: &str,
    category: DeviceCategory,
) -> Result<Option<HidppDevice<HidrawTransport>>, String> {
    if category == DeviceCategory::Microphone {
        return Ok(None);
    }
    let opened = HidrawTransport::open(path)
        .map_err(|err| format!("open {path}: {err}"))
        .and_then(|transport| {
            HidppDevice::open(transport, DEVICE_INDEX_DIRECT)
                .map_err(|err| format!("HID++ handshake on {path}: {err}"))
        });
    match opened {
        Ok(device) => Ok(Some(device)),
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
) -> Session {
    let device_name = descriptor
        .map(|d| d.name.clone())
        .or_else(|| info.map(|node| node.device_name.clone()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unknown audio device".into());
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
        active_sector: None,
        active_profile: None,
        active_read_only: false,
        profiles: Vec::new(),
        audio: Some(audio),
    }
}

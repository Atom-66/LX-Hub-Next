//! hidraw device selection, model-descriptor matching, and shared helpers.

use std::path::Path;

use lxhub_devices::{DeviceRegistry, MouseDescriptor};
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::{
    DEVICE_INDEX_DIRECT, HidppDevice, HidrawDeviceInfo, HidrawTransport, LOGITECH_VID,
    discover_devices,
};

/// An opened HID++ device plus the discovery metadata and model descriptor it
/// was matched against.
pub struct OpenDevice {
    /// Sysfs metadata for the node, when it was discoverable.
    pub info: Option<HidrawDeviceInfo>,
    /// Matching `devices/*.toml` descriptor, when the VID/PID is known.
    pub descriptor: Option<MouseDescriptor>,
    /// The live HID++ device facade.
    pub device: HidppDevice<HidrawTransport>,
}

fn select_auto(
    discovered: &[HidrawDeviceInfo],
    registry: Option<&DeviceRegistry>,
) -> Result<HidrawDeviceInfo, String> {
    let candidates: Vec<HidrawDeviceInfo> = discovered
        .iter()
        .filter(|info| info.vendor_id == LOGITECH_VID && info.is_hidpp)
        .cloned()
        .collect();
    if candidates.is_empty() {
        return Err(
            "no Logitech HID++ hidraw device found; run `lxhub devices` or pass --device <PATH>"
                .into(),
        );
    }
    let accessible: Vec<HidrawDeviceInfo> = candidates
        .iter()
        .filter(|info| info.accessible)
        .cloned()
        .collect();
    if accessible.is_empty() {
        let paths = candidates
            .iter()
            .map(|info| info.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "HID++ device(s) found ({paths}) but not accessible; check permissions"
        ));
    }
    // Prefer a node whose VID/PID maps to a known model descriptor.
    if let Some(registry) = registry
        && let Some(matched) = accessible
            .iter()
            .find(|info| !registry.lookup(info.vendor_id, info.product_id).is_empty())
    {
        return Ok(matched.clone());
    }
    Ok(accessible[0].clone())
}

/// Opens the requested hidraw node (or auto-selects a Logitech HID++ node),
/// matches it against the device registry, and performs HID++ feature discovery.
pub fn open_device(device_arg: Option<&Path>) -> Result<OpenDevice, String> {
    let registry = DeviceRegistry::load_default().ok();
    let discovered = discover_devices();

    let info = match device_arg {
        Some(path) => discovered.into_iter().find(|info| info.path == path),
        None => Some(select_auto(&discovered, registry.as_ref())?),
    };

    let path = match (&info, device_arg) {
        (Some(info), _) => info.path.clone(),
        (None, Some(path)) => path.to_path_buf(),
        (None, None) => return Err("no device selected".into()),
    };

    let descriptor = info.as_ref().and_then(|info| {
        let registry = registry.as_ref()?;
        registry
            .lookup(info.vendor_id, info.product_id)
            .into_iter()
            .next()
            .map(|lookup| lookup.device.clone())
    });

    let transport = HidrawTransport::open(&path)
        .map_err(|err| format!("failed to open {}: {err}", path.display()))?;
    let device = HidppDevice::open(transport, DEVICE_INDEX_DIRECT)
        .map_err(|err| format!("HID++ handshake failed on {}: {err}", path.display()))?;

    Ok(OpenDevice {
        info,
        descriptor,
        device,
    })
}

/// Resolves onboard profile parameters as `(profile_format, sector_size,
/// profile_count)` from the hardware descriptor, falling back to the model
/// descriptor when the feature is unavailable.
pub fn profile_params(opened: &mut OpenDevice) -> Result<(u8, u16, u8), String> {
    if let Ok(desc) = opened.device.profiles_desc() {
        return Ok((desc.profile_format, desc.sector_size, desc.profile_count));
    }
    if let Some(descriptor) = &opened.descriptor {
        return Ok((
            descriptor.profile_format,
            descriptor.sector_size,
            descriptor.onboard_profiles,
        ));
    }
    Err("onboard profile descriptor is unavailable on this device".into())
}

/// Profile sector IDs from the hardware directory, falling back to sectors
/// `0x0001..=profile_count` when the directory is empty or erased.
pub fn profile_sectors(
    opened: &mut OpenDevice,
    sector_size: u16,
    profile_count: u8,
) -> Result<Vec<u16>, String> {
    let sectors = OnboardProfiles::profile_sectors(opened.device.client_mut(), sector_size)
        .map_err(|err| format!("failed to read profile directory: {err}"))?;
    if sectors.is_empty() {
        Ok((1..=profile_count).map(u16::from).collect())
    } else {
        Ok(sectors)
    }
}

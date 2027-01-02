//! Physical input listener for macro recording, Button Spy and trigger markers.
//!
//! When macro triggers are active, the listener grabs only Logitech
//! `/dev/input/event*` keyboard nodes whose `EV_KEY` bitmap can emit one of
//! the active marker keys. Physical pointer nodes (`EV_REL` /
//! `INPUT_PROP_POINTER`) are never grabbed, so desktop input settings stay in
//! effect. Swallowed markers trigger macros; every other key event from the
//! grabbed node is forwarded through a keyboard-only virtual uinput proxy
//! (`EV_KEY`, no relative axes and no pointer property). If grabbing or the
//! proxy is unavailable it falls back to passive capture and reports the
//! concrete permission/device problem.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(target_os = "linux")]
use std::os::unix::io::AsRawFd;

#[cfg(target_os = "linux")]
use lxhub_daemon::evdev::device_capabilities;
use lxhub_daemon::evdev::{
    CapturedInput, InputCapabilities, InputCapture, decode_input_events, device_name,
    open_input_capture_filtered,
};
use lxhub_daemon::uinput::DeviceKind;

/// The trigger proxy only needs keyboard events; declaring `EV_REL` or
/// `INPUT_PROP_POINTER` would make the desktop classify it as a pointer and
/// drop the physical mouse's per-device acceleration profile.
const PROXY_KIND: DeviceKind = DeviceKind::Keyboard;

/// Shared set of reserved evdev key codes currently mapped to macros.
pub type TriggerKeys = Arc<RwLock<HashSet<u16>>>;

/// Snapshot of input listener capabilities for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenerStatus {
    pub available: bool,
    pub devices: usize,
    pub denied: usize,
    pub permission_denied: bool,
    pub message: Option<String>,
    pub grab_active: bool,
    pub trigger_error: Option<String>,
}

/// Event emitted by the listener thread.
#[derive(Debug, Clone)]
pub enum ListenerEvent {
    Input(CapturedInput),
    Trigger { key_code: u16, pressed: bool },
    /// Global emergency-stop chord (Ctrl+Alt+Shift+F12) was pressed.
    KillSwitch,
    Status(ListenerStatus),
}

/// Global kill-switch shortcut advertised in the UI and tray.
pub const KILL_SWITCH_SHORTCUT: &str = "Ctrl+Alt+Shift+F12";
/// Linux evdev codes for the kill-switch chord.
pub const KILL_SWITCH_KEYS: [u16; 4] = [29, 56, 42, 88]; // Ctrl, Alt, Shift, F12

/// Edge detector for the kill-switch chord across raw evdev key events.
///
/// Fires once when all four chord keys are held and re-arms only after the
/// chord is released, so holding the shortcut never repeats the stop.
#[derive(Debug, Default)]
pub struct KillSwitchState {
    pressed: HashSet<u16>,
    fired: bool,
}

impl KillSwitchState {
    pub fn feed(&mut self, code: u16, value: i32) -> bool {
        if !KILL_SWITCH_KEYS.contains(&code) {
            return false;
        }
        match value {
            1 => {
                self.pressed.insert(code);
            }
            0 => {
                self.pressed.remove(&code);
            }
            _ => return false,
        }
        let chord = KILL_SWITCH_KEYS.iter().all(|key| self.pressed.contains(key));
        if chord {
            if !self.fired {
                self.fired = true;
                return true;
            }
        } else {
            self.fired = false;
        }
        false
    }
}

/// Returns true for any device identity belonging to LX-Hub-Next's own
/// virtual uinput devices (name prefix, vendor/product id or
/// `/sys/devices/virtual/input` path).
pub fn is_virtual_device_identity(name: Option<&str>, sysfs_target: Option<&str>) -> bool {
    lxhub_daemon::evdev::is_virtual_input_identity(name, None, None, sysfs_target)
}

impl ListenerStatus {
    pub fn from_capture(capture: &InputCapture) -> Self {
        let denied = capture
            .errors()
            .iter()
            .filter(|error| error.permission_denied)
            .count();
        let available = capture.is_available();
        let message = if available {
            None
        } else if capture.device_count() == 0 {
            capture
                .errors()
                .first()
                .map(|error| format!("{}: {}", error.path, error.message))
                .or_else(|| Some("No readable /dev/input/event* devices found".into()))
        } else {
            None
        };
        Self {
            available,
            devices: capture.device_count(),
            denied,
            permission_denied: denied > 0,
            message,
            grab_active: false,
            trigger_error: None,
        }
    }
}

struct WatchedDevice {
    file: File,
    grabbed: bool,
}

#[derive(Default)]
struct CapturePermissions {
    denied: usize,
    permission_denied: bool,
    message: Option<String>,
}

/// Runs the listener until `stop` is set.
pub fn run_listener(
    send: Arc<dyn Fn(ListenerEvent) + Send + Sync>,
    stop: Arc<AtomicBool>,
    trigger_keys: TriggerKeys,
) {
    let mut devices: Vec<WatchedDevice> = Vec::new();
    let mut uinput: Option<lxhub_daemon::uinput::UinputDevice> = None;
    let mut last_keys: HashSet<u16> = HashSet::new();
    let mut last_signature: Option<Vec<String>> = None;
    let mut last_status: Option<ListenerStatus> = None;
    let mut next_scan = Instant::now();
    let mut force_rebuild = false;
    let mut grab_active = false;
    let mut trigger_error: Option<String> = None;
    let mut permissions = CapturePermissions::default();
    let mut kill_state = KillSwitchState::default();

    while !stop.load(Ordering::Relaxed) {
        let keys = trigger_keys
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let keys_changed = keys != last_keys;
        let mut rebuild = keys_changed || force_rebuild;
        if !rebuild && Instant::now() >= next_scan {
            let signature = physical_event_signature();
            if last_signature.as_deref() != Some(signature.as_slice()) {
                rebuild = true;
            }
            next_scan = Instant::now() + Duration::from_millis(1500);
        }
        if rebuild {
            last_keys = keys.clone();
            force_rebuild = false;
            rebuild_devices(
                &keys,
                &mut devices,
                &mut uinput,
                &mut grab_active,
                &mut trigger_error,
                &mut permissions,
            );
            last_signature = Some(physical_event_signature());
            let status = current_status(
                &devices,
                &keys,
                grab_active,
                trigger_error.clone(),
                &permissions,
            );
            if last_status.as_ref() != Some(&status) {
                send(ListenerEvent::Status(status.clone()));
                last_status = Some(status);
            }
            next_scan = Instant::now() + Duration::from_millis(1500);
        }

        if devices.is_empty() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        #[cfg(target_os = "linux")]
        {
            let mut fds: Vec<libc::pollfd> = devices
                .iter()
                .map(|device| libc::pollfd {
                    fd: device.file.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                })
                .collect();
            let rc = unsafe {
                libc::poll(
                    fds.as_mut_ptr(),
                    fds.len() as libc::nfds_t,
                    50,
                )
            };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::Interrupted {
                    std::thread::sleep(Duration::from_millis(50));
                }
                continue;
            }
            if rc == 0 {
                continue;
            }
            let mut rebuild_needed = false;
            for (index, device) in devices.iter_mut().enumerate() {
                if fds[index].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP) == 0 {
                    continue;
                }
                let mut chunk = [0u8; 24 * 64];
                let mut forward: Vec<(u16, u16, i32)> = Vec::new();
                let proxy_kind = uinput.as_ref().map(|proxy| proxy.kind());
                loop {
                    match device.file.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            let record_size = std::mem::size_of::<libc::input_event>();
                            for record in chunk[..n].chunks_exact(record_size) {
                                let dispatched = dispatch_event_record(
                                    record,
                                    device.grabbed,
                                    &keys,
                                    proxy_kind,
                                    &mut kill_state,
                                );
                                if dispatched.kill_switch {
                                    send(ListenerEvent::KillSwitch);
                                }
                                if let Some((key_code, pressed)) = dispatched.trigger {
                                    send(ListenerEvent::Trigger { key_code, pressed });
                                }
                                for input in dispatched.inputs {
                                    send(ListenerEvent::Input(input));
                                }
                                forward.extend(dispatched.forwarded);
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => {
                            rebuild_needed = true;
                            break;
                        }
                    }
                }
                if !forward.is_empty()
                    && let Some(proxy) = uinput.as_mut()
                    && let Err(err) = proxy.emit_raw(&forward)
                {
                    trigger_error = Some(format!("Could not forward grabbed input: {err}"));
                    rebuild_needed = true;
                }
                if rebuild_needed {
                    break;
                }
            }
            if rebuild_needed {
                drop(devices.drain(..));
                uinput = None;
                grab_active = false;
                force_rebuild = true;
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (&mut grab_active, &mut trigger_error);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn current_status(
    devices: &[WatchedDevice],
    keys: &HashSet<u16>,
    grab_active: bool,
    trigger_error: Option<String>,
    permissions: &CapturePermissions,
) -> ListenerStatus {
    let count = devices.len();
    let message = if count == 0 {
        permissions
            .message
            .clone()
            .or_else(|| Some("No readable /dev/input/event* devices found".into()))
    } else {
        None
    };
    let trigger_error = if !keys.is_empty() && !grab_active {
        trigger_error.or_else(|| {
            Some(
                "Macro triggers need read/write access to the Logitech /dev/input/event* nodes and /dev/uinput (install the LX-Hub-Next udev rules and re-plug the mouse)."
                    .into(),
            )
        })
    } else {
        trigger_error
    };
    ListenerStatus {
        available: count > 0,
        devices: count,
        denied: permissions.denied,
        permission_denied: permissions.permission_denied,
        message,
        grab_active,
        trigger_error,
    }
}

/// Returns `true` when a node may be grabbed for keyboard macro markers.
///
/// Pointer nodes (relative axes or `INPUT_PROP_POINTER`) are never grabbed so
/// the desktop keeps applying their per-device acceleration settings. Other
/// nodes are only grabbed when their `EV_KEY` bitmap can emit at least one of
/// the currently configured trigger key codes.
fn node_can_emit_trigger(capabilities: &InputCapabilities, keys: &HashSet<u16>) -> bool {
    !keys.is_empty()
        && !capabilities.is_pointer_device()
        && keys.iter().any(|code| capabilities.supports_key(*code))
}

fn select_trigger_paths(
    candidates: impl IntoIterator<Item = (String, InputCapabilities)>,
    keys: &HashSet<u16>,
) -> Vec<String> {
    candidates
        .into_iter()
        .filter(|(_, capabilities)| node_can_emit_trigger(capabilities, keys))
        .map(|(path, _)| path)
        .collect()
}

/// Grabs only the selected trigger nodes from the already-scanned candidates.
///
/// Nodes that were not selected (for example the physical pointer) are simply
/// dropped; they stay available to the desktop and passive capture.
fn grab_selected_nodes<G>(
    selected: &[String],
    opened: Vec<(String, File, InputCapabilities)>,
    mut grab: G,
    devices: &mut Vec<WatchedDevice>,
    skip_paths: &mut Vec<String>,
    trigger_error: &mut Option<String>,
) where
    G: FnMut(&str, &File) -> std::io::Result<()>,
{
    for (path, file, _) in opened {
        if !selected.iter().any(|selected_path| selected_path == &path) {
            continue;
        }
        match grab(&path, &file) {
            Ok(()) => {
                skip_paths.push(path);
                devices.push(WatchedDevice {
                    file,
                    grabbed: true,
                });
            }
            Err(err) => {
                *trigger_error = Some(format!("Could not grab {} for macro triggers: {err}", path));
            }
        }
    }
}

/// Result of interpreting one raw `input_event` record from a watched node.
#[derive(Default)]
struct DispatchedRecord {
    kill_switch: bool,
    trigger: Option<(u16, bool)>,
    inputs: Vec<CapturedInput>,
    forwarded: Vec<(u16, u16, i32)>,
}

/// Decodes one raw evdev record: feeds the kill-switch chord, swallows marker
/// keys pressed on a grabbed node, reports passive recorder input and
/// forwards non-marker events to the proxy when its kind declares that event
/// type.
#[cfg(target_os = "linux")]
fn dispatch_event_record(
    record: &[u8],
    grabbed: bool,
    keys: &HashSet<u16>,
    proxy_kind: Option<DeviceKind>,
    kill_state: &mut KillSwitchState,
) -> DispatchedRecord {
    let ev = unsafe { std::ptr::read_unaligned(record.as_ptr().cast::<libc::input_event>()) };
    let ev_type = ev.type_ as u16;
    let mut out = DispatchedRecord::default();
    if ev_type == lxhub_daemon::evdev::EV_KEY && kill_state.feed(ev.code, ev.value) {
        out.kill_switch = true;
    }
    let is_marker_key =
        grabbed && ev_type == lxhub_daemon::evdev::EV_KEY && keys.contains(&ev.code);
    if is_marker_key {
        if ev.value == 1 || ev.value == 0 {
            out.trigger = Some((ev.code, ev.value == 1));
        }
        return out;
    }
    out.inputs = decode_input_events(record);
    if grabbed
        && let Some(kind) = proxy_kind
        && kind.accepts_forwarded_event(ev_type)
    {
        out.forwarded.push((ev_type, ev.code, ev.value));
    }
    out
}

fn rebuild_devices(
    keys: &HashSet<u16>,
    devices: &mut Vec<WatchedDevice>,
    uinput: &mut Option<lxhub_daemon::uinput::UinputDevice>,
    grab_active: &mut bool,
    trigger_error: &mut Option<String>,
    permissions: &mut CapturePermissions,
) {
    devices.clear();
    *uinput = None;
    *grab_active = false;
    *trigger_error = None;

    let mut skip_paths: Vec<String> = Vec::new();
    #[cfg(target_os = "linux")]
    {
        if !keys.is_empty() {
            let mut opened: Vec<(String, File, InputCapabilities)> = Vec::new();
            for path in logitech_event_paths() {
                match open_device(&path) {
                    Ok(file) => {
                        if let Some(capabilities) = device_capabilities(&file) {
                            opened.push((path, file, capabilities));
                        }
                    }
                    Err(err) => {
                        *trigger_error = Some(format!("Could not open {}: {err}", path));
                    }
                }
            }
            let selected = select_trigger_paths(
                opened
                    .iter()
                    .map(|(path, _, capabilities)| (path.clone(), capabilities.clone())),
                keys,
            );
            if !selected.is_empty() {
                match lxhub_daemon::uinput::UinputDevice::create_with_kind(
                    lxhub_daemon::uinput::PROXY_DEVICE_NAME,
                    PROXY_KIND,
                ) {
                    Ok(proxy) => {
                        *uinput = Some(proxy);
                    }
                    Err(err) => {
                        *trigger_error = Some(format!(
                            "Macro trigger proxy could not create a virtual input device: {err}"
                        ));
                    }
                }
                if uinput.is_some() {
                    grab_selected_nodes(
                        &selected,
                        opened,
                        |_, file| {
                            let fd = file.as_raw_fd();
                            let rc = unsafe { libc::ioctl(fd, EVIOCGRAB, 1i32) };
                            if rc >= 0 {
                                Ok(())
                            } else {
                                Err(std::io::Error::last_os_error())
                            }
                        },
                        devices,
                        &mut skip_paths,
                        trigger_error,
                    );
                }
            }
        }
    }
    if !devices.iter().any(|device| device.grabbed) {
        // Never hold a grab without the proxy; otherwise the mouse would stop
        // moving. Fall back to passive capture for recording/Spy.
        for device in devices.drain(..) {
            release_grab(&device.file);
        }
        skip_paths.clear();
        *uinput = None;
    }
    *grab_active = devices.iter().any(|device| device.grabbed);

    // Passive capture for every remaining readable event node; skip our own
    // grabbed proxy targets and any LX-Hub-Next virtual devices.
    let capture = open_input_capture_filtered(&skip_paths, true);
    // `InputCapture` owns the files; we only inspect its status here and then
    // reopen passive devices in our own pollable list.
    let status = ListenerStatus::from_capture(&capture);
    permissions.denied = status.denied;
    permissions.permission_denied = status.permission_denied;
    permissions.message = status.message.clone();
    if let Some(message) = status.message
        && trigger_error.is_none()
        && keys.is_empty()
    {
        *trigger_error = Some(message);
    }
    drop(capture);

    #[cfg(target_os = "linux")]
    {
        for path in passive_event_paths(&skip_paths) {
            if let Ok(file) = open_qemu_passive(&path) {
                if let Some(name) = device_name(&file)
                    && is_virtual_device_identity(Some(&name), None)
                {
                    continue;
                }
                devices.push(WatchedDevice {
                    file,
                    grabbed: false,
                });
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn event_path_is_virtual(path: &str) -> bool {
    let Some(event_name) = std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
    else {
        return false;
    };
    let device_link = format!("/sys/class/input/{event_name}/device");
    let target = std::fs::canonicalize(&device_link)
        .ok()
        .map(|path| path.to_string_lossy().into_owned());
    let name = std::fs::read_to_string(format!("/sys/class/input/{event_name}/device/name")).ok();
    is_virtual_device_identity(name.as_deref(), target.as_deref())
}

#[cfg(target_os = "linux")]
fn physical_event_signature() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("event") {
                continue;
            }
            let path = format!("/dev/input/{name}");
            if event_path_is_virtual(&path) {
                continue;
            }
            out.push(path);
        }
    }
    out.sort();
    out
}

#[cfg(not(target_os = "linux"))]
fn physical_event_signature() -> Vec<String> {
    Vec::new()
}

fn release_grab(file: &File) {
    #[cfg(target_os = "linux")]
    {
        let _ = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB, 0i32) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    pub const EVIOCGRAB: libc::c_ulong = 0x4004_4590;

    pub fn open_device(path: &str) -> std::io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
    }

    pub fn open_qemu_passive(path: &str) -> std::io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
    }

    /// Collects event nodes belonging to Logitech physical input devices.
    pub fn logitech_event_paths() -> Vec<String> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/class/input") else {
            return out;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("input") {
                continue;
            }
            let dir = entry.path();
            let vendor = std::fs::read_to_string(dir.join("id/vendor"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if vendor != "046d" {
                continue;
            }
            let device_name = std::fs::read_to_string(dir.join("name")).unwrap_or_default();
            let canonical_dir = std::fs::canonicalize(&dir)
                .ok()
                .map(|path| path.to_string_lossy().into_owned());
            if is_virtual_device_identity(Some(&device_name), canonical_dir.as_deref()) {
                continue;
            }
            let Ok(children) = std::fs::read_dir(&dir) else {
                continue;
            };
            for child in children.flatten() {
                let event = child.file_name().to_string_lossy().into_owned();
                if event.starts_with("event") {
                    out.push(format!("/dev/input/{event}"));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Lists readable event nodes excluding grabbed paths and LX-Hub virtual devices.
    pub fn passive_event_paths(skip: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/dev/input") else {
            return out;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("event") {
                continue;
            }
            let path = format!("/dev/input/{name}");
            if skip.iter().any(|skip| skip == &path) {
                continue;
            }
            if event_path_is_virtual(&path) {
                continue;
            }
            out.push(path);
        }
        out.sort();
        out
    }
}

#[cfg(target_os = "linux")]
use linux::*;

/// Convenience for non-Linux compilation paths and tests.
#[allow(dead_code)]
pub fn trigger_key_map(keys: &HashSet<u16>) -> HashMap<u16, bool> {
    keys.iter().map(|key| (*key, true)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn listener_status_reports_passive_devices() {
        let capture = open_input_capture_filtered(&[], true);
        let status = ListenerStatus::from_capture(&capture);
        assert_eq!(status.devices, capture.device_count());
        assert_eq!(status.available, capture.is_available());
        assert!(!status.grab_active);
    }

    #[test]
    fn stop_flag_prevents_listener_from_looping() {
        let stop = Arc::new(AtomicBool::new(true));
        let keys: TriggerKeys = Arc::new(RwLock::new(HashSet::new()));
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = events.clone();
        let send = Arc::new(move |event: ListenerEvent| {
            captured.lock().unwrap().push(format!("{event:?}"));
        });
        run_listener(send, stop, keys);
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn virtual_uinput_devices_are_ignored_by_name_and_sysfs_path() {
        assert!(is_virtual_device_identity(
            Some("LX-Hub-Next Macro Input"),
            None
        ));
        assert!(is_virtual_device_identity(
            Some("LX-Hub-Next Virtual Input"),
            Some("/sys/devices/virtual/input/input42")
        ));
        assert!(is_virtual_device_identity(
            Some("Some Renamed Device"),
            Some("/sys/devices/virtual/input/input43")
        ));
        assert!(!is_virtual_device_identity(
            Some("Logitech G502 X PLUS"),
            Some("/sys/devices/pci0000:00/0000:00:14.0/usb1/1-8/input/input25")
        ));
        assert!(!is_virtual_device_identity(None, None));
    }

    #[test]
    fn kill_switch_chord_fires_once_and_rearms_after_release() {
        let mut state = KillSwitchState::default();
        assert!(!state.feed(29, 1)); // Ctrl
        assert!(!state.feed(56, 1)); // Alt
        assert!(!state.feed(42, 1)); // Shift
        assert!(state.feed(88, 1)); // F12 -> fires
        assert!(!state.feed(88, 2)); // repeat does not fire again
        assert!(!state.feed(88, 1)); // still held
        assert!(!state.feed(88, 0)); // release re-arms
        assert!(state.feed(88, 1)); // pressing again fires a new stop
    }

    fn key_bitmap(codes: &[u16]) -> Vec<u8> {
        let mut bitmap = vec![0u8; 96];
        for code in codes {
            let index = usize::from(*code) / 8;
            let bit = usize::from(*code) % 8;
            bitmap[index] |= 1 << bit;
        }
        bitmap
    }

    #[test]
    fn pointer_node_is_not_grabbed_while_keyboard_marker_node_is_selected() {
        // G502 X exposes two Logitech event nodes: a pointer (EV_REL +
        // INPUT_PROP_POINTER + mouse buttons) and a keyboard interface that
        // emits the reserved trigger markers.
        let pointer = InputCapabilities {
            key_bits: key_bitmap(&[0x110, 0x111, 0x112, 0x113, 0x114, 0x115, 0x116, 0x117]),
            relative_axes: true,
            pointer: true,
        };
        let keyboard = InputCapabilities {
            key_bits: key_bitmap(&[30, 31, 164, 192]),
            relative_axes: false,
            pointer: false,
        };
        let mut keys = HashSet::new();
        keys.insert(192); // KEY_F22, marker for Primary button 10 (DPI Up)

        assert!(!node_can_emit_trigger(&pointer, &keys));
        assert!(node_can_emit_trigger(&keyboard, &keys));
        let candidates = vec![
            ("/dev/input/event10".to_string(), pointer.clone()),
            ("/dev/input/event11".to_string(), keyboard.clone()),
        ];
        let selected = select_trigger_paths(candidates, &keys);
        assert_eq!(selected, vec!["/dev/input/event11".to_string()]);

        // Exercise the grab step with the same candidate set: only the
        // keyboard node reaches the grab callback; the pointer is untouched.
        let opened = vec![
            (
                "/dev/input/event10".to_string(),
                File::open("/dev/null").unwrap(),
                pointer,
            ),
            (
                "/dev/input/event11".to_string(),
                File::open("/dev/null").unwrap(),
                keyboard,
            ),
        ];
        let mut grabbed_paths = Vec::new();
        let mut devices = Vec::new();
        let mut skip_paths = Vec::new();
        let mut trigger_error = None;
        grab_selected_nodes(
            &selected,
            opened,
            |path, _file| {
                grabbed_paths.push(path.to_string());
                Ok(())
            },
            &mut devices,
            &mut skip_paths,
            &mut trigger_error,
        );
        assert_eq!(
            grabbed_paths,
            vec!["/dev/input/event11".to_string()],
            "pointer node must never be grabbed"
        );
        assert_eq!(skip_paths, vec!["/dev/input/event11".to_string()]);
        assert_eq!(devices.len(), 1);
        assert!(devices[0].grabbed);
        assert_eq!(trigger_error, None);
    }

    #[test]
    fn macro_trigger_proxy_is_keyboard_only_without_pointer_axes() {
        assert_eq!(PROXY_KIND, DeviceKind::Keyboard);
        assert_eq!(PROXY_KIND.event_types(), &[lxhub_daemon::evdev::EV_KEY]);
        assert!(PROXY_KIND.relative_axes().is_empty());
        assert!(!PROXY_KIND.declares_pointer_property());
        assert!(
            !PROXY_KIND
                .event_types()
                .contains(&lxhub_daemon::evdev::EV_REL),
            "proxy must not declare EV_REL"
        );
    }

    #[cfg(target_os = "linux")]
    fn raw_input_event(ev_type: u16, code: u16, value: i32) -> Vec<u8> {
        let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
        ev.type_ = ev_type;
        ev.code = code;
        ev.value = value;
        unsafe {
            std::slice::from_raw_parts(
                (&ev as *const libc::input_event).cast::<u8>(),
                std::mem::size_of::<libc::input_event>(),
            )
            .to_vec()
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn marker_trigger_is_detected_and_other_keys_are_forwarded() {
        use lxhub_daemon::evdev::{EV_KEY, EV_REL, EV_SYN};

        let mut keys = HashSet::new();
        keys.insert(192); // KEY_F22 marker
        let mut kill_state = KillSwitchState::default();

        // Marker press/release on the grabbed keyboard node: reported as a
        // trigger and swallowed (not decoded as recorder input, not forwarded).
        for (value, pressed) in [(1, true), (0, false)] {
            let record = raw_input_event(EV_KEY, 192, value);
            let out =
                dispatch_event_record(&record, true, &keys, Some(PROXY_KIND), &mut kill_state);
            assert_eq!(out.trigger, Some((192, pressed)));
            assert!(out.inputs.is_empty());
            assert!(out.forwarded.is_empty());
            assert!(!out.kill_switch);
        }

        // Regular and media keys are forwarded to the keyboard proxy and also
        // visible to passive capture.
        for code in [30u16, 164] {
            let record = raw_input_event(EV_KEY, code, 1);
            let out =
                dispatch_event_record(&record, true, &keys, Some(PROXY_KIND), &mut kill_state);
            assert_eq!(out.trigger, None);
            assert_eq!(out.inputs.len(), 1);
            assert_eq!(out.forwarded, vec![(EV_KEY, code, 1)]);
        }

        let syn = raw_input_event(EV_SYN, 0, 0);
        let out = dispatch_event_record(&syn, true, &keys, Some(PROXY_KIND), &mut kill_state);
        assert_eq!(out.forwarded, vec![(EV_SYN, 0, 0)]);

        // A keyboard-only proxy must never receive relative axes.
        let rel = raw_input_event(EV_REL, 0x00, 5);
        let out = dispatch_event_record(&rel, true, &keys, Some(PROXY_KIND), &mut kill_state);
        assert!(out.forwarded.is_empty());

        // A passive (non-grabbed) pointer node is captured but never forwarded.
        let passive = raw_input_event(EV_KEY, 30, 1);
        let out = dispatch_event_record(&passive, false, &keys, None, &mut kill_state);
        assert_eq!(out.inputs.len(), 1);
        assert!(out.forwarded.is_empty());
    }
}

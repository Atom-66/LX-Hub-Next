//! Pure mapping from LX-Hub button/macro actions to Linux input events.
//!
//! Event type/code values follow the public Linux `input-event-codes.h` ABI.

use std::io::Read;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::os::unix::io::AsRawFd;

use lxhub_core::{ButtonAction, Key, KeyboardBinding, MediaKey, MouseAction};

use crate::hid::hid_usage_to_evdev;
use crate::uinput::{VIRTUAL_PREFIX, VIRTUAL_PRODUCT, VIRTUAL_VENDOR};

/// `EV_SYN`: synchronization event type.
pub const EV_SYN: u16 = 0x00;
/// `EV_KEY`: key/button event type.
pub const EV_KEY: u16 = 0x01;
/// `EV_REL`: relative axis event type.
pub const EV_REL: u16 = 0x02;
/// `SYN_REPORT`: end-of-event-packet code.
pub const SYN_REPORT: u16 = 0x00;
/// `REL_HWHEEL`: horizontal scroll relative axis.
pub const REL_HWHEEL: u16 = 0x06;
/// `REL_WHEEL`: vertical scroll relative axis.
pub const REL_WHEEL: u16 = 0x08;

const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_SIDE: u16 = 0x113;
const BTN_EXTRA: u16 = 0x114;

const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTALT: u16 = 56;
const KEY_LEFTMETA: u16 = 125;

/// A single Linux input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
    pub ev_type: u16,
    pub code: u16,
    pub value: i32,
}

impl InputEvent {
    /// Creates a key/button event.
    pub const fn key(code: u16, value: i32) -> Self {
        Self {
            ev_type: EV_KEY,
            code,
            value,
        }
    }

    /// Creates a relative-axis event.
    pub const fn rel(code: u16, value: i32) -> Self {
        Self {
            ev_type: EV_REL,
            code,
            value,
        }
    }

    /// Creates a packet-sync event.
    pub const fn syn() -> Self {
        Self {
            ev_type: EV_SYN,
            code: SYN_REPORT,
            value: 0,
        }
    }
}

/// One planned macro step: zero or more events followed by a delay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedStep {
    pub events: Vec<InputEvent>,
    pub delay_ms: u16,
}

/// evdev capabilities relevant when deciding whether an input node may emit
/// macro trigger keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InputCapabilities {
    /// `EVIOCGBIT(EV_KEY, ...)` bitmap, one bit per Linux key/button code.
    pub key_bits: Vec<u8>,
    /// `true` when the node declares relative axes (`EV_REL`), like a mouse.
    pub relative_axes: bool,
    /// `true` when `INPUT_PROP_POINTER` is set.
    pub pointer: bool,
}

impl InputCapabilities {
    /// Returns `true` when the node's `EV_KEY` bitmap advertises `code`.
    pub fn supports_key(&self, code: u16) -> bool {
        key_bitmap_contains(&self.key_bits, code)
    }

    /// Pointer-like nodes (relative axes or `INPUT_PROP_POINTER`) must keep
    /// being handled by the desktop input stack with their per-device settings.
    pub fn is_pointer_device(&self) -> bool {
        self.relative_axes || self.pointer
    }
}

/// Tests one bit of an `EVIOCGBIT(EV_KEY, ...)` bitmap.
pub fn key_bitmap_contains(bitmap: &[u8], code: u16) -> bool {
    let index = usize::from(code) / 8;
    let bit = usize::from(code) % 8;
    bitmap
        .get(index)
        .is_some_and(|byte| byte & (1u8 << bit) != 0)
}

/// Reads the capability bitmap of an opened `/dev/input/event*` node.
///
/// Returns `None` when the key bitmap cannot be queried; callers treat such a
/// node as ineligible for grabbing.
#[cfg(target_os = "linux")]
pub fn device_capabilities(file: &std::fs::File) -> Option<InputCapabilities> {
    const KEY_MAX_CODE: usize = 0x2ff;
    const KEY_BITMAP_LEN: usize = (KEY_MAX_CODE + 8) / 8;
    // _IOC(_IOC_READ, 'E', 0x20 + ev, len) with the Linux evdev ABI.
    const EVIOCGBIT_EV_KEY: libc::c_ulong = 0x8060_4521; // len 96
    const EVIOCGBIT_EV_REL: libc::c_ulong = 0x8008_4522; // len 8
    const EVIOCGPROP: libc::c_ulong = 0x8008_4509; // len 8
    let fd = file.as_raw_fd();

    let mut key_bits = vec![0u8; KEY_BITMAP_LEN];
    let rc = unsafe {
        libc::ioctl(
            fd,
            EVIOCGBIT_EV_KEY,
            key_bits.as_mut_ptr().cast::<libc::c_char>(),
        )
    };
    if rc < 0 {
        return None;
    }

    let mut rel_bits = [0u8; 8];
    let rel_rc = unsafe {
        libc::ioctl(
            fd,
            EVIOCGBIT_EV_REL,
            rel_bits.as_mut_ptr().cast::<libc::c_char>(),
        )
    };
    let relative_axes = rel_rc >= 0 && rel_bits.iter().any(|byte| *byte != 0);

    let mut prop_bits = [0u8; 8];
    let prop_rc = unsafe {
        libc::ioctl(
            fd,
            EVIOCGPROP,
            prop_bits.as_mut_ptr().cast::<libc::c_char>(),
        )
    };
    let pointer = prop_rc >= 0 && (prop_bits[0] & 0x01 != 0);

    Some(InputCapabilities {
        key_bits,
        relative_axes,
        pointer,
    })
}

fn click(code: u16) -> Vec<InputEvent> {
    vec![
        InputEvent::key(code, 1),
        InputEvent::syn(),
        InputEvent::key(code, 0),
        InputEvent::syn(),
    ]
}

fn media_key_evdev(key: MediaKey) -> u16 {
    match key {
        MediaKey::PlayPause => 164,
        MediaKey::Stop => 166,
        MediaKey::Next => 163,
        MediaKey::Previous => 165,
        MediaKey::VolumeUp => 115,
        MediaKey::VolumeDown => 114,
        MediaKey::Mute => 113,
    }
}

fn mouse_action_events(action: MouseAction) -> Vec<InputEvent> {
    match action {
        MouseAction::Left => click(BTN_LEFT),
        MouseAction::Right => click(BTN_RIGHT),
        MouseAction::Middle => click(BTN_MIDDLE),
        MouseAction::Back => click(BTN_SIDE),
        MouseAction::Forward => click(BTN_EXTRA),
        MouseAction::ScrollUp => vec![InputEvent::rel(REL_WHEEL, 1), InputEvent::syn()],
        MouseAction::ScrollDown => vec![InputEvent::rel(REL_WHEEL, -1), InputEvent::syn()],
        MouseAction::ScrollLeft => vec![InputEvent::rel(REL_HWHEEL, -1), InputEvent::syn()],
        MouseAction::ScrollRight => vec![InputEvent::rel(REL_HWHEEL, 1), InputEvent::syn()],
        // DPI, profile and scroll-mode changes are handled at the device level,
        // never synthesised through uinput.
        MouseAction::DpiUp
        | MouseAction::DpiDown
        | MouseAction::DpiCycle
        | MouseAction::DpiShift
        | MouseAction::ProfileCycleUp
        | MouseAction::ProfileCycleDown
        | MouseAction::ScrollModeToggle => Vec::new(),
    }
}

/// Converts a keyboard key into its Linux evdev keycode, if mappable.
pub fn key_to_evdev(key: Key) -> Option<u16> {
    let code = match key {
        Key::A => 30,
        Key::B => 48,
        Key::C => 46,
        Key::D => 32,
        Key::E => 18,
        Key::F => 33,
        Key::G => 34,
        Key::H => 35,
        Key::I => 23,
        Key::J => 36,
        Key::K => 37,
        Key::L => 38,
        Key::M => 50,
        Key::N => 49,
        Key::O => 24,
        Key::P => 25,
        Key::Q => 16,
        Key::R => 19,
        Key::S => 31,
        Key::T => 20,
        Key::U => 22,
        Key::V => 47,
        Key::W => 17,
        Key::X => 45,
        Key::Y => 21,
        Key::Z => 44,
        Key::Num0 => 11,
        Key::Num1 => 2,
        Key::Num2 => 3,
        Key::Num3 => 4,
        Key::Num4 => 5,
        Key::Num5 => 6,
        Key::Num6 => 7,
        Key::Num7 => 8,
        Key::Num8 => 9,
        Key::Num9 => 10,
        Key::F1 => 59,
        Key::F2 => 60,
        Key::F3 => 61,
        Key::F4 => 62,
        Key::F5 => 63,
        Key::F6 => 64,
        Key::F7 => 65,
        Key::F8 => 66,
        Key::F9 => 67,
        Key::F10 => 68,
        Key::F11 => 87,
        Key::F12 => 88,
        Key::F13 => 183,
        Key::F14 => 184,
        Key::F15 => 185,
        Key::F16 => 186,
        Key::F17 => 187,
        Key::F18 => 188,
        Key::F19 => 189,
        Key::F20 => 190,
        Key::F21 => 191,
        Key::F22 => 192,
        Key::F23 => 193,
        Key::F24 => 194,
        Key::Space => 57,
        Key::Enter => 28,
        Key::Backspace => 14,
        Key::Escape => 1,
        Key::Tab => 15,
        Key::CapsLock => 58,
        Key::LeftCtrl => KEY_LEFTCTRL,
        Key::RightCtrl => 97,
        Key::LeftShift => KEY_LEFTSHIFT,
        Key::RightShift => 54,
        Key::LeftAlt => KEY_LEFTALT,
        Key::RightAlt => 100,
        Key::LeftGui => KEY_LEFTMETA,
        Key::RightGui => 126,
        Key::ArrowUp => 103,
        Key::ArrowDown => 108,
        Key::ArrowLeft => 105,
        Key::ArrowRight => 106,
        Key::Home => 102,
        Key::End => 107,
        Key::PageUp => 104,
        Key::PageDown => 109,
        Key::Insert => 110,
        Key::Delete => 111,
        Key::PrintScreen => 99,
        Key::ScrollLock => 70,
        Key::Pause => 119,
        Key::Raw(usage) => return hid_usage_to_evdev(usage),
    };
    Some(code)
}

/// Public wrapper mapping a domain key to its Linux evdev keycode.
pub fn key_code(key: Key) -> Option<u16> {
    key_to_evdev(key)
}

/// Events for pressing a keyboard binding (modifiers down, key down, sync).
///
/// Used by recorded Key Down steps and by sequence phases where a key stays
/// held across other actions until a matching Key Up step.
pub fn binding_down_events(binding: KeyboardBinding) -> Vec<InputEvent> {
    let Some(code) = key_to_evdev(binding.key) else {
        return Vec::new();
    };
    let mods = binding.modifiers;
    let mut events = Vec::new();
    if mods.ctrl {
        events.push(InputEvent::key(KEY_LEFTCTRL, 1));
    }
    if mods.shift {
        events.push(InputEvent::key(KEY_LEFTSHIFT, 1));
    }
    if mods.alt {
        events.push(InputEvent::key(KEY_LEFTALT, 1));
    }
    if mods.gui {
        events.push(InputEvent::key(KEY_LEFTMETA, 1));
    }
    events.push(InputEvent::key(code, 1));
    events.push(InputEvent::syn());
    events
}

/// Events for releasing a keyboard binding (key up, modifiers up, sync).
pub fn binding_up_events(binding: KeyboardBinding) -> Vec<InputEvent> {
    let Some(code) = key_to_evdev(binding.key) else {
        return Vec::new();
    };
    let mods = binding.modifiers;
    let mut events = Vec::new();
    events.push(InputEvent::key(code, 0));
    if mods.gui {
        events.push(InputEvent::key(KEY_LEFTMETA, 0));
    }
    if mods.alt {
        events.push(InputEvent::key(KEY_LEFTALT, 0));
    }
    if mods.shift {
        events.push(InputEvent::key(KEY_LEFTSHIFT, 0));
    }
    if mods.ctrl {
        events.push(InputEvent::key(KEY_LEFTCTRL, 0));
    }
    events.push(InputEvent::syn());
    events
}

fn keyboard_events(binding: KeyboardBinding) -> Vec<InputEvent> {
    let Some(code) = key_to_evdev(binding.key) else {
        return Vec::new();
    };
    let mods = binding.modifiers;
    let mut active = Vec::new();
    if mods.ctrl {
        active.push(KEY_LEFTCTRL);
    }
    if mods.shift {
        active.push(KEY_LEFTSHIFT);
    }
    if mods.alt {
        active.push(KEY_LEFTALT);
    }
    if mods.gui {
        active.push(KEY_LEFTMETA);
    }

    let mut events = Vec::with_capacity(active.len() * 2 + 3);
    for modifier in &active {
        events.push(InputEvent::key(*modifier, 1));
    }
    events.push(InputEvent::key(code, 1));
    events.push(InputEvent::syn());
    events.push(InputEvent::key(code, 0));
    for modifier in active.iter().rev() {
        events.push(InputEvent::key(*modifier, 0));
    }
    events.push(InputEvent::syn());
    events
}

const NAMED_KEYS: &[Key] = &[
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::H,
    Key::I,
    Key::J,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::O,
    Key::P,
    Key::Q,
    Key::R,
    Key::S,
    Key::T,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
    Key::F13,
    Key::F14,
    Key::F15,
    Key::F16,
    Key::F17,
    Key::F18,
    Key::F19,
    Key::F20,
    Key::F21,
    Key::F22,
    Key::F23,
    Key::F24,
    Key::Space,
    Key::Enter,
    Key::Backspace,
    Key::Escape,
    Key::Tab,
    Key::CapsLock,
    Key::LeftCtrl,
    Key::RightCtrl,
    Key::LeftShift,
    Key::RightShift,
    Key::LeftAlt,
    Key::RightAlt,
    Key::LeftGui,
    Key::RightGui,
    Key::ArrowUp,
    Key::ArrowDown,
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
    Key::Insert,
    Key::Delete,
    Key::PrintScreen,
    Key::ScrollLock,
    Key::Pause,
];

/// Converts a Linux evdev keycode back into a `Key`, preferring a named
/// variant and falling back to the HID usage accepted by `Key::Raw`.
pub fn evdev_to_key(code: u16) -> Option<Key> {
    if let Some(key) = NAMED_KEYS
        .iter()
        .copied()
        .find(|key| key_to_evdev(*key) == Some(code))
    {
        return Some(key);
    }
    (0x04..=0xE7u16)
        .find(|usage| crate::hid::hid_usage_to_evdev(*usage) == Some(code))
        .map(Key::Raw)
}

/// Maps a Linux mouse-button code to the matching injectable mouse action.
pub fn mouse_action_from_evdev(code: u16) -> Option<MouseAction> {
    Some(match code {
        BTN_LEFT => MouseAction::Left,
        BTN_RIGHT => MouseAction::Right,
        BTN_MIDDLE => MouseAction::Middle,
        BTN_SIDE => MouseAction::Back,
        BTN_EXTRA => MouseAction::Forward,
        _ => return None,
    })
}

/// Converts a single (non-macro) action into input events.
///
/// Nested macro references and internal device actions emit no events here.
pub fn action_events(action: &ButtonAction) -> Vec<InputEvent> {
    match action {
        ButtonAction::Disabled | ButtonAction::GShift => Vec::new(),
        ButtonAction::Mouse(mouse) => mouse_action_events(*mouse),
        ButtonAction::Media(key) => click(media_key_evdev(*key)),
        ButtonAction::Keyboard(binding) => keyboard_events(*binding),
        ButtonAction::Macro(_) => Vec::new(),
    }
}

/// One failure while opening an input event node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDeviceError {
    pub path: String,
    pub permission_denied: bool,
    pub message: String,
}

/// A passive, timestamped input event read from `/dev/input/event*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapturedInput {
    pub timestamp_ms: u64,
    pub kind: CapturedInputKind,
}

/// The subset of input events the recorder and Button Spy care about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapturedInputKind {
    Key { code: u16, state: i32 },
    Relative { code: u16, value: i32 },
}

/// Open input event devices plus any nodes that could not be opened.
///
/// Opening is best-effort and non-blocking. The GUI turns this into capability
/// status instead of treating an inaccessible `/dev/input` as fatal.
pub struct InputCapture {
    devices: Vec<InputDevice>,
    errors: Vec<InputDeviceError>,
}

impl InputCapture {
    /// Number of event devices that were opened successfully.
    pub fn device_count(&self) -> usize {
        self.devices.len()
    }

    /// Nodes that could not be opened.
    pub fn errors(&self) -> &[InputDeviceError] {
        &self.errors
    }

    /// Whether at least one event device is readable.
    pub fn is_available(&self) -> bool {
        !self.devices.is_empty()
    }

    /// Waits up to `timeout_ms` for any device to become readable.
    pub fn wait(&self, timeout_ms: i32) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            if self.devices.is_empty() {
                return Ok(());
            }
            let mut fds: Vec<libc::pollfd> = self
                .devices
                .iter()
                .map(|device| libc::pollfd {
                    fd: device.file.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                })
                .collect();
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::Interrupted {
                    return Err(format!("poll /dev/input: {err}"));
                }
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = timeout_ms;
            Ok(())
        }
    }

    /// Drains currently available records from every open device.
    pub fn drain(&mut self) -> Result<Vec<CapturedInput>, String> {
        let mut out = Vec::new();
        for device in &mut self.devices {
            let mut buf = [0u8; 24 * 64];
            loop {
                match device.file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => out.extend(decode_input_events(&buf[..n])),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(err) => {
                        return Err(format!("read {}: {err}", device.path));
                    }
                }
            }
        }
        Ok(out)
    }
}

struct InputDevice {
    path: String,
    file: std::fs::File,
}

/// Returns true when an input device belongs to LX-Hub-Next's own virtual
/// uinput devices, checked by identity (name prefix or vendor/product pair) and
/// by sysfs path. Used to make sure macro/listener capture can never consume
/// injected events and trigger a macro recursively.
pub fn is_virtual_input_identity(
    name: Option<&str>,
    vendor: Option<u16>,
    product: Option<u16>,
    sysfs_target: Option<&str>,
) -> bool {
    let by_name = name.is_some_and(|value| {
        value
            .trim_start()
            .starts_with(VIRTUAL_PREFIX)
    });
    let by_vendor_product = vendor == Some(VIRTUAL_VENDOR) && product == Some(VIRTUAL_PRODUCT);
    let by_sysfs = sysfs_target.is_some_and(|target| {
        target.contains("/devices/virtual/input/") || target.contains("/virtual/input/")
    });
    by_name || by_vendor_product || by_sysfs
}

/// Canonical sysfs device target for an `/dev/input/eventN` path.
pub fn event_sysfs_target(path: &Path) -> Option<String> {
    let event_name = path.file_name()?.to_str()?;
    let device_link = format!("/sys/class/input/{event_name}/device");
    std::fs::canonicalize(device_link)
        .ok()
        .map(|target| target.to_string_lossy().into_owned())
}

/// Opens every readable `/dev/input/event*` node without grabbing it.
pub fn open_input_capture() -> InputCapture {
    open_input_capture_filtered(&[], true)
}

/// Opens readable `/dev/input/event*` nodes, skipping `skip_paths` and any
/// virtual device created by LX-Hub-Next when `skip_virtual` is set.
///
/// Virtual devices are rejected by name prefix, vendor/product id and sysfs
/// path so injected macro events can never feed back into capture even if a
/// device is renamed or a name lookup is unavailable.
pub fn open_input_capture_filtered(skip_paths: &[String], skip_virtual: bool) -> InputCapture {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;

        let mut devices = Vec::new();
        let mut errors = Vec::new();
        let mut paths = Vec::new();
        match std::fs::read_dir("/dev/input") {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("event") {
                        let path = entry.path();
                        if skip_paths.iter().any(|skip| skip == &path.display().to_string()) {
                            continue;
                        }
                        paths.push(path);
                    }
                }
            }
            Err(err) => {
                errors.push(InputDeviceError {
                    path: "/dev/input".into(),
                    permission_denied: err.kind() == std::io::ErrorKind::PermissionDenied,
                    message: format!("open /dev/input: {err}"),
                });
            }
        }
        paths.sort();
        for path in paths {
            let display = path.display().to_string();
            match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
            {
                Ok(file) => {
                    if skip_virtual {
                        let name = device_name(&file);
                        let (vendor, product) = device_vendor_product(&file);
                        let target = event_sysfs_target(&path);
                        if is_virtual_input_identity(
                            name.as_deref(),
                            vendor,
                            product,
                            target.as_deref(),
                        ) {
                            continue;
                        }
                    }
                    devices.push(InputDevice {
                        path: display,
                        file,
                    })
                }
                Err(err) => errors.push(InputDeviceError {
                    path: display,
                    permission_denied: err.kind() == std::io::ErrorKind::PermissionDenied,
                    message: err.to_string(),
                }),
            }
        }
        InputCapture { devices, errors }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (skip_paths, skip_virtual);
        InputCapture {
            devices: Vec::new(),
            errors: vec![InputDeviceError {
                path: "/dev/input".into(),
                permission_denied: false,
                message: "input capture is only available on Linux".into(),
            }],
        }
    }
}

/// Reads the evdev vendor/product id through `EVIOCGID`.
#[cfg(target_os = "linux")]
fn device_vendor_product(file: &std::fs::File) -> (Option<u16>, Option<u16>) {
    const EVIOCGID: libc::c_ulong = 0x8008_4502;
    let mut buffer = [0u8; 8];
    let rc = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            EVIOCGID,
            buffer.as_mut_ptr().cast::<libc::c_char>(),
        )
    };
    if rc < 0 {
        return (None, None);
    }
    let vendor = u16::from_le_bytes([buffer[2], buffer[3]]);
    let product = u16::from_le_bytes([buffer[4], buffer[5]]);
    (Some(vendor), Some(product))
}

/// Reads the evdev device name through `EVIOCGNAME`.
#[cfg(target_os = "linux")]
pub fn device_name(file: &std::fs::File) -> Option<String> {
    use std::os::unix::io::AsRawFd;
    const EVIOCGNAME_128: libc::c_ulong = 0x8080_4506;
    let mut buffer = [0u8; 128];
    let rc = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            EVIOCGNAME_128,
            buffer.as_mut_ptr().cast::<libc::c_char>(),
        )
    };
    if rc < 0 {
        return None;
    }
    let len = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    Some(String::from_utf8_lossy(&buffer[..len]).into_owned())
}

/// Reads the evdev device name for `path` without keeping the node open.
#[cfg(target_os = "linux")]
pub fn device_name_at(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    device_name(&file)
}

/// Decodes raw `input_event` records into timestamped key/relative events.
pub fn decode_input_events(bytes: &[u8]) -> Vec<CapturedInput> {
    #[cfg(target_os = "linux")]
    {
        let record = std::mem::size_of::<libc::input_event>();
        if record == 0 {
            return Vec::new();
        }
        bytes
            .chunks_exact(record)
            .filter_map(|chunk| {
                // SAFETY: `input_event` is plain-old-data and `chunk` is aligned-
                // independent because it is read unaligned.
                let ev =
                    unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast::<libc::input_event>()) };
                let kind = match ev.type_ as u16 {
                    EV_KEY => CapturedInputKind::Key {
                        code: ev.code,
                        state: ev.value,
                    },
                    EV_REL if ev.code == REL_WHEEL || ev.code == REL_HWHEEL => {
                        CapturedInputKind::Relative {
                            code: ev.code,
                            value: ev.value,
                        }
                    }
                    _ => return None,
                };
                let timestamp_ms = (ev.time.tv_sec.max(0) as u64)
                    .saturating_mul(1000)
                    .saturating_add((ev.time.tv_usec.max(0) as u64) / 1000);
                Some(CapturedInput { timestamp_ms, kind })
            })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = bytes;
        Vec::new()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod capture_tests {
    use super::*;

    fn raw_event(ev_type: u16, code: u16, value: i32, sec: i64, usec: i64) -> Vec<u8> {
        let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
        ev.type_ = ev_type;
        ev.code = code;
        ev.value = value;
        ev.time.tv_sec = sec;
        ev.time.tv_usec = usec;
        unsafe {
            std::slice::from_raw_parts(
                (&ev as *const libc::input_event).cast::<u8>(),
                std::mem::size_of::<libc::input_event>(),
            )
            .to_vec()
        }
    }

    #[test]
    fn reverse_lookup_prefers_named_keys_and_mouse_buttons() {
        assert_eq!(evdev_to_key(30), Some(lxhub_core::Key::A));
        assert_eq!(evdev_to_key(28), Some(lxhub_core::Key::Enter));
        assert_eq!(evdev_to_key(0xFFFF), None);
        assert_eq!(
            mouse_action_from_evdev(BTN_SIDE),
            Some(lxhub_core::MouseAction::Back)
        );
        assert_eq!(mouse_action_from_evdev(0x130), None);
    }

    #[test]
    fn virtual_input_identity_matches_name_vendor_product_and_sysfs() {
        assert!(is_virtual_input_identity(
            Some("LX-Hub-Next Macro Input"),
            None,
            None,
            None
        ));
        assert!(is_virtual_input_identity(
            None,
            Some(VIRTUAL_VENDOR),
            Some(VIRTUAL_PRODUCT),
            None
        ));
        assert!(is_virtual_input_identity(
            Some("Renamed device"),
            None,
            None,
            Some("/sys/devices/virtual/input/input44")
        ));
        assert!(!is_virtual_input_identity(
            Some("Logitech G502 X"),
            Some(0x046d),
            Some(0xc548),
            Some("/sys/devices/pci0000:00/0000:00:14.0/usb1/1-8/input/input25")
        ));
        assert!(!is_virtual_input_identity(
            Some("Other device"),
            Some(VIRTUAL_VENDOR),
            Some(0x9999),
            None
        ));
        assert!(!is_virtual_input_identity(None, None, None, None));
    }

    #[test]
    fn key_bitmap_helpers_match_evdev_bit_layout() {
        let mut bitmap = vec![0u8; 96];
        bitmap[30 / 8] |= 1 << (30 % 8); // KEY_A
        bitmap[192 / 8] |= 1 << (192 % 8); // KEY_F22 marker
        assert!(key_bitmap_contains(&bitmap, 30));
        assert!(key_bitmap_contains(&bitmap, 192));
        assert!(!key_bitmap_contains(&bitmap, 31));
        assert!(!key_bitmap_contains(&bitmap, 0x2ff));

        let keyboard = InputCapabilities {
            key_bits: bitmap,
            relative_axes: false,
            pointer: false,
        };
        assert!(!keyboard.is_pointer_device());
        let pointer = InputCapabilities {
            key_bits: vec![0u8; 96],
            relative_axes: true,
            pointer: false,
        };
        assert!(pointer.is_pointer_device());
        let prop_pointer = InputCapabilities {
            key_bits: vec![0u8; 96],
            relative_axes: false,
            pointer: true,
        };
        assert!(prop_pointer.is_pointer_device());
    }

    #[test]
    fn mouse_button_clicks_use_linux_btn_codes_with_down_and_up() {
        for (action, expected) in [
            (MouseAction::Left, 0x110u16),
            (MouseAction::Right, 0x111),
            (MouseAction::Middle, 0x112),
        ] {
            let events = mouse_action_events(action);
            assert_eq!(events.len(), 4);
            assert_eq!(events[0], InputEvent::key(expected, 1));
            assert_eq!(events[1], InputEvent::syn());
            assert_eq!(events[2], InputEvent::key(expected, 0));
            assert_eq!(events[3], InputEvent::syn());
        }
    }

    #[test]
    fn decodes_key_and_relative_records_with_timestamps() {
        let mut bytes = raw_event(EV_KEY, 30, 1, 12, 345_000);
        bytes.extend(raw_event(EV_REL, REL_WHEEL, -1, 13, 0));
        bytes.extend(raw_event(EV_SYN, SYN_REPORT, 0, 13, 0));
        let decoded = decode_input_events(&bytes);
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].timestamp_ms, 12_345);
        assert_eq!(
            decoded[0].kind,
            CapturedInputKind::Key { code: 30, state: 1 }
        );
        assert_eq!(
            decoded[1].kind,
            CapturedInputKind::Relative {
                code: REL_WHEEL,
                value: -1
            }
        );
    }
}

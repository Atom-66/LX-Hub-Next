//! Pure mapping from LX-Hub button/macro actions to Linux input events.
//!
//! Event type/code values follow the public Linux `input-event-codes.h` ABI.

use lxhub_core::{ButtonAction, Key, KeyboardBinding, MediaKey, MouseAction};

use crate::hid::hid_usage_to_evdev;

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

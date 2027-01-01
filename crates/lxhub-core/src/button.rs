//! Button action domain model: mouse buttons, keyboard bindings, media keys,
//! G-Shift, and macros.

use serde::{Deserialize, Serialize};

/// A keyboard key. Covers the common keys; `Raw` carries a HID usage code for
/// anything not enumerated here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    Space,
    Enter,
    Backspace,
    Escape,
    Tab,
    CapsLock,
    LeftCtrl,
    RightCtrl,
    LeftShift,
    RightShift,
    LeftAlt,
    RightAlt,
    LeftGui,
    RightGui,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    PrintScreen,
    ScrollLock,
    Pause,
    /// A raw HID keyboard usage code.
    Raw(u16),
}

/// Modifier state for a keyboard binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub gui: bool,
}

impl KeyModifiers {
    pub const NONE: KeyModifiers = KeyModifiers {
        ctrl: false,
        shift: false,
        alt: false,
        gui: false,
    };

    pub const fn new(ctrl: bool, shift: bool, alt: bool, gui: bool) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            gui,
        }
    }
}

impl Default for KeyModifiers {
    fn default() -> Self {
        Self::NONE
    }
}

/// A key press together with its modifier state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyboardBinding {
    pub modifiers: KeyModifiers,
    pub key: Key,
}

impl KeyboardBinding {
    pub const fn new(modifiers: KeyModifiers, key: Key) -> Self {
        Self { modifiers, key }
    }
}

impl Default for KeyboardBinding {
    fn default() -> Self {
        Self {
            modifiers: KeyModifiers::NONE,
            key: Key::Space,
        }
    }
}

/// A mouse-level action that can be assigned to a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseAction {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    DpiUp,
    DpiDown,
    DpiCycle,
    DpiShift,
    /// Activate the next onboard profile.
    ProfileCycleUp,
    /// Activate the previous onboard profile.
    ProfileCycleDown,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
    ScrollModeToggle,
}

/// A media / consumer-control action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKey {
    PlayPause,
    Stop,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
}

/// One step of a macro: an action plus a delay before the next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroEvent {
    pub action: ButtonAction,
    pub delay_ms: u16,
}

impl MacroEvent {
    pub const fn new(action: ButtonAction, delay_ms: u16) -> Self {
        Self { action, delay_ms }
    }
}

/// A named macro made of a sequence of timed actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Macro {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub events: Vec<MacroEvent>,
}

/// A button binding. `Macro` references a macro by its `id` from the macro
/// library rather than inlining it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonAction {
    /// No action assigned.
    #[default]
    Disabled,
    Mouse(MouseAction),
    Keyboard(KeyboardBinding),
    Media(MediaKey),
    /// Activates the G-Shift layer so the next press uses its shifted binding.
    GShift,
    /// Reference to a macro by id.
    Macro(String),
}

/// Maps a physical button (1-based, user-facing numbering) to an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonAssignment {
    pub button: u8,
    pub action: ButtonAction,
}

impl ButtonAssignment {
    pub const fn new(button: u8, action: ButtonAction) -> Self {
        Self { button, action }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_serializes_snake_case() {
        let json = serde_json::to_string(&Key::ArrowUp).unwrap();
        assert_eq!(json, "\"arrow_up\"");
        let key: Key = serde_json::from_str(&json).unwrap();
        assert_eq!(key, Key::ArrowUp);
    }

    #[test]
    fn button_action_round_trips_all_variants() {
        let cases = vec![
            ButtonAction::Disabled,
            ButtonAction::Mouse(MouseAction::DpiUp),
            ButtonAction::Mouse(MouseAction::ProfileCycleUp),
            ButtonAction::Mouse(MouseAction::ProfileCycleDown),
            ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::new(true, false, false, true),
                Key::ArrowRight,
            )),
            ButtonAction::Media(MediaKey::VolumeUp),
            ButtonAction::GShift,
            ButtonAction::Macro("my-macro".to_string()),
        ];

        for action in cases {
            let json = serde_json::to_string(&action).unwrap();
            let back: ButtonAction = serde_json::from_str(&json).unwrap();
            assert_eq!(back, action);
        }
    }

    #[test]
    fn macro_round_trips() {
        let mac = Macro {
            id: "fire".to_string(),
            name: "Rapid fire".to_string(),
            events: vec![MacroEvent::new(ButtonAction::Mouse(MouseAction::Left), 20)],
        };
        let json = serde_json::to_string(&mac).unwrap();
        let back: Macro = serde_json::from_str(&json).unwrap();
        assert_eq!(back, mac);
    }

    #[test]
    fn default_button_action_is_disabled() {
        assert_eq!(ButtonAction::default(), ButtonAction::Disabled);
    }
}

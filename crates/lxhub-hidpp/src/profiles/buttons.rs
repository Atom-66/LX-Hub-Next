//! Encoding/decoding of onboard-profile button bindings (4 bytes each).
//!
//! Byte 0 selects the binding family: `0x00` macro, `0x80` HID action,
//! `0x90` special/function action, `0xFF` disabled. HID mouse bindings use a
//! big-endian button bitmask (bit 0 = left, bit 1 = right, ...), keyboard
//! bindings carry a modifier byte plus a USB HID key usage, and consumer
//! bindings carry a big-endian HID consumer usage.

use lxhub_core::{ButtonAction, KeyboardBinding, MediaKey, MouseAction};

use crate::profiles::keys::{byte_to_modifiers, key_from_usage, key_to_usage, modifiers_to_byte};

pub const DISABLED: [u8; 4] = [0xFF; 4];

const TYPE_MACRO: u8 = 0x00;
const TYPE_HID: u8 = 0x80;
const TYPE_SPECIAL: u8 = 0x90;

const HID_MOUSE: u8 = 0x01;
const HID_KEYBOARD: u8 = 0x02;
const HID_CONSUMER: u8 = 0x03;

const SPECIAL_TILT_LEFT: u8 = 0x01;
const SPECIAL_TILT_RIGHT: u8 = 0x02;
const SPECIAL_NEXT_DPI: u8 = 0x03;
const SPECIAL_PREV_DPI: u8 = 0x04;
const SPECIAL_CYCLE_DPI: u8 = 0x05;
const SPECIAL_SHIFT_DPI: u8 = 0x07;
const SPECIAL_NEXT_PROFILE: u8 = 0x08;
const SPECIAL_PREV_PROFILE: u8 = 0x09;
const SPECIAL_G_SHIFT: u8 = 0x0B;
const SPECIAL_MODE_SWITCH: u8 = 0x0E;
const SPECIAL_SCROLL_DOWN: u8 = 0x10;
const SPECIAL_SCROLL_UP: u8 = 0x11;

const MOUSE_LEFT: u16 = 0x0001;
const MOUSE_RIGHT: u16 = 0x0002;
const MOUSE_MIDDLE: u16 = 0x0004;
const MOUSE_BACK: u16 = 0x0008;
const MOUSE_FORWARD: u16 = 0x0010;
const MOUSE_SCROLL_LEFT: u16 = 0x0040;
const MOUSE_SCROLL_RIGHT: u16 = 0x0080;

const MEDIA_PLAY_PAUSE: u16 = 0x00CD;
const MEDIA_STOP: u16 = 0x00B7;
const MEDIA_NEXT: u16 = 0x00B5;
const MEDIA_PREVIOUS: u16 = 0x00B6;
const MEDIA_VOLUME_UP: u16 = 0x00E9;
const MEDIA_VOLUME_DOWN: u16 = 0x00EA;
const MEDIA_MUTE: u16 = 0x00E2;

fn special(id: u8) -> [u8; 4] {
    [TYPE_SPECIAL, id, 0x00, 0x00]
}

fn mouse_button(mask: u16) -> [u8; 4] {
    [TYPE_HID, HID_MOUSE, (mask >> 8) as u8, mask as u8]
}

fn media_usage(media: MediaKey) -> u16 {
    match media {
        MediaKey::PlayPause => MEDIA_PLAY_PAUSE,
        MediaKey::Stop => MEDIA_STOP,
        MediaKey::Next => MEDIA_NEXT,
        MediaKey::Previous => MEDIA_PREVIOUS,
        MediaKey::VolumeUp => MEDIA_VOLUME_UP,
        MediaKey::VolumeDown => MEDIA_VOLUME_DOWN,
        MediaKey::Mute => MEDIA_MUTE,
    }
}

/// Encodes a button action into its 4-byte onboard binding.
///
/// `Macro` references a software macro library entry. Onboard memory cannot
/// store a software macro, so callers that know the slot should use
/// [`action_to_bytes_at`], which writes the reserved trigger marker key for the
/// `(layer, button)` slot. Calling this function directly preserves the old
/// disabled encoding.
pub fn action_to_bytes(action: &ButtonAction) -> [u8; 4] {
    match action {
        ButtonAction::Disabled | ButtonAction::Macro(_) => DISABLED,
        ButtonAction::GShift => special(SPECIAL_G_SHIFT),
        ButtonAction::Mouse(mouse) => match mouse {
            MouseAction::Left => mouse_button(MOUSE_LEFT),
            MouseAction::Right => mouse_button(MOUSE_RIGHT),
            MouseAction::Middle => mouse_button(MOUSE_MIDDLE),
            MouseAction::Back => mouse_button(MOUSE_BACK),
            MouseAction::Forward => mouse_button(MOUSE_FORWARD),
            MouseAction::ScrollLeft => special(SPECIAL_TILT_LEFT),
            MouseAction::ScrollRight => special(SPECIAL_TILT_RIGHT),
            MouseAction::ScrollUp => special(SPECIAL_SCROLL_UP),
            MouseAction::ScrollDown => special(SPECIAL_SCROLL_DOWN),
            MouseAction::DpiUp => special(SPECIAL_NEXT_DPI),
            MouseAction::DpiDown => special(SPECIAL_PREV_DPI),
            MouseAction::DpiCycle => special(SPECIAL_CYCLE_DPI),
            MouseAction::DpiShift => special(SPECIAL_SHIFT_DPI),
            MouseAction::ProfileCycleUp => special(SPECIAL_NEXT_PROFILE),
            MouseAction::ProfileCycleDown => special(SPECIAL_PREV_PROFILE),
            MouseAction::ScrollModeToggle => special(SPECIAL_MODE_SWITCH),
        },
        ButtonAction::Keyboard(binding) => {
            let usage = key_to_usage(binding.key) as u8;
            [
                TYPE_HID,
                HID_KEYBOARD,
                modifiers_to_byte(binding.modifiers),
                usage,
            ]
        }
        ButtonAction::Media(media) => {
            let usage = media_usage(*media);
            [TYPE_HID, HID_CONSUMER, (usage >> 8) as u8, usage as u8]
        }
    }
}

fn mouse_action(mask: u16) -> Option<ButtonAction> {
    if mask == 0 || mask & (mask - 1) != 0 {
        return None;
    }
    let action = match mask {
        MOUSE_LEFT => MouseAction::Left,
        MOUSE_RIGHT => MouseAction::Right,
        MOUSE_MIDDLE => MouseAction::Middle,
        MOUSE_BACK => MouseAction::Back,
        MOUSE_FORWARD => MouseAction::Forward,
        MOUSE_SCROLL_LEFT => MouseAction::ScrollLeft,
        MOUSE_SCROLL_RIGHT => MouseAction::ScrollRight,
        _ => return None,
    };
    Some(ButtonAction::Mouse(action))
}

fn media_action(usage: u16) -> Option<ButtonAction> {
    let media = match usage {
        MEDIA_PLAY_PAUSE => MediaKey::PlayPause,
        MEDIA_STOP => MediaKey::Stop,
        MEDIA_NEXT => MediaKey::Next,
        MEDIA_PREVIOUS => MediaKey::Previous,
        MEDIA_VOLUME_UP => MediaKey::VolumeUp,
        MEDIA_VOLUME_DOWN => MediaKey::VolumeDown,
        MEDIA_MUTE => MediaKey::Mute,
        _ => return None,
    };
    Some(ButtonAction::Media(media))
}

fn special_action(id: u8) -> Option<ButtonAction> {
    let action = match id {
        SPECIAL_TILT_LEFT => ButtonAction::Mouse(MouseAction::ScrollLeft),
        SPECIAL_TILT_RIGHT => ButtonAction::Mouse(MouseAction::ScrollRight),
        SPECIAL_NEXT_DPI => ButtonAction::Mouse(MouseAction::DpiUp),
        SPECIAL_PREV_DPI => ButtonAction::Mouse(MouseAction::DpiDown),
        SPECIAL_CYCLE_DPI => ButtonAction::Mouse(MouseAction::DpiCycle),
        SPECIAL_SHIFT_DPI => ButtonAction::Mouse(MouseAction::DpiShift),
        SPECIAL_NEXT_PROFILE => ButtonAction::Mouse(MouseAction::ProfileCycleUp),
        SPECIAL_PREV_PROFILE => ButtonAction::Mouse(MouseAction::ProfileCycleDown),
        SPECIAL_G_SHIFT => ButtonAction::GShift,
        SPECIAL_MODE_SWITCH => ButtonAction::Mouse(MouseAction::ScrollModeToggle),
        SPECIAL_SCROLL_DOWN => ButtonAction::Mouse(MouseAction::ScrollDown),
        SPECIAL_SCROLL_UP => ButtonAction::Mouse(MouseAction::ScrollUp),
        _ => return None,
    };
    Some(action)
}

/// Encodes a button action for a concrete physical slot and layer.
///
/// Software macros are written to onboard memory as a deterministic reserved
/// keyboard marker key (see `lxhub_core::macro_marker_binding`). The macro
/// runtime intercepts that marker and replays the saved macro through uinput.
pub fn action_to_bytes_at(action: &ButtonAction, button: u8, layer: u8) -> [u8; 4] {
    match action {
        ButtonAction::Macro(_) => match lxhub_core::macro_marker_binding(button, layer) {
            Some(binding) => action_to_bytes(&ButtonAction::Keyboard(binding)),
            None => DISABLED,
        },
        other => action_to_bytes(other),
    }
}

/// Decodes a 4-byte onboard binding. Returns `None` for disabled, macro, or
/// unrecognised bindings.
pub fn action_from_bytes(bytes: [u8; 4]) -> Option<ButtonAction> {
    match bytes[0] {
        TYPE_MACRO => None,
        TYPE_SPECIAL => special_action(bytes[1]),
        TYPE_HID => match bytes[1] {
            HID_MOUSE => mouse_action(u16::from_be_bytes([bytes[2], bytes[3]])),
            HID_KEYBOARD => Some(ButtonAction::Keyboard(KeyboardBinding::new(
                byte_to_modifiers(bytes[2]),
                key_from_usage(u16::from(bytes[3])),
            ))),
            HID_CONSUMER => media_action(u16::from_be_bytes([bytes[2], bytes[3]])),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{Key, KeyModifiers};

    #[test]
    fn round_trips_supported_actions() {
        let actions = vec![
            ButtonAction::Mouse(MouseAction::Left),
            ButtonAction::Mouse(MouseAction::Back),
            ButtonAction::Mouse(MouseAction::DpiUp),
            ButtonAction::Mouse(MouseAction::ProfileCycleUp),
            ButtonAction::Mouse(MouseAction::ProfileCycleDown),
            ButtonAction::Mouse(MouseAction::ScrollUp),
            ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::new(true, true, false, false),
                Key::C,
            )),
            ButtonAction::Media(MediaKey::VolumeUp),
            ButtonAction::GShift,
        ];
        for action in actions {
            let raw = action_to_bytes(&action);
            assert_eq!(action_from_bytes(raw), Some(action));
        }
    }

    #[test]
    fn layouts_match_protocol() {
        assert_eq!(
            action_to_bytes(&ButtonAction::Mouse(MouseAction::Back)),
            [0x80, 0x01, 0x00, 0x08]
        );
        assert_eq!(
            action_to_bytes(&ButtonAction::GShift),
            [0x90, 0x0B, 0x00, 0x00]
        );
        assert_eq!(
            action_to_bytes(&ButtonAction::Mouse(MouseAction::ProfileCycleUp)),
            [0x90, 0x08, 0x00, 0x00]
        );
        assert_eq!(
            action_to_bytes(&ButtonAction::Mouse(MouseAction::ProfileCycleDown)),
            [0x90, 0x09, 0x00, 0x00]
        );
        assert_eq!(
            action_to_bytes(&ButtonAction::Keyboard(KeyboardBinding::new(
                KeyModifiers::new(true, false, false, false),
                Key::C
            ))),
            [0x80, 0x02, 0x01, 0x06]
        );
        assert_eq!(
            action_to_bytes(&ButtonAction::Media(MediaKey::PlayPause)),
            [0x80, 0x03, 0x00, 0xCD]
        );
    }

    #[test]
    fn keypad_shortcuts_encode_their_keypad_usage_not_digits() {
        let numpad_one = ButtonAction::Keyboard(KeyboardBinding::new(
            KeyModifiers::new(true, false, false, false),
            Key::Raw(0x59),
        ));
        assert_eq!(action_to_bytes(&numpad_one), [0x80, 0x02, 0x01, 0x59]);
        assert_eq!(action_from_bytes([0x80, 0x02, 0x01, 0x59]), Some(numpad_one));
        let digit_one = ButtonAction::Keyboard(KeyboardBinding::new(
            KeyModifiers::new(true, false, false, false),
            Key::Num1,
        ));
        assert_eq!(action_to_bytes(&digit_one), [0x80, 0x02, 0x01, 0x1E]);
        let numpad_enter = ButtonAction::Keyboard(KeyboardBinding::new(
            KeyModifiers::NONE,
            Key::Raw(0x58),
        ));
        assert_eq!(action_to_bytes(&numpad_enter), [0x80, 0x02, 0x00, 0x58]);
        assert_eq!(
            action_from_bytes([0x80, 0x02, 0x00, 0x58]),
            Some(numpad_enter)
        );
        let numpad_plus = ButtonAction::Keyboard(KeyboardBinding::new(
            KeyModifiers::NONE,
            Key::Raw(0x57),
        ));
        assert_eq!(action_to_bytes(&numpad_plus), [0x80, 0x02, 0x00, 0x57]);
    }

    #[test]
    fn macro_markers_round_trip_through_onboard_encoding() {
        for layer in 0..2u8 {
            for button in 1..=16u8 {
                let marker = lxhub_core::macro_marker_binding(button, layer).unwrap();
                let expected = ButtonAction::Keyboard(marker.clone());
                let raw = action_to_bytes_at(&ButtonAction::Macro("copy".into()), button, layer);
                assert_eq!(raw, action_to_bytes(&expected));
                let decoded = action_from_bytes(raw).expect("marker decodes");
                assert_eq!(decoded, expected, "button {button} layer {layer}");
                let ButtonAction::Keyboard(binding) = decoded else {
                    panic!("marker must decode as a keyboard binding");
                };
                assert_eq!(
                    lxhub_core::macro_marker_slot(&binding),
                    Some((layer, button))
                );
            }
        }
        // G502 X DPI Up (button 10, Primary layer) stores F22 (usage 0x71).
        assert_eq!(
            action_to_bytes_at(&ButtonAction::Macro("clicker".into()), 10, 0),
            [0x80, 0x02, 0x00, 0x71]
        );
    }

    #[test]
    fn macro_bindings_encode_reserved_trigger_markers_per_slot_and_layer() {
        for layer in 0..2u8 {
            for button in 1..=16u8 {
                let raw = action_to_bytes_at(
                    &ButtonAction::Macro("copy".into()),
                    button,
                    layer,
                );
                assert_eq!(raw[0], TYPE_HID);
                assert_eq!(raw[1], HID_KEYBOARD);
                assert_eq!(raw[2], 0);
                let usage = u16::from(raw[3]);
                let binding = KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(usage));
                assert_eq!(
                    lxhub_core::macro_marker_slot(&binding),
                    Some((layer, button))
                );
            }
        }
        // Regular keyboard shortcuts are never turned into markers.
        let shortcut = ButtonAction::Keyboard(KeyboardBinding::new(
            KeyModifiers::new(true, false, false, false),
            Key::C,
        ));
        assert_eq!(action_to_bytes_at(&shortcut, 3, 1), action_to_bytes(&shortcut));
    }

    #[test]
    fn disabled_macro_and_unknown_decode_to_none() {
        assert_eq!(action_from_bytes(DISABLED), None);
        assert_eq!(action_from_bytes([0x00, 0x00, 0x00, 0x10]), None);
        assert_eq!(action_from_bytes([0x90, 0x7F, 0x00, 0x00]), None);
        assert_eq!(action_to_bytes(&ButtonAction::Disabled), DISABLED);
    }
}

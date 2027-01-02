//! USB HID keyboard usage codes and modifier bits used by onboard profile
//! button bindings.

use lxhub_core::{Key, KeyModifiers};

const LETTERS: [Key; 26] = [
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
];

const DIGITS: [Key; 10] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
    Key::Num0,
];

const FUNCTION_KEYS: [Key; 24] = [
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
];

/// Maps a domain key to its USB HID keyboard usage code.
pub fn key_to_usage(key: Key) -> u16 {
    use Key::*;
    match key {
        A => 0x04,
        B => 0x05,
        C => 0x06,
        D => 0x07,
        E => 0x08,
        F => 0x09,
        G => 0x0A,
        H => 0x0B,
        I => 0x0C,
        J => 0x0D,
        K => 0x0E,
        L => 0x0F,
        M => 0x10,
        N => 0x11,
        O => 0x12,
        P => 0x13,
        Q => 0x14,
        R => 0x15,
        S => 0x16,
        T => 0x17,
        U => 0x18,
        V => 0x19,
        W => 0x1A,
        X => 0x1B,
        Y => 0x1C,
        Z => 0x1D,
        Num1 => 0x1E,
        Num2 => 0x1F,
        Num3 => 0x20,
        Num4 => 0x21,
        Num5 => 0x22,
        Num6 => 0x23,
        Num7 => 0x24,
        Num8 => 0x25,
        Num9 => 0x26,
        Num0 => 0x27,
        Enter => 0x28,
        Escape => 0x29,
        Backspace => 0x2A,
        Tab => 0x2B,
        Space => 0x2C,
        CapsLock => 0x39,
        F1 => 0x3A,
        F2 => 0x3B,
        F3 => 0x3C,
        F4 => 0x3D,
        F5 => 0x3E,
        F6 => 0x3F,
        F7 => 0x40,
        F8 => 0x41,
        F9 => 0x42,
        F10 => 0x43,
        F11 => 0x44,
        F12 => 0x45,
        PrintScreen => 0x46,
        ScrollLock => 0x47,
        Pause => 0x48,
        Insert => 0x49,
        Home => 0x4A,
        PageUp => 0x4B,
        Delete => 0x4C,
        End => 0x4D,
        PageDown => 0x4E,
        ArrowRight => 0x4F,
        ArrowLeft => 0x50,
        ArrowDown => 0x51,
        ArrowUp => 0x52,
        F13 => 0x68,
        F14 => 0x69,
        F15 => 0x6A,
        F16 => 0x6B,
        F17 => 0x6C,
        F18 => 0x6D,
        F19 => 0x6E,
        F20 => 0x6F,
        F21 => 0x70,
        F22 => 0x71,
        F23 => 0x72,
        F24 => 0x73,
        LeftCtrl => 0xE0,
        LeftShift => 0xE1,
        LeftAlt => 0xE2,
        LeftGui => 0xE3,
        RightCtrl => 0xE4,
        RightShift => 0xE5,
        RightAlt => 0xE6,
        RightGui => 0xE7,
        Raw(code) => code,
    }
}

/// Maps a USB HID keyboard usage code back to a domain key.
/// Unknown codes become [`Key::Raw`] so they survive a round trip.
pub fn key_from_usage(usage: u16) -> Key {
    match usage {
        0x04..=0x1D => LETTERS[(usage - 0x04) as usize],
        0x1E..=0x27 => DIGITS[(usage - 0x1E) as usize],
        0x28 => Key::Enter,
        0x29 => Key::Escape,
        0x2A => Key::Backspace,
        0x2B => Key::Tab,
        0x2C => Key::Space,
        0x39 => Key::CapsLock,
        0x3A..=0x45 => FUNCTION_KEYS[(usage - 0x3A) as usize],
        0x46 => Key::PrintScreen,
        0x47 => Key::ScrollLock,
        0x48 => Key::Pause,
        0x49 => Key::Insert,
        0x4A => Key::Home,
        0x4B => Key::PageUp,
        0x4C => Key::Delete,
        0x4D => Key::End,
        0x4E => Key::PageDown,
        0x4F => Key::ArrowRight,
        0x50 => Key::ArrowLeft,
        0x51 => Key::ArrowDown,
        0x52 => Key::ArrowUp,
        0x68..=0x73 => FUNCTION_KEYS[12 + (usage - 0x68) as usize],
        0xE0 => Key::LeftCtrl,
        0xE1 => Key::LeftShift,
        0xE2 => Key::LeftAlt,
        0xE3 => Key::LeftGui,
        0xE4 => Key::RightCtrl,
        0xE5 => Key::RightShift,
        0xE6 => Key::RightAlt,
        0xE7 => Key::RightGui,
        other => Key::Raw(other),
    }
}

/// Packs modifiers into the HID++ binding modifier byte
/// (bit0 ctrl, bit1 shift, bit2 alt, bit3 gui).
pub fn modifiers_to_byte(modifiers: KeyModifiers) -> u8 {
    u8::from(modifiers.ctrl)
        | (u8::from(modifiers.shift) << 1)
        | (u8::from(modifiers.alt) << 2)
        | (u8::from(modifiers.gui) << 3)
}

/// Unpacks the HID++ binding modifier byte.
pub fn byte_to_modifiers(byte: u8) -> KeyModifiers {
    KeyModifiers {
        ctrl: byte & 0x01 != 0,
        shift: byte & 0x02 != 0,
        alt: byte & 0x04 != 0,
        gui: byte & 0x08 != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::KeyModifiers;

    #[test]
    fn known_keys_round_trip() {
        let keys = [
            Key::A,
            Key::Z,
            Key::Num0,
            Key::Num9,
            Key::Enter,
            Key::Escape,
            Key::Space,
            Key::F1,
            Key::F12,
            Key::F13,
            Key::F24,
            Key::ArrowUp,
            Key::PageDown,
            Key::LeftGui,
            Key::RightGui,
            Key::Raw(0x65),
            Key::Raw(0x53),
            Key::Raw(0x54),
            Key::Raw(0x55),
            Key::Raw(0x56),
            Key::Raw(0x57),
            Key::Raw(0x58),
            Key::Raw(0x59),
            Key::Raw(0x60),
            Key::Raw(0x61),
            Key::Raw(0x62),
            Key::Raw(0x63),
            Key::Raw(0x67),
        ];
        for key in keys {
            let usage = key_to_usage(key);
            assert_eq!(key_from_usage(usage), key);
        }
    }

    #[test]
    fn numpad_usages_stay_distinct_from_top_row_keys() {
        assert_eq!(key_to_usage(Key::Raw(0x59)), 0x59); // Numpad 1
        assert_ne!(key_to_usage(Key::Raw(0x59)), key_to_usage(Key::Num1));
        assert_eq!(key_from_usage(0x59), Key::Raw(0x59));
        assert_eq!(key_from_usage(0x1E), Key::Num1);
        assert_eq!(key_to_usage(Key::Raw(0x58)), 0x58); // Numpad Enter
        assert_ne!(key_to_usage(Key::Raw(0x58)), key_to_usage(Key::Enter));
        assert_eq!(key_to_usage(Key::Raw(0x57)), 0x57); // Numpad +
        assert_eq!(key_to_usage(Key::Raw(0x63)), 0x63); // Numpad .
        assert_eq!(key_to_usage(Key::Raw(0x62)), 0x62); // Numpad 0
        assert_ne!(key_to_usage(Key::Raw(0x62)), key_to_usage(Key::Num0));
    }

    #[test]
    fn usable_codes_follow_hid_usage_table() {
        assert_eq!(key_to_usage(Key::A), 0x04);
        assert_eq!(key_to_usage(Key::Num1), 0x1E);
        assert_eq!(key_to_usage(Key::Num0), 0x27);
        assert_eq!(key_to_usage(Key::Space), 0x2C);
        assert_eq!(key_to_usage(Key::LeftCtrl), 0xE0);
        assert_eq!(key_from_usage(0x7E), Key::Raw(0x7E));
    }

    #[test]
    fn modifier_bits_round_trip() {
        let modifiers = KeyModifiers::new(true, true, false, true);
        let byte = modifiers_to_byte(modifiers);
        assert_eq!(byte, 0x0B);
        assert_eq!(byte_to_modifiers(byte), modifiers);
        assert_eq!(byte_to_modifiers(0), KeyModifiers::NONE);
    }
}

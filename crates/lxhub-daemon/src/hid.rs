//! Best-effort mapping from HID keyboard-usage codes (page 0x07) to Linux
//! evdev keycodes for `Key::Raw` bindings.

/// Converts a HID keyboard usage code into a Linux evdev keycode.
///
/// Unknown usages return `None` rather than guessing.
pub fn hid_usage_to_evdev(usage: u16) -> Option<u16> {
    #[rustfmt::skip]
    const LETTER_EVDEV: [u16; 26] = [
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50,
        49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44,
    ];
    match usage {
        0x04..=0x1D => Some(LETTER_EVDEV[(usage - 0x04) as usize]),
        0x1E..=0x27 => Some(usage - 0x1E + 2),
        0x28 => Some(28),
        0x29 => Some(1),
        0x2A => Some(14),
        0x2B => Some(15),
        0x2C => Some(57),
        0x2D => Some(12),
        0x2E => Some(13),
        0x2F => Some(26),
        0x30 => Some(27),
        0x31 => Some(43),
        0x33 => Some(39),
        0x34 => Some(40),
        0x35 => Some(41),
        0x36 => Some(51),
        0x37 => Some(52),
        0x38 => Some(53),
        0x39 => Some(58),
        0x3A..=0x43 => Some(59 + (usage - 0x3A)),
        0x44 => Some(87),
        0x45 => Some(88),
        0x46 => Some(99),
        0x47 => Some(70),
        0x48 => Some(119),
        0x49 => Some(110),
        0x4A => Some(102),
        0x4B => Some(104),
        0x4C => Some(111),
        0x4D => Some(107),
        0x4E => Some(109),
        0x4F => Some(106),
        0x50 => Some(105),
        0x51 => Some(108),
        0x52 => Some(103),
        0x53 => Some(69),
        0x54 => Some(98),
        0x55 => Some(55),
        0x56 => Some(74),
        0x57 => Some(78),
        0x58 => Some(96),
        0x59 => Some(79),
        0x5A => Some(80),
        0x5B => Some(81),
        0x5C => Some(75),
        0x5D => Some(76),
        0x5E => Some(77),
        0x5F => Some(71),
        0x60 => Some(72),
        0x61 => Some(73),
        0x62 => Some(82),
        0x63 => Some(83),
        0x65 => Some(127),
        0x67 => Some(117),
        0x68..=0x73 => Some(183 + (usage - 0x68)),
        0xE0 => Some(29),
        0xE1 => Some(42),
        0xE2 => Some(56),
        0xE3 => Some(125),
        0xE4 => Some(97),
        0xE5 => Some(54),
        0xE6 => Some(100),
        0xE7 => Some(126),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_digits_map_correctly() {
        assert_eq!(hid_usage_to_evdev(0x04), Some(30)); // A
        assert_eq!(hid_usage_to_evdev(0x1D), Some(44)); // Z
        assert_eq!(hid_usage_to_evdev(0x1E), Some(2)); // 1
        assert_eq!(hid_usage_to_evdev(0x26), Some(10)); // 9
        assert_eq!(hid_usage_to_evdev(0x27), Some(11)); // 0
    }

    #[test]
    fn function_keys_map_correctly() {
        assert_eq!(hid_usage_to_evdev(0x3A), Some(59)); // F1
        assert_eq!(hid_usage_to_evdev(0x43), Some(68)); // F10
        assert_eq!(hid_usage_to_evdev(0x44), Some(87)); // F11
        assert_eq!(hid_usage_to_evdev(0x45), Some(88)); // F12
        assert_eq!(hid_usage_to_evdev(0x68), Some(183)); // F13
        assert_eq!(hid_usage_to_evdev(0x73), Some(194)); // F24
        assert_eq!(hid_usage_to_evdev(0x59), Some(79)); // Keypad 1
        assert_eq!(hid_usage_to_evdev(0x49), Some(110)); // Insert
        assert_eq!(hid_usage_to_evdev(0x4C), Some(111)); // Delete
    }

    #[test]
    fn every_macro_marker_usage_maps_to_a_distinct_linux_key() {
        let mut codes = std::collections::HashSet::new();
        for usage in lxhub_core::MARKER_USAGES {
            let code = hid_usage_to_evdev(usage)
                .unwrap_or_else(|| panic!("marker usage 0x{usage:02X} must map to evdev"));
            assert!(codes.insert(code), "duplicate evdev code {code}");
        }
        assert_eq!(codes.len(), lxhub_core::MARKER_USAGES.len());
    }

    #[test]
    fn numpad_usages_map_to_distinct_keypad_evdev_codes() {
        assert_eq!(hid_usage_to_evdev(0x53), Some(69)); // Num Lock
        assert_eq!(hid_usage_to_evdev(0x54), Some(98)); // KP /
        assert_eq!(hid_usage_to_evdev(0x55), Some(55)); // KP *
        assert_eq!(hid_usage_to_evdev(0x56), Some(74)); // KP -
        assert_eq!(hid_usage_to_evdev(0x57), Some(78)); // KP +
        assert_eq!(hid_usage_to_evdev(0x58), Some(96)); // KP Enter
        assert_eq!(hid_usage_to_evdev(0x59), Some(79)); // KP 1
        assert_eq!(hid_usage_to_evdev(0x5A), Some(80));
        assert_eq!(hid_usage_to_evdev(0x5B), Some(81));
        assert_eq!(hid_usage_to_evdev(0x5C), Some(75));
        assert_eq!(hid_usage_to_evdev(0x5D), Some(76));
        assert_eq!(hid_usage_to_evdev(0x5E), Some(77));
        assert_eq!(hid_usage_to_evdev(0x5F), Some(71));
        assert_eq!(hid_usage_to_evdev(0x60), Some(72));
        assert_eq!(hid_usage_to_evdev(0x61), Some(73));
        assert_eq!(hid_usage_to_evdev(0x62), Some(82)); // KP 0
        assert_eq!(hid_usage_to_evdev(0x63), Some(83)); // KP .
        assert_eq!(hid_usage_to_evdev(0x67), Some(117)); // KP =
        // Numpad digits never collapse onto the top-row number keys.
        for usage in 0x59..=0x61u16 {
            let keypad = hid_usage_to_evdev(usage).unwrap();
            let digit = usage - 0x59 + 0x1E;
            assert_ne!(keypad, hid_usage_to_evdev(digit).unwrap());
        }
        assert_ne!(
            hid_usage_to_evdev(0x58).unwrap(),
            hid_usage_to_evdev(0x28).unwrap()
        );
    }

    #[test]
    fn modifiers_and_unknowns() {
        assert_eq!(hid_usage_to_evdev(0xE0), Some(29)); // LeftCtrl
        assert_eq!(hid_usage_to_evdev(0xE3), Some(125)); // LeftGui
        assert_eq!(hid_usage_to_evdev(0x00), None);
        assert_eq!(hid_usage_to_evdev(0xFFFF), None);
    }

    #[test]
    fn text_layout_usages_follow_the_hid_page() {
        assert_eq!(hid_usage_to_evdev(0x28), Some(28)); // Enter
        assert_eq!(hid_usage_to_evdev(0x29), Some(1)); // Escape
        assert_eq!(hid_usage_to_evdev(0x2A), Some(14)); // Backspace
        assert_eq!(hid_usage_to_evdev(0x2B), Some(15)); // Tab
        assert_eq!(hid_usage_to_evdev(0x2C), Some(57)); // Space
        assert_eq!(hid_usage_to_evdev(0x2D), Some(12)); // -
        assert_eq!(hid_usage_to_evdev(0x2E), Some(13)); // =
        assert_eq!(hid_usage_to_evdev(0x38), Some(53)); // /
    }
}

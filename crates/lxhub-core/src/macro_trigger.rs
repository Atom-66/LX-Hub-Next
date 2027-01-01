//! Deterministic keyboard markers used to trigger software macros.
//!
//! Onboard mouse profiles can only store hardware actions. To trigger a
//! software macro, a button slot is mapped in onboard memory to a reserved
//! keyboard usage from a pool that is split between the Primary (`layer 0`) and
//! G-Shift (`layer 1`) layers. The macro runtime grabs the physical Logitech
//! input node, swallows the marker and replays the bound macro through uinput.

use crate::{Key, KeyModifiers, KeyboardBinding};

/// Reserved HID keyboard usages used as macro trigger markers.
///
/// Layout: 16 buttons per layer x 2 layers = 32 markers. The pool mixes rare
/// function keys (F13–F24), keypad keys and navigation keys that ordinary mice
/// never emit on their own.
pub const MARKER_USAGES: [u16; 32] = [
    // F13..F24 (0x68..0x73)
    0x68, 0x69, 0x6A, 0x6B, 0x6C, 0x6D, 0x6E, 0x6F, 0x70, 0x71, 0x72, 0x73,
    // Keypad / * - + Enter 1..9 0 . (0x54..0x63)
    0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x5B, 0x5C, 0x5D, 0x5E, 0x5F, 0x60, 0x61, 0x62,
    0x63,
    // Insert, Home, Page Up, Delete
    0x49, 0x4A, 0x4B, 0x4C,
];

/// Number of button slots addressable per layer (1..=16).
pub const MARKER_BUTTONS_PER_LAYER: u8 = 16;
/// Number of bindable trigger layers: Primary and G-Shift.
pub const MARKER_LAYERS: u8 = 2;

/// Returns the marker binding written to onboard memory for `(layer, button)`.
///
/// Returns `None` when the layer or button number is outside the supported
/// range (button 1..=16, layer 0 or 1).
pub fn macro_marker_binding(button: u8, layer: u8) -> Option<KeyboardBinding> {
    if button == 0 || button > MARKER_BUTTONS_PER_LAYER || layer >= MARKER_LAYERS {
        return None;
    }
    let index = usize::from(layer) * usize::from(MARKER_BUTTONS_PER_LAYER) + usize::from(button - 1);
    MARKER_USAGES.get(index).map(|usage| {
        KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(*usage))
    })
}

/// Decodes a marker keyboard binding back into `(layer, button)`.
///
/// Ordinary user shortcuts never carry a reserved raw marker usage without
/// modifiers, so the mapping is unambiguous. Modifier combinations that happen
/// to reuse a marker usage are ignored and stay regular shortcuts.
pub fn macro_marker_slot(binding: &KeyboardBinding) -> Option<(u8, u8)> {
    if binding.modifiers != KeyModifiers::NONE {
        return None;
    }
    let Key::Raw(usage) = binding.key else {
        return None;
    };
    let index = MARKER_USAGES.iter().position(|candidate| *candidate == usage)?;
    let layer = (index / usize::from(MARKER_BUTTONS_PER_LAYER)) as u8;
    let button = (index % usize::from(MARKER_BUTTONS_PER_LAYER)) as u8 + 1;
    Some((layer, button))
}

/// Returns `true` when `binding` is one of the reserved trigger markers.
pub fn is_macro_marker(binding: &KeyboardBinding) -> bool {
    macro_marker_slot(binding).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_and_button_round_trips_with_a_unique_marker() {
        let mut seen = std::collections::HashSet::new();
        for layer in 0..MARKER_LAYERS {
            for button in 1..=MARKER_BUTTONS_PER_LAYER {
                let binding = macro_marker_binding(button, layer).expect("marker binding");
                assert!(seen.insert(binding.key), "duplicate marker for layer {layer} button {button}");
                assert_eq!(macro_marker_slot(&binding), Some((layer, button)));
                assert!(is_macro_marker(&binding));
            }
        }
        assert_eq!(seen.len(), MARKER_USAGES.len());
        assert!(macro_marker_binding(0, 0).is_none());
        assert!(macro_marker_binding(17, 0).is_none());
        assert!(macro_marker_binding(1, 2).is_none());
    }

    #[test]
    fn modifiers_or_regular_keys_are_not_markers() {
        let mut binding = macro_marker_binding(1, 0).unwrap();
        assert!(macro_marker_slot(&binding).is_some());
        binding.modifiers.ctrl = true;
        assert_eq!(macro_marker_slot(&binding), None);

        let regular = KeyboardBinding::new(KeyModifiers::NONE, Key::A);
        assert_eq!(macro_marker_slot(&regular), None);

        let raw_other = KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x7E));
        assert_eq!(macro_marker_slot(&raw_other), None);
    }
}

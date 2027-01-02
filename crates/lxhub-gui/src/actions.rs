//! Action-token codec plus the generic vector-mouse hotspot layout.
//!
//! The GUI never hardcodes per-model mouse geometry: hotspots are derived from
//! `button_count` alone so any `devices/*.toml` entry renders sensibly.

use lxhub_core::{
    ButtonAction, ButtonAssignment, Key, KeyboardBinding, MediaKey, MouseAction,
    macro_marker_binding,
};

use crate::macro_service::MacroTrigger;

/// Builds worker trigger bindings for every macro-bound physical button in both
/// Primary and G-Shift layers. The evdev key code is derived from the reserved
/// marker binding written to onboard memory.
pub fn macro_triggers_from_bindings(
    buttons: &[ButtonAssignment],
    gshift_buttons: &[ButtonAssignment],
) -> Vec<MacroTrigger> {
    let mut triggers = Vec::new();
    for (layer, assignments) in [(0u8, buttons), (1u8, gshift_buttons)] {
        for assignment in assignments {
            let ButtonAction::Macro(macro_id) = &assignment.action else {
                continue;
            };
            let Some(marker) = macro_marker_binding(assignment.button, layer) else {
                continue;
            };
            let Some(key_code) = lxhub_daemon::evdev::key_to_evdev(marker.key) else {
                continue;
            };
            triggers.push(MacroTrigger {
                key_code,
                macro_id: macro_id.clone(),
            });
        }
    }
    triggers.sort_by_key(|trigger| trigger.key_code);
    triggers.dedup_by_key(|trigger| trigger.key_code);
    triggers
}

/// One assignable action option offered by the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionOption {
    pub token: &'static str,
    pub label: &'static str,
    /// Group heading the picker files this option under.
    pub category: &'static str,
}

/// Picker category for pointer and scroll actions.
pub const CATEGORY_MOUSE: &str = "Mouse";
/// Picker category for DPI stages and onboard profile switching.
pub const CATEGORY_DPI_PROFILES: &str = "DPI & Profiles";
/// Picker category for media / consumer-control keys.
pub const CATEGORY_MEDIA: &str = "Media";
/// Picker category for special functions and the empty binding.
pub const CATEGORY_SPECIAL: &str = "Special / Disabled";

const ASSIGNABLE: &[ActionOption] = &[
    ActionOption {
        token: "mouse.left",
        label: "Left Click",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.right",
        label: "Right Click",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.middle",
        label: "Middle Click",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.back",
        label: "Back",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.forward",
        label: "Forward",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.scroll_up",
        label: "Scroll Up",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.scroll_down",
        label: "Scroll Down",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.scroll_left",
        label: "Scroll Left",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.scroll_right",
        label: "Scroll Right",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.scroll_mode_toggle",
        label: "Scroll Mode Toggle",
        category: CATEGORY_MOUSE,
    },
    ActionOption {
        token: "mouse.dpi_up",
        label: "DPI Up",
        category: CATEGORY_DPI_PROFILES,
    },
    ActionOption {
        token: "mouse.dpi_down",
        label: "DPI Down",
        category: CATEGORY_DPI_PROFILES,
    },
    ActionOption {
        token: "mouse.dpi_cycle",
        label: "DPI Cycle",
        category: CATEGORY_DPI_PROFILES,
    },
    ActionOption {
        token: "mouse.dpi_shift",
        label: "DPI Shift",
        category: CATEGORY_DPI_PROFILES,
    },
    ActionOption {
        token: "mouse.profile_cycle_up",
        label: "Next Profile",
        category: CATEGORY_DPI_PROFILES,
    },
    ActionOption {
        token: "mouse.profile_cycle_down",
        label: "Previous Profile",
        category: CATEGORY_DPI_PROFILES,
    },
    ActionOption {
        token: "media.play_pause",
        label: "Play / Pause",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "media.stop",
        label: "Stop",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "media.next",
        label: "Next Track",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "media.previous",
        label: "Previous Track",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "media.volume_up",
        label: "Volume Up",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "media.volume_down",
        label: "Volume Down",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "media.mute",
        label: "Mute",
        category: CATEGORY_MEDIA,
    },
    ActionOption {
        token: "gshift",
        label: "G-Shift",
        category: CATEGORY_SPECIAL,
    },
    ActionOption {
        token: "disabled",
        label: "Disabled",
        category: CATEGORY_SPECIAL,
    },
];

/// Every action the assignments picker can bind, in display order.
pub fn assignable_actions() -> &'static [ActionOption] {
    ASSIGNABLE
}

/// Parses an action token back into a domain [`ButtonAction`].
pub fn token_to_action(token: &str) -> Option<ButtonAction> {
    if let Some(id) = token.strip_prefix("macro:") {
        return (!id.trim().is_empty()).then(|| ButtonAction::Macro(id.to_string()));
    }
    match token {
        "disabled" => return Some(ButtonAction::Disabled),
        "gshift" => return Some(ButtonAction::GShift),
        _ => {}
    }
    let (group, name) = token.split_once('.')?;
    match group {
        "mouse" => mouse_action(name).map(ButtonAction::Mouse),
        "media" => media_action(name).map(ButtonAction::Media),
        _ => None,
    }
}

fn mouse_action(name: &str) -> Option<MouseAction> {
    Some(match name {
        "left" => MouseAction::Left,
        "right" => MouseAction::Right,
        "middle" => MouseAction::Middle,
        "back" => MouseAction::Back,
        "forward" => MouseAction::Forward,
        "dpi_up" => MouseAction::DpiUp,
        "dpi_down" => MouseAction::DpiDown,
        "dpi_cycle" => MouseAction::DpiCycle,
        "dpi_shift" => MouseAction::DpiShift,
        "profile_cycle_up" => MouseAction::ProfileCycleUp,
        "profile_cycle_down" => MouseAction::ProfileCycleDown,
        "scroll_up" => MouseAction::ScrollUp,
        "scroll_down" => MouseAction::ScrollDown,
        "scroll_left" => MouseAction::ScrollLeft,
        "scroll_right" => MouseAction::ScrollRight,
        "scroll_mode_toggle" => MouseAction::ScrollModeToggle,
        _ => return None,
    })
}

fn media_action(name: &str) -> Option<MediaKey> {
    Some(match name {
        "play_pause" => MediaKey::PlayPause,
        "stop" => MediaKey::Stop,
        "next" => MediaKey::Next,
        "previous" => MediaKey::Previous,
        "volume_up" => MediaKey::VolumeUp,
        "volume_down" => MediaKey::VolumeDown,
        "mute" => MediaKey::Mute,
        _ => return None,
    })
}

/// Human-readable label for a bound action, shown in the button list.
pub fn action_label(action: &ButtonAction) -> String {
    match action {
        ButtonAction::Disabled => "Disabled".into(),
        ButtonAction::Mouse(action) => mouse_label(*action).into(),
        ButtonAction::Media(key) => media_label(*key).into(),
        ButtonAction::Keyboard(binding) => keyboard_label(binding),
        ButtonAction::GShift => "G-Shift".into(),
        ButtonAction::Macro(id) => format!("Macro: {id}"),
    }
}

fn mouse_label(action: MouseAction) -> &'static str {
    match action {
        MouseAction::Left => "Left Click",
        MouseAction::Right => "Right Click",
        MouseAction::Middle => "Middle Click",
        MouseAction::Back => "Back",
        MouseAction::Forward => "Forward",
        MouseAction::DpiUp => "DPI Up",
        MouseAction::DpiDown => "DPI Down",
        MouseAction::DpiCycle => "DPI Cycle",
        MouseAction::DpiShift => "DPI Shift",
        MouseAction::ProfileCycleUp => "Next Profile",
        MouseAction::ProfileCycleDown => "Previous Profile",
        MouseAction::ScrollUp => "Scroll Up",
        MouseAction::ScrollDown => "Scroll Down",
        MouseAction::ScrollLeft => "Scroll Left",
        MouseAction::ScrollRight => "Scroll Right",
        MouseAction::ScrollModeToggle => "Scroll Mode Toggle",
    }
}

fn media_label(key: MediaKey) -> &'static str {
    match key {
        MediaKey::PlayPause => "Play / Pause",
        MediaKey::Stop => "Stop",
        MediaKey::Next => "Next Track",
        MediaKey::Previous => "Previous Track",
        MediaKey::VolumeUp => "Volume Up",
        MediaKey::VolumeDown => "Volume Down",
        MediaKey::Mute => "Mute",
    }
}

fn keyboard_label(binding: &KeyboardBinding) -> String {
    let mods = binding.modifiers;
    let mut out = String::new();
    if mods.ctrl {
        out.push_str("Ctrl+");
    }
    if mods.alt {
        out.push_str("Alt+");
    }
    if mods.shift {
        out.push_str("Shift+");
    }
    if mods.gui {
        out.push_str("Super+");
    }
    out.push_str(&key_name(binding.key));
    out
}

fn key_name(key: Key) -> String {
    match key {
        Key::A => "A".into(),
        Key::B => "B".into(),
        Key::C => "C".into(),
        Key::D => "D".into(),
        Key::E => "E".into(),
        Key::F => "F".into(),
        Key::G => "G".into(),
        Key::H => "H".into(),
        Key::I => "I".into(),
        Key::J => "J".into(),
        Key::K => "K".into(),
        Key::L => "L".into(),
        Key::M => "M".into(),
        Key::N => "N".into(),
        Key::O => "O".into(),
        Key::P => "P".into(),
        Key::Q => "Q".into(),
        Key::R => "R".into(),
        Key::S => "S".into(),
        Key::T => "T".into(),
        Key::U => "U".into(),
        Key::V => "V".into(),
        Key::W => "W".into(),
        Key::X => "X".into(),
        Key::Y => "Y".into(),
        Key::Z => "Z".into(),
        Key::Num0 => "0".into(),
        Key::Num1 => "1".into(),
        Key::Num2 => "2".into(),
        Key::Num3 => "3".into(),
        Key::Num4 => "4".into(),
        Key::Num5 => "5".into(),
        Key::Num6 => "6".into(),
        Key::Num7 => "7".into(),
        Key::Num8 => "8".into(),
        Key::Num9 => "9".into(),
        Key::F1 => "F1".into(),
        Key::F2 => "F2".into(),
        Key::F3 => "F3".into(),
        Key::F4 => "F4".into(),
        Key::F5 => "F5".into(),
        Key::F6 => "F6".into(),
        Key::F7 => "F7".into(),
        Key::F8 => "F8".into(),
        Key::F9 => "F9".into(),
        Key::F10 => "F10".into(),
        Key::F11 => "F11".into(),
        Key::F12 => "F12".into(),
        Key::F13 => "F13".into(),
        Key::F14 => "F14".into(),
        Key::F15 => "F15".into(),
        Key::F16 => "F16".into(),
        Key::F17 => "F17".into(),
        Key::F18 => "F18".into(),
        Key::F19 => "F19".into(),
        Key::F20 => "F20".into(),
        Key::F21 => "F21".into(),
        Key::F22 => "F22".into(),
        Key::F23 => "F23".into(),
        Key::F24 => "F24".into(),
        Key::Space => "Space".into(),
        Key::Enter => "Enter".into(),
        Key::Backspace => "Backspace".into(),
        Key::Escape => "Esc".into(),
        Key::Tab => "Tab".into(),
        Key::CapsLock => "CapsLock".into(),
        Key::LeftCtrl => "L-Ctrl".into(),
        Key::RightCtrl => "R-Ctrl".into(),
        Key::LeftShift => "L-Shift".into(),
        Key::RightShift => "R-Shift".into(),
        Key::LeftAlt => "L-Alt".into(),
        Key::RightAlt => "R-Alt".into(),
        Key::LeftGui => "L-Super".into(),
        Key::RightGui => "R-Super".into(),
        Key::ArrowUp => "Up".into(),
        Key::ArrowDown => "Down".into(),
        Key::ArrowLeft => "Left".into(),
        Key::ArrowRight => "Right".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "Page Up".into(),
        Key::PageDown => "Page Down".into(),
        Key::Insert => "Insert".into(),
        Key::Delete => "Delete".into(),
        Key::PrintScreen => "Print Screen".into(),
        Key::ScrollLock => "Scroll Lock".into(),
        Key::Pause => "Pause".into(),
        Key::Raw(code) => raw_key_name(code),
    }
}

/// Human-readable USB HID keyboard usage name for bindings stored on the
/// device as a raw usage byte (keypad keys, punctuation and ISO keys included).
/// Never expose the Rust debug form (`Raw(87)`) in the UI.
fn raw_key_name(code: u16) -> String {
    let name = match code {
        0x2D => "Minus",
        0x2E => "Equal",
        0x2F => "Left Bracket",
        0x30 => "Right Bracket",
        0x31 => "Backslash",
        0x32 => "Non-US #",
        0x33 => "Semicolon",
        0x34 => "Quote",
        0x35 => "Grave",
        0x36 => "Comma",
        0x37 => "Period",
        0x38 => "Slash",
        0x53 => "Num Lock",
        0x54 => "Numpad /",
        0x55 => "Numpad *",
        0x56 => "Numpad -",
        0x57 => "Numpad +",
        0x58 => "Numpad Enter",
        0x59 => "Numpad 1",
        0x5A => "Numpad 2",
        0x5B => "Numpad 3",
        0x5C => "Numpad 4",
        0x5D => "Numpad 5",
        0x5E => "Numpad 6",
        0x5F => "Numpad 7",
        0x60 => "Numpad 8",
        0x61 => "Numpad 9",
        0x62 => "Numpad 0",
        0x63 => "Numpad .",
        0x64 => "Non-US \\",
        0x65 => "Application",
        0x66 => "Power",
        0x67 => "Numpad =",
        0x68..=0x73 => return key_name(Key::F1).replace("F1", &format!("F{}", code - 0x68 + 13)),
        _ => return format!("HID key 0x{code:02X}"),
    };
    name.into()
}

/// A clickable hotspot on the vector mouse diagram (viewbox 300 x 420).
#[derive(Debug, Clone, PartialEq)]
pub struct Hotspot {
    pub button: u8,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub label: String,
}

const BASE_SPOTS: [(u8, f32, f32, f32, f32); 5] = [
    (1, 66.0, 40.0, 78.0, 96.0),
    (2, 156.0, 40.0, 78.0, 96.0),
    (3, 138.0, 92.0, 24.0, 56.0),
    (4, 40.0, 170.0, 34.0, 40.0),
    (5, 42.0, 216.0, 34.0, 40.0),
];

/// Builds a generic hotspot layout for a mouse with `button_count` buttons.
///
/// Buttons 1-5 use the classic primary / secondary / wheel / two-thumb layout;
/// any extra buttons are tiled down the right edge in a small grid. `has_gshift`
/// only affects spacing, keeping the layout honest for models without G-Shift.
pub fn button_spots(button_count: u8, has_gshift: bool) -> Vec<Hotspot> {
    const BASE_LABELS: [&str; 5] = [
        "Left Click",
        "Right Click",
        "Wheel Click",
        "Back",
        "Forward",
    ];
    let mut spots = Vec::new();
    for (index, (button, x, y, w, h)) in BASE_SPOTS.into_iter().enumerate() {
        if button > button_count {
            break;
        }
        let label = BASE_LABELS[index].to_string();
        spots.push(Hotspot {
            button,
            x,
            y,
            w,
            h,
            label,
        });
    }
    if button_count >= 6 {
        let extra = button_count - 5;
        for i in 0..extra {
            let n = 6 + i;
            let col = i / 4;
            let row = i % 4;
            let x = 244.0 - col as f32 * 44.0;
            let y = if has_gshift {
                150.0 + row as f32 * 44.0
            } else {
                168.0 + row as f32 * 44.0
            };
            let label = format!("Button {n}");
            spots.push(Hotspot {
                button: n,
                x,
                y,
                w: 34.0,
                h: 38.0,
                label,
            });
        }
    }
    spots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_assignable_token_parses_back() {
        for option in assignable_actions() {
            let action = token_to_action(option.token)
                .unwrap_or_else(|| panic!("token {} failed to parse", option.token));
            assert!(
                !action_label(&action).is_empty(),
                "empty label for {}",
                option.token
            );
        }
        assert_eq!(token_to_action("disabled"), Some(ButtonAction::Disabled));
        assert_eq!(
            token_to_action("macro:rapid-fire"),
            Some(ButtonAction::Macro("rapid-fire".into()))
        );
        assert_eq!(token_to_action("macro:"), None);
        assert_eq!(token_to_action("macro:   "), None);
        assert_eq!(token_to_action("nope.unknown"), None);
        assert_eq!(token_to_action("garbage"), None);
    }

    #[test]
    fn every_option_has_a_category() {
        for option in assignable_actions() {
            assert!(
                !option.category.is_empty(),
                "missing category for {}",
                option.token
            );
        }
        assert!(
            assignable_actions()
                .iter()
                .any(|option| option.token == "mouse.profile_cycle_up")
        );
        assert!(
            assignable_actions()
                .iter()
                .any(|option| option.token == "mouse.profile_cycle_down")
        );
    }

    #[test]
    fn key_tokens_match_serde_names() {
        // The frontend sends these exact serde `Key` names through `assign_keybind`.
        for (token, expected) in [
            ("a", Key::A),
            ("z", Key::Z),
            ("num0", Key::Num0),
            ("num9", Key::Num9),
            ("f1", Key::F1),
            ("f24", Key::F24),
            ("space", Key::Space),
            ("caps_lock", Key::CapsLock),
            ("left_ctrl", Key::LeftCtrl),
            ("right_gui", Key::RightGui),
            ("arrow_up", Key::ArrowUp),
            ("page_down", Key::PageDown),
            ("print_screen", Key::PrintScreen),
        ] {
            let parsed: Key = serde_json::from_str(&format!("\"{token}\"")).unwrap();
            assert_eq!(parsed, expected, "token {token}");
        }
    }

    #[test]
    fn keyboard_binding_label_includes_modifiers() {
        let binding = KeyboardBinding::new(
            lxhub_core::KeyModifiers::new(true, true, false, false),
            Key::ArrowUp,
        );
        assert_eq!(keyboard_label(&binding), "Ctrl+Shift+Up");
    }

    #[test]
    fn raw_hid_key_bindings_use_human_key_names() {
        let plus = KeyboardBinding::new(lxhub_core::KeyModifiers::NONE, Key::Raw(0x57));
        let minus = KeyboardBinding::new(lxhub_core::KeyModifiers::NONE, Key::Raw(0x56));
        let unknown = KeyboardBinding::new(lxhub_core::KeyModifiers::NONE, Key::Raw(0x7E));
        assert_eq!(keyboard_label(&plus), "Numpad +");
        assert_eq!(keyboard_label(&minus), "Numpad -");
        assert_eq!(keyboard_label(&unknown), "HID key 0x7E");
        assert_eq!(
            action_label(&ButtonAction::Keyboard(minus)),
            "Numpad -",
            "raw(86) must never be exposed as a debug value"
        );
        assert!(!action_label(&ButtonAction::Keyboard(plus)).contains("Raw("));
        let ctrl = KeyboardBinding::new(
            lxhub_core::KeyModifiers::new(true, false, false, false),
            Key::Raw(0x58),
        );
        assert_eq!(keyboard_label(&ctrl), "Ctrl+Numpad Enter");
        let keypad = KeyboardBinding::new(lxhub_core::KeyModifiers::NONE, Key::Raw(0x59));
        let digit = KeyboardBinding::new(lxhub_core::KeyModifiers::NONE, Key::Num1);
        assert_ne!(
            action_label(&ButtonAction::Keyboard(keypad)),
            action_label(&ButtonAction::Keyboard(digit))
        );
        assert_eq!(keyboard_label(&keypad), "Numpad 1");
        assert_eq!(raw_key_name(0x62), "Numpad 0");
        assert_eq!(raw_key_name(0x53), "Num Lock");
        assert_eq!(raw_key_name(0x54), "Numpad /");
        assert_eq!(raw_key_name(0x55), "Numpad *");
        assert_eq!(raw_key_name(0x63), "Numpad .");
    }

    #[test]
    fn raw_keypad_hid_usages_parse_from_frontend_tokens() {
        for (usage, expected) in [
            (0x53u16, Key::Raw(0x53)),
            (0x54, Key::Raw(0x54)),
            (0x55, Key::Raw(0x55)),
            (0x56, Key::Raw(0x56)),
            (0x57, Key::Raw(0x57)),
            (0x58, Key::Raw(0x58)),
            (0x59, Key::Raw(0x59)),
            (0x5A, Key::Raw(0x5A)),
            (0x5B, Key::Raw(0x5B)),
            (0x5C, Key::Raw(0x5C)),
            (0x5D, Key::Raw(0x5D)),
            (0x5E, Key::Raw(0x5E)),
            (0x5F, Key::Raw(0x5F)),
            (0x60, Key::Raw(0x60)),
            (0x61, Key::Raw(0x61)),
            (0x62, Key::Raw(0x62)),
            (0x63, Key::Raw(0x63)),
            (0x67, Key::Raw(0x67)),
        ] {
            let token = format!("{{\"raw\":{usage}}}");
            let parsed: Key = serde_json::from_str(&token).unwrap();
            assert_eq!(parsed, expected, "token {token}");
        }
    }

    #[test]
    fn macro_triggers_map_each_layer_to_its_reserved_evdev_marker() {
        let buttons = vec![
            ButtonAssignment::new(5, ButtonAction::Macro("copy".into())),
            ButtonAssignment::new(4, ButtonAction::Mouse(lxhub_core::MouseAction::Back)),
        ];
        let gshift = vec![ButtonAssignment::new(5, ButtonAction::Macro("paste".into()))];
        let triggers = macro_triggers_from_bindings(&buttons, &gshift);
        assert_eq!(triggers.len(), 2);
        let primary_marker = lxhub_core::macro_marker_binding(5, 0).unwrap();
        let gshift_marker = lxhub_core::macro_marker_binding(5, 1).unwrap();
        let primary_code = lxhub_daemon::evdev::key_to_evdev(primary_marker.key).unwrap();
        let gshift_code = lxhub_daemon::evdev::key_to_evdev(gshift_marker.key).unwrap();
        assert_ne!(primary_code, gshift_code, "layers must use distinct markers");
        assert_eq!(
            triggers.iter().find(|t| t.macro_id == "copy").unwrap().key_code,
            primary_code
        );
        assert_eq!(
            triggers.iter().find(|t| t.macro_id == "paste").unwrap().key_code,
            gshift_code
        );
    }

    #[test]
    fn hotspot_count_matches_button_count() {
        for count in [5u8, 8, 11, 13, 16] {
            let spots = button_spots(count, true);
            assert_eq!(spots.len(), usize::from(count));
            assert_eq!(spots.first().unwrap().button, 1);
            assert_eq!(spots.last().unwrap().button, count);
            // Generic labels are readable names, never B1..Bn placeholders.
            assert!(spots.iter().all(|spot| {
                let tail = spot.label.trim_start_matches('B');
                tail.is_empty() || !tail.chars().all(|c| c.is_ascii_digit())
            }));
        }
        assert_eq!(button_spots(3, false).len(), 3);
        assert_eq!(button_spots(5, true)[0].label, "Left Click");
    }
}

//! Integration tests for action → Linux input event mapping.

use lxhub_core::{ButtonAction, Key, KeyModifiers, KeyboardBinding, MediaKey, MouseAction};
use lxhub_daemon::evdev::{InputEvent, REL_HWHEEL, REL_WHEEL, action_events, key_to_evdev};

#[test]
fn key_mapping_covers_main_keys() {
    assert_eq!(key_to_evdev(Key::A), Some(30));
    assert_eq!(key_to_evdev(Key::Num0), Some(11));
    assert_eq!(key_to_evdev(Key::F12), Some(88));
    assert_eq!(key_to_evdev(Key::ArrowUp), Some(103));
    assert_eq!(key_to_evdev(Key::LeftCtrl), Some(29));
    assert_eq!(key_to_evdev(Key::Raw(0x04)), Some(30));
    assert_eq!(key_to_evdev(Key::Raw(0x9999)), None);
}

#[test]
fn keyboard_binding_wraps_modifiers() {
    let mods = KeyModifiers::new(true, false, false, false);
    let events = action_events(&ButtonAction::Keyboard(KeyboardBinding::new(mods, Key::C)));
    assert_eq!(
        events,
        vec![
            InputEvent::key(29, 1),
            InputEvent::key(46, 1),
            InputEvent::syn(),
            InputEvent::key(46, 0),
            InputEvent::key(29, 0),
            InputEvent::syn(),
        ]
    );
}

#[test]
fn keyboard_binding_without_modifiers_is_a_clean_tap() {
    let mods = KeyModifiers::default();
    let events = action_events(&ButtonAction::Keyboard(KeyboardBinding::new(mods, Key::A)));
    assert_eq!(
        events,
        vec![
            InputEvent::key(30, 1),
            InputEvent::syn(),
            InputEvent::key(30, 0),
            InputEvent::syn(),
        ]
    );
}

#[test]
fn mouse_buttons_emit_press_release() {
    let events = action_events(&ButtonAction::Mouse(MouseAction::Left));
    assert_eq!(
        events,
        vec![
            InputEvent::key(0x110, 1),
            InputEvent::syn(),
            InputEvent::key(0x110, 0),
            InputEvent::syn(),
        ]
    );
    let right = action_events(&ButtonAction::Mouse(MouseAction::Right));
    assert_eq!(right[0], InputEvent::key(0x111, 1));
    let middle = action_events(&ButtonAction::Mouse(MouseAction::Middle));
    assert_eq!(middle[0], InputEvent::key(0x112, 1));
}

#[test]
fn mouse_scroll_uses_relative_axes() {
    assert_eq!(
        action_events(&ButtonAction::Mouse(MouseAction::ScrollUp)),
        vec![InputEvent::rel(REL_WHEEL, 1), InputEvent::syn()]
    );
    assert_eq!(
        action_events(&ButtonAction::Mouse(MouseAction::ScrollDown)),
        vec![InputEvent::rel(REL_WHEEL, -1), InputEvent::syn()]
    );
    assert_eq!(
        action_events(&ButtonAction::Mouse(MouseAction::ScrollLeft)),
        vec![InputEvent::rel(REL_HWHEEL, -1), InputEvent::syn()]
    );
    assert_eq!(
        action_events(&ButtonAction::Mouse(MouseAction::ScrollRight)),
        vec![InputEvent::rel(REL_HWHEEL, 1), InputEvent::syn()]
    );
}

#[test]
fn internal_actions_emit_nothing() {
    assert!(action_events(&ButtonAction::Mouse(MouseAction::DpiUp)).is_empty());
    assert!(action_events(&ButtonAction::Mouse(MouseAction::ProfileCycleUp)).is_empty());
    assert!(action_events(&ButtonAction::Mouse(MouseAction::ScrollModeToggle)).is_empty());
    assert!(action_events(&ButtonAction::GShift).is_empty());
    assert!(action_events(&ButtonAction::Disabled).is_empty());
    assert!(action_events(&ButtonAction::Macro("nested".into())).is_empty());
}

#[test]
fn media_keys_map_to_evdev_codes() {
    let events = action_events(&ButtonAction::Media(MediaKey::PlayPause));
    assert_eq!(events[0], InputEvent::key(164, 1));
    assert_eq!(events[1], InputEvent::syn());
    assert_eq!(
        action_events(&ButtonAction::Media(MediaKey::VolumeUp))[0],
        InputEvent::key(115, 1)
    );
    assert_eq!(
        action_events(&ButtonAction::Media(MediaKey::Mute))[0],
        InputEvent::key(113, 1)
    );
}

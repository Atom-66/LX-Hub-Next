//! Persisted GUI macro definitions, validation through the daemon planner, and
//! pure recorder conversion.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use lxhub_core::{ButtonAction, Key, KeyModifiers, KeyboardBinding, MouseAction};
use lxhub_daemon::PlannedStep;
use lxhub_daemon::evdev::{
    CapturedInput, CapturedInputKind, REL_HWHEEL, REL_WHEEL, action_events, binding_down_events,
    binding_up_events, key_to_evdev, mouse_action_from_evdev,
};

/// How a saved macro is intended to be triggered.
///
/// The serialized names stay stable (`once`, `repeat`, `toggle`, `sequence`)
/// so existing user libraries keep loading without migration. The editor shows
/// the G HUB-style labels (No Repeat, Repeat While Holding, Toggle, Sequence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MacroMode {
    /// Play once when the button is pressed (No Repeat). Default for new macros.
    #[default]
    Once,
    /// Loop while the button is held down (Repeat While Holding).
    Repeat,
    /// Toggle looping on each press (Toggle).
    Toggle,
    /// Separate press / hold / release action phases (Sequence).
    Sequence,
}

/// Ordered actions for the three Logitech G HUB-style Sequence phases.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MacroSequence {
    pub on_press: Vec<MacroStep>,
    pub on_hold: Vec<MacroStep>,
    pub on_release: Vec<MacroStep>,
}

impl MacroSequence {
    pub fn is_empty(&self) -> bool {
        self.on_press.is_empty() && self.on_hold.is_empty() && self.on_release.is_empty()
    }
}

/// One editable step. `delayMs` is the pause after the step is performed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MacroStep {
    /// Press and release a key (or shortcut) as one step.
    Key {
        binding: KeyboardBinding,
        #[serde(rename = "delayMs")]
        delay_ms: u16,
    },
    /// Press a key and keep it held until a matching Key Up step.
    KeyDown {
        binding: KeyboardBinding,
        #[serde(rename = "delayMs")]
        delay_ms: u16,
    },
    /// Release a key previously pressed by a Key Down step.
    KeyUp {
        binding: KeyboardBinding,
        #[serde(rename = "delayMs")]
        delay_ms: u16,
    },
    /// Click or scroll a mouse button.
    Button {
        action: MouseAction,
        #[serde(rename = "delayMs")]
        delay_ms: u16,
    },
    /// Type a string of US-ASCII characters.
    Text {
        text: String,
        #[serde(rename = "delayMs")]
        delay_ms: u16,
    },
    /// Standalone pause step.
    Delay {
        #[serde(rename = "delayMs")]
        delay_ms: u16,
    },
}

impl MacroStep {
    #[cfg(test)]
    pub fn delay_ms(&self) -> u16 {
        match self {
            MacroStep::Key { delay_ms, .. }
            | MacroStep::KeyDown { delay_ms, .. }
            | MacroStep::KeyUp { delay_ms, .. }
            | MacroStep::Button { delay_ms, .. }
            | MacroStep::Text { delay_ms, .. }
            | MacroStep::Delay { delay_ms } => *delay_ms,
        }
    }

    fn set_delay_ms(&mut self, value: u16) {
        match self {
            MacroStep::Key { delay_ms, .. }
            | MacroStep::KeyDown { delay_ms, .. }
            | MacroStep::KeyUp { delay_ms, .. }
            | MacroStep::Button { delay_ms, .. }
            | MacroStep::Text { delay_ms, .. }
            | MacroStep::Delay { delay_ms } => *delay_ms = value,
        }
    }
}

/// A persisted macro entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mode: MacroMode,
    #[serde(default)]
    pub steps: Vec<MacroStep>,
    /// Extra Sequence phases. `None` on legacy macros and non-sequence modes.
    /// Legacy `steps` are treated as the On Press phase for sequence macros.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<MacroSequence>,
}

impl MacroDefinition {
    /// Returns the three sequence phases, falling back to `steps` as On Press
    /// for libraries saved before sequence phases were supported.
    pub fn sequence_phases(&self) -> MacroSequence {
        match &self.sequence {
            Some(sequence) => sequence.clone(),
            None => MacroSequence {
                on_press: self.steps.clone(),
                on_hold: Vec::new(),
                on_release: Vec::new(),
            },
        }
    }
}

/// A create/update request from the frontend. An empty `id` creates a new macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroDraft {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mode: MacroMode,
    #[serde(default)]
    pub steps: Vec<MacroStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<MacroSequence>,
}

/// On-disk wrapper for the macro library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroLibraryFile {
    pub version: u32,
    pub macros: Vec<MacroDefinition>,
}

pub const LIBRARY_VERSION: u32 = 1;

/// Path of the persisted macro library under the supplied XDG config home.
pub fn library_path(config_home: &Path) -> PathBuf {
    config_home.join("lx-hub").join("macros.json")
}

/// Resolves `$XDG_CONFIG_HOME/lx-hub/macros.json` (falling back to
/// `$HOME/.config/lx-hub/macros.json`).
pub fn default_library_path() -> Result<PathBuf, String> {
    let base = if let Some(value) = std::env::var_os("XDG_CONFIG_HOME")
        && !value.is_empty()
    {
        PathBuf::from(value)
    } else if let Some(value) = std::env::var_os("HOME")
        && !value.is_empty()
    {
        PathBuf::from(value).join(".config")
    } else {
        return Err("Cannot locate the XDG config directory (HOME is unset)".into());
    };
    Ok(library_path(&base))
}

/// Loads the macro library. Missing files are empty; malformed or unsupported
/// files return an error and are never overwritten implicitly.
pub fn load_library(path: &Path) -> Result<Vec<MacroDefinition>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("Failed to read {}: {err}", path.display())),
    };
    let file: MacroLibraryFile = serde_json::from_slice(&bytes)
        .map_err(|err| format!("Invalid macro library {}: {err}", path.display()))?;
    if file.version != LIBRARY_VERSION {
        return Err(format!(
            "Unsupported macro library version {} in {}",
            file.version,
            path.display()
        ));
    }
    Ok(file.macros)
}

/// Saves the library atomically (temporary file, then rename).
pub fn save_library(path: &Path, macros: &[MacroDefinition]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }
    let file = MacroLibraryFile {
        version: LIBRARY_VERSION,
        macros: macros.to_vec(),
    };
    let body = serde_json::to_string_pretty(&file)
        .map_err(|err| format!("Failed to serialize macro library: {err}"))?;
    let temp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    if let Err(err) = fs::write(&temp, body) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Failed to write {}: {err}", temp.display()));
    }
    if let Err(err) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Failed to replace {}: {err}", path.display()));
    }
    Ok(())
}

/// Checks a definition's name, steps and sequence phases.
pub fn validate_definition(def: &MacroDefinition) -> Result<(), String> {
    if def.name.trim().is_empty() {
        return Err("Macro name cannot be empty".into());
    }
    if def.mode == MacroMode::Sequence {
        let phases = def.sequence_phases();
        if phases.is_empty() {
            return Err("A sequence macro needs at least one step in a phase".into());
        }
        validate_steps(&phases.on_press, "On Press")?;
        validate_steps(&phases.on_hold, "While Held")?;
        validate_steps(&phases.on_release, "On Release")?;
        return Ok(());
    }
    if def.steps.is_empty() {
        return Err("A macro needs at least one step".into());
    }
    validate_steps(&def.steps, "Steps")
}

fn validate_steps(steps: &[MacroStep], phase: &str) -> Result<(), String> {
    for (index, step) in steps.iter().enumerate() {
        match step {
            MacroStep::Key { binding, .. }
            | MacroStep::KeyDown { binding, .. }
            | MacroStep::KeyUp { binding, .. } => {
                if key_to_evdev(binding.key).is_none() {
                    return Err(format!(
                        "{phase} step {} uses a key that cannot be mapped to Linux input",
                        index + 1
                    ));
                }
            }
            MacroStep::Button { action, .. } => {
                if !is_injectable_button(*action) {
                    return Err(format!(
                        "{phase} step {} uses a mouse action that is handled by the device, not injected",
                        index + 1
                    ));
                }
            }
            MacroStep::Text { text, .. } => {
                if text.is_empty() {
                    return Err(format!("{phase} text step {} is empty", index + 1));
                }
                for ch in text.chars() {
                    if char_binding(ch).is_none() {
                        return Err(format!(
                            "{phase} text step {} contains unsupported character `{ch}` (US ASCII layout only)",
                            index + 1
                        ));
                    }
                }
            }
            MacroStep::Delay { .. } => {}
        }
    }
    Ok(())
}

/// Whether a mouse action can be emitted through uinput rather than requiring
/// device-level handling.
pub fn is_injectable_button(action: MouseAction) -> bool {
    matches!(
        action,
        MouseAction::Left
            | MouseAction::Right
            | MouseAction::Middle
            | MouseAction::Back
            | MouseAction::Forward
            | MouseAction::ScrollUp
            | MouseAction::ScrollDown
            | MouseAction::ScrollLeft
            | MouseAction::ScrollRight
    )
}

/// Compiles an ordered step list into timed Linux input event steps.
pub fn compile_steps(steps: &[MacroStep]) -> Result<Vec<PlannedStep>, String> {
    let mut planned = Vec::new();
    for step in steps {
        match step {
            MacroStep::Key { binding, delay_ms } => planned.push(PlannedStep {
                events: action_events(&ButtonAction::Keyboard(*binding)),
                delay_ms: *delay_ms,
            }),
            MacroStep::KeyDown { binding, delay_ms } => planned.push(PlannedStep {
                events: binding_down_events(*binding),
                delay_ms: *delay_ms,
            }),
            MacroStep::KeyUp { binding, delay_ms } => planned.push(PlannedStep {
                events: binding_up_events(*binding),
                delay_ms: *delay_ms,
            }),
            MacroStep::Button { action, delay_ms } => planned.push(PlannedStep {
                events: action_events(&ButtonAction::Mouse(*action)),
                delay_ms: *delay_ms,
            }),
            MacroStep::Delay { delay_ms } => planned.push(PlannedStep {
                events: Vec::new(),
                delay_ms: *delay_ms,
            }),
            MacroStep::Text { text, delay_ms } => {
                let chars: Vec<char> = text.chars().collect();
                for (index, ch) in chars.iter().enumerate() {
                    let (key, shift) = char_binding(*ch)
                        .ok_or_else(|| format!("Unsupported text character `{ch}`"))?;
                    let modifiers = KeyModifiers::new(false, shift, false, false);
                    planned.push(PlannedStep {
                        events: action_events(&ButtonAction::Keyboard(KeyboardBinding::new(
                            modifiers, key,
                        ))),
                        delay_ms: if index + 1 == chars.len() {
                            *delay_ms
                        } else {
                            0
                        },
                    });
                }
            }
        }
    }
    Ok(planned)
}

/// Plans the primary/phases step sequence of one macro.
///
/// Legacy callers use this for validation and summary; actual playback compiles
/// all sequence phases separately in `macro_playback`.
pub fn plan_macro(
    def: &MacroDefinition,
    _library: &[MacroDefinition],
) -> Result<Vec<PlannedStep>, String> {
    validate_definition(def)?;
    let steps = if def.mode == MacroMode::Sequence {
        def.sequence_phases().on_press
    } else {
        def.steps.clone()
    };
    compile_steps(&steps)
}

/// Validates every entry in a candidate library and plans each macro.
pub fn validate_library(library: &[MacroDefinition]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for def in library {
        if def.id.trim().is_empty() {
            return Err("Macro id cannot be empty".into());
        }
        if !seen.insert(def.id.as_str()) {
            return Err(format!("Duplicate macro id `{}`", def.id));
        }
        plan_macro(def, library)?;
    }
    Ok(())
}

/// Maps a printable US-layout character to a HID usage and shift flag.
fn char_binding(ch: char) -> Option<(Key, bool)> {
    if ch == '\n' {
        return Some((Key::Enter, false));
    }
    if ch == '\t' {
        return Some((Key::Tab, false));
    }
    if ch == ' ' {
        return Some((Key::Space, false));
    }
    if ch.is_ascii_lowercase() {
        return Some((Key::Raw(0x04 + (ch as u16 - 'a' as u16)), false));
    }
    if ch.is_ascii_uppercase() {
        return Some((Key::Raw(0x04 + (ch as u16 - 'A' as u16)), true));
    }
    if ('1'..='9').contains(&ch) {
        return Some((Key::Raw(0x1E + (ch as u16 - '1' as u16)), false));
    }
    if ch == '0' {
        return Some((Key::Raw(0x27), false));
    }
    let (usage, shift) = match ch {
        '!' => (0x1E, true),
        '@' => (0x1F, true),
        '#' => (0x20, true),
        '$' => (0x21, true),
        '%' => (0x22, true),
        '^' => (0x23, true),
        '&' => (0x24, true),
        '*' => (0x25, true),
        '(' => (0x26, true),
        ')' => (0x27, true),
        '-' => (0x2D, false),
        '_' => (0x2D, true),
        '=' => (0x2E, false),
        '+' => (0x2E, true),
        '[' => (0x2F, false),
        '{' => (0x2F, true),
        ']' => (0x30, false),
        '}' => (0x30, true),
        '\\' => (0x31, false),
        '|' => (0x31, true),
        ';' => (0x33, false),
        ':' => (0x33, true),
        '\'' => (0x34, false),
        '"' => (0x34, true),
        '`' => (0x35, false),
        '~' => (0x35, true),
        ',' => (0x36, false),
        '<' => (0x36, true),
        '.' => (0x37, false),
        '>' => (0x37, true),
        '/' => (0x38, false),
        '?' => (0x38, true),
        _ => return None,
    };
    Some((Key::Raw(usage), shift))
}

/// Standard 1-based slot used by the mouse stage for common physical buttons.
pub fn button_slot(action: MouseAction) -> Option<u8> {
    Some(match action {
        MouseAction::Left => 1,
        MouseAction::Right => 2,
        MouseAction::Middle => 3,
        MouseAction::Back => 4,
        MouseAction::Forward => 5,
        _ => return None,
    })
}

/// Delay policy used while recording physical input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RecordDelayMode {
    /// Preserve the real elapsed time between events.
    #[default]
    Actual,
    /// Give every recorded step the same fixed delay in milliseconds.
    Fixed(u16),
}

/// Options supplied with a Record request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecordOptions {
    #[serde(default)]
    pub delay_mode: RecordDelayMode,
}

/// Result of feeding one passive input event to the recorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderControl {
    Continue,
    Stop,
}

/// Converts timestamped key/button/scroll events into an ordered macro timeline.
///
/// Keys are recorded as explicit Key Down / Key Up pairs so held modifiers and
/// holds work exactly like the recorded gesture. Mouse buttons are recorded as
/// click steps and wheel motion as scroll steps.
#[derive(Debug, Default)]
pub struct Recorder {
    steps: Vec<MacroStep>,
    skipped: u32,
    /// Key codes currently held down, in recording order.
    held_keys: Vec<u16>,
    last_event_ms: Option<u64>,
    delay_mode: RecordDelayMode,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_options(options: RecordOptions) -> Self {
        Self {
            delay_mode: options.delay_mode,
            ..Self::default()
        }
    }

    /// Processes one captured event, returning `Stop` for the reserved Pause key.
    pub fn feed(&mut self, event: CapturedInput) -> RecorderControl {
        match event.kind {
            CapturedInputKind::Key { code, state } => {
                if state != 0 && state != 1 {
                    return RecorderControl::Continue;
                }
                if code == key_to_evdev(Key::Pause).unwrap_or(119) {
                    return if state == 1 {
                        RecorderControl::Stop
                    } else {
                        RecorderControl::Continue
                    };
                }
                if let Some(action) = mouse_action_from_evdev(code) {
                    if state == 1 {
                        self.commit(
                            MacroStep::Button {
                                action,
                                delay_ms: 0,
                            },
                            event.timestamp_ms,
                        );
                    }
                    return RecorderControl::Continue;
                }
                let Some(key) = lxhub_daemon::evdev::evdev_to_key(code) else {
                    self.skipped = self.skipped.saturating_add(1);
                    return RecorderControl::Continue;
                };
                let binding = KeyboardBinding::new(KeyModifiers::NONE, key);
                if state == 1 {
                    if !self.held_keys.contains(&code) {
                        self.held_keys.push(code);
                        self.commit(
                            MacroStep::KeyDown {
                                binding,
                                delay_ms: 0,
                            },
                            event.timestamp_ms,
                        );
                    }
                } else if let Some(position) = self.held_keys.iter().position(|held| *held == code)
                {
                    self.held_keys.remove(position);
                    self.commit(
                        MacroStep::KeyUp {
                            binding,
                            delay_ms: 0,
                        },
                        event.timestamp_ms,
                    );
                }
            }
            CapturedInputKind::Relative { code, value } => {
                if value == 0 || (code != REL_WHEEL && code != REL_HWHEEL) {
                    self.skipped = self.skipped.saturating_add(1);
                    return RecorderControl::Continue;
                }
                let action = match (code, value.signum()) {
                    (REL_WHEEL, 1) => MouseAction::ScrollUp,
                    (REL_WHEEL, -1) => MouseAction::ScrollDown,
                    (REL_HWHEEL, -1) => MouseAction::ScrollLeft,
                    (REL_HWHEEL, 1) => MouseAction::ScrollRight,
                    _ => {
                        self.skipped = self.skipped.saturating_add(1);
                        return RecorderControl::Continue;
                    }
                };
                self.commit(
                    MacroStep::Button {
                        action,
                        delay_ms: 0,
                    },
                    event.timestamp_ms,
                );
            }
        }
        RecorderControl::Continue
    }

    fn commit(&mut self, mut step: MacroStep, event_ms: u64) {
        if let Some(previous_ms) = self.last_event_ms {
            let gap = event_ms.saturating_sub(previous_ms).min(u16::MAX as u64) as u16;
            if let Some(last) = self.steps.last_mut() {
                match self.delay_mode {
                    RecordDelayMode::Actual => last.set_delay_ms(gap),
                    RecordDelayMode::Fixed(_) => {}
                }
            }
        }
        if let RecordDelayMode::Fixed(delay) = self.delay_mode {
            step.set_delay_ms(delay);
        }
        self.steps.push(step);
        self.last_event_ms = Some(event_ms);
    }

    /// Releases still-held keys and returns the recorded timeline.
    pub fn finish(&mut self) -> (Vec<MacroStep>, u32) {
        let held = std::mem::take(&mut self.held_keys);
        for code in held {
            if let Some(key) = lxhub_daemon::evdev::evdev_to_key(code) {
                let now = self
                    .last_event_ms
                    .map(|last| last.saturating_add(1))
                    .unwrap_or(0);
                self.commit(
                    MacroStep::KeyUp {
                        binding: KeyboardBinding::new(KeyModifiers::NONE, key),
                        delay_ms: 0,
                    },
                    now,
                );
            }
        }
        self.last_event_ms = None;
        let skipped = self.skipped;
        self.skipped = 0;
        (std::mem::take(&mut self.steps), skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lxhub-macro-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn key_step(key: Key, ctrl: bool, delay_ms: u16) -> MacroStep {
        MacroStep::Key {
            binding: KeyboardBinding::new(KeyModifiers::new(ctrl, false, false, false), key),
            delay_ms,
        }
    }

    #[test]
    fn library_round_trips_all_modes_and_step_kinds() {
        let dir = temp_dir("roundtrip");
        let path = library_path(&dir);
        let macros = vec![
            MacroDefinition {
                id: "once".into(),
                name: "Once".into(),
                mode: MacroMode::Once,
                sequence: None,
                steps: vec![
                    key_step(Key::A, false, 25),
                    MacroStep::Button {
                        action: MouseAction::Left,
                        delay_ms: 40,
                    },
                    MacroStep::Text {
                        text: "Hi!\n".into(),
                        delay_ms: 10,
                    },
                ],
            },
            MacroDefinition {
                id: "repeat".into(),
                name: "Repeat".into(),
                mode: MacroMode::Repeat,
                sequence: None,
                steps: vec![key_step(Key::Enter, false, 0)],
            },
            MacroDefinition {
                id: "toggle".into(),
                name: "Toggle".into(),
                mode: MacroMode::Toggle,
                sequence: None,
                steps: vec![MacroStep::Button {
                    action: MouseAction::ScrollDown,
                    delay_ms: 5,
                }],
            },
            MacroDefinition {
                id: "seq".into(),
                name: "Sequence".into(),
                mode: MacroMode::Sequence,
                sequence: None,
                steps: vec![key_step(Key::Escape, true, 65535)],
            },
        ];
        save_library(&path, &macros).unwrap();
        let loaded = load_library(&path).unwrap();
        assert_eq!(loaded, macros);

        let json = fs::read_to_string(&path).unwrap();
        assert!(json.contains("\"kind\": \"text\""));
        assert!(json.contains("\"delayMs\": 25"));
    }

    #[test]
    fn new_definitions_default_to_no_repeat_when_mode_is_missing() {
        let def: MacroDefinition = serde_json::from_str(
            r#"{"id":"m1","name":"LMB","steps":[{"kind":"button","action":"left","delayMs":0}]}"#,
        )
        .unwrap();
        assert_eq!(def.mode, MacroMode::Once);
        let draft: MacroDraft = serde_json::from_str(
            r#"{"id":"","name":"LMB","steps":[{"kind":"button","action":"left","delayMs":0}]}"#,
        )
        .unwrap();
        assert_eq!(draft.mode, MacroMode::Once);
    }

    #[test]
    fn missing_library_is_empty_and_corrupt_is_not_overwritten() {
        let dir = temp_dir("corrupt");
        let path = library_path(&dir);
        assert!(load_library(&path).unwrap().is_empty());

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{ not json").unwrap();
        assert!(load_library(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
    }

    #[test]
    fn planner_expands_text_and_preserves_step_delays() {
        let def = MacroDefinition {
            id: "text".into(),
            name: "Type".into(),
            mode: MacroMode::Once,
            sequence: None,
            steps: vec![
                MacroStep::Text {
                    text: "A!".into(),
                    delay_ms: 90,
                },
                key_step(Key::B, false, 10),
            ],
        };
        let planned = plan_macro(&def, std::slice::from_ref(&def)).unwrap();
        assert_eq!(planned.len(), 3);
        assert_eq!(planned[0].delay_ms, 0);
        assert_eq!(planned[1].delay_ms, 90);
        assert_eq!(planned[2].delay_ms, 10);
        assert!(!planned[0].events.is_empty());
    }

    #[test]
    fn rejects_empty_and_unsupported_definitions() {
        let mut def = MacroDefinition {
            id: "x".into(),
            name: " ".into(),
            mode: MacroMode::Once,
            sequence: None,
            steps: vec![key_step(Key::A, false, 0)],
        };
        assert!(validate_definition(&def).is_err());
        def.name = "ok".into();
        def.steps = vec![MacroStep::Text {
            text: "ż".into(),
            delay_ms: 0,
        }];
        assert!(validate_definition(&def).is_err());
        def.steps = vec![MacroStep::Button {
            action: MouseAction::DpiUp,
            delay_ms: 0,
        }];
        assert!(validate_definition(&def).is_err());
    }

    #[test]
    fn recorder_combines_chords_records_gaps_and_releases_held_keys() {
        let mut recorder = Recorder::new();
        recorder.feed(CapturedInput {
            timestamp_ms: 100,
            kind: CapturedInputKind::Key { code: 29, state: 1 },
        });
        recorder.feed(CapturedInput {
            timestamp_ms: 110,
            kind: CapturedInputKind::Key { code: 46, state: 1 },
        });
        recorder.feed(CapturedInput {
            timestamp_ms: 140,
            kind: CapturedInputKind::Key { code: 46, state: 0 },
        });
        recorder.feed(CapturedInput {
            timestamp_ms: 300,
            kind: CapturedInputKind::Key {
                code: 0x110,
                state: 1,
            },
        });
        let (steps, skipped) = recorder.finish();
        assert_eq!(skipped, 0);
        assert_eq!(steps.len(), 5);
        assert_eq!(steps[0].delay_ms(), 10);
        match &steps[0] {
            MacroStep::KeyDown { binding, .. } => assert_eq!(binding.key, Key::LeftCtrl),
            _ => panic!("expected ctrl key down"),
        }
        match &steps[1] {
            MacroStep::KeyDown { binding, .. } => {
                assert_eq!(binding.key, Key::C);
                assert_eq!(steps[1].delay_ms(), 30);
            }
            _ => panic!("expected C key down"),
        }
        match &steps[2] {
            MacroStep::KeyUp { binding, .. } => assert_eq!(binding.key, Key::C),
            _ => panic!("expected C key up"),
        }
        match &steps[3] {
            MacroStep::Button { action, .. } => assert_eq!(*action, MouseAction::Left),
            _ => panic!("expected mouse button step"),
        }
        match &steps[4] {
            MacroStep::KeyUp { binding, .. } => assert_eq!(binding.key, Key::LeftCtrl),
            _ => panic!("expected ctrl key up release"),
        }
    }

    #[test]
    fn recorder_handles_wheel_and_reserved_stop_key() {
        let mut recorder = Recorder::new();
        recorder.feed(CapturedInput {
            timestamp_ms: 100,
            kind: CapturedInputKind::Key {
                code: 0x110,
                state: 1,
            },
        });
        recorder.feed(CapturedInput {
            timestamp_ms: 120,
            kind: CapturedInputKind::Key {
                code: 0x110,
                state: 0,
            },
        });
        recorder.feed(CapturedInput {
            timestamp_ms: 200,
            kind: CapturedInputKind::Relative {
                code: REL_WHEEL,
                value: 1,
            },
        });
        let control = recorder.feed(CapturedInput {
            timestamp_ms: 300,
            kind: CapturedInputKind::Key {
                code: 119,
                state: 1,
            },
        });
        assert_eq!(control, RecorderControl::Stop);
        let (steps, _) = recorder.finish();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].delay_ms(), 100);
        assert!(matches!(
            steps[1],
            MacroStep::Button {
                action: MouseAction::ScrollUp,
                ..
            }
        ));
    }

    #[test]
    fn validation_uses_the_daemon_planner_and_rejects_unsupported_keys() {
        let def = MacroDefinition {
            id: "copy".into(),
            name: "Copy".into(),
            mode: MacroMode::Once,
            sequence: None,
            steps: vec![key_step(Key::C, true, 20)],
        };
        let planned = plan_macro(&def, std::slice::from_ref(&def)).unwrap();
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].delay_ms, 20);

        let bad = MacroDefinition {
            id: "unused".into(),
            name: "Unused".into(),
            mode: MacroMode::Once,
            sequence: None,
            steps: vec![MacroStep::Key {
                binding: KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x9999)),
                delay_ms: 0,
            }],
        };
        assert!(validate_definition(&bad).is_err());
    }
}

//! Macro expansion into concrete input events with recursion/nesting guards.

use std::collections::{HashMap, HashSet};

use lxhub_core::{ButtonAction, Macro};

use crate::error::{DaemonError, Result};
use crate::evdev::{PlannedStep, action_events};

/// Default maximum nesting depth for macros referencing other macros.
const DEFAULT_MAX_DEPTH: usize = 8;

/// Expands macros into concrete input events for a uinput device.
#[derive(Debug, Clone)]
pub struct MacroPlanner {
    macros: HashMap<String, Macro>,
    max_depth: usize,
}

impl Default for MacroPlanner {
    fn default() -> Self {
        Self {
            macros: HashMap::new(),
            max_depth: DEFAULT_MAX_DEPTH,
        }
    }
}

impl MacroPlanner {
    /// Builds a planner from a macro library (later duplicates overwrite earlier).
    pub fn new(macros: impl IntoIterator<Item = Macro>) -> Self {
        Self {
            macros: macros.into_iter().map(|m| (m.id.clone(), m)).collect(),
            max_depth: DEFAULT_MAX_DEPTH,
        }
    }

    /// Looks up a macro by id.
    pub fn get(&self, id: &str) -> Option<&Macro> {
        self.macros.get(id)
    }

    /// The maximum macro nesting depth before planning fails.
    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Overrides the nesting-depth guard.
    pub fn set_max_depth(&mut self, depth: usize) {
        self.max_depth = depth;
    }

    /// Plans a macro by id into an ordered list of steps.
    pub fn plan(&self, macro_id: &str) -> Result<Vec<PlannedStep>> {
        let mut out = Vec::new();
        let mut stack = HashSet::new();
        self.expand(macro_id, 0, &mut stack, &mut out)?;
        Ok(out)
    }

    fn expand(
        &self,
        macro_id: &str,
        depth: usize,
        stack: &mut HashSet<String>,
        out: &mut Vec<PlannedStep>,
    ) -> Result<()> {
        if depth >= self.max_depth || !stack.insert(macro_id.to_string()) {
            return Err(DaemonError::Macro(format!(
                "recursion or nesting limit reached at `{macro_id}`"
            )));
        }
        let mac = self
            .macros
            .get(macro_id)
            .ok_or_else(|| DaemonError::Macro(format!("unknown macro `{macro_id}`")))?;
        for event in &mac.events {
            match &event.action {
                ButtonAction::Macro(nested) => {
                    self.expand(nested, depth + 1, stack, out)?;
                    if event.delay_ms > 0 {
                        out.push(PlannedStep {
                            events: Vec::new(),
                            delay_ms: event.delay_ms,
                        });
                    }
                }
                other => out.push(PlannedStep {
                    events: action_events(other),
                    delay_ms: event.delay_ms,
                }),
            }
        }
        stack.remove(macro_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evdev::REL_WHEEL;
    use lxhub_core::{Key, KeyModifiers, KeyboardBinding, MacroEvent, MediaKey, MouseAction};

    fn mac(id: &str, events: Vec<MacroEvent>) -> Macro {
        Macro {
            id: id.to_string(),
            name: id.to_string(),
            events,
        }
    }

    fn kb(key: Key, ctrl: bool, delay_ms: u16) -> MacroEvent {
        let modifiers = KeyModifiers::new(ctrl, false, false, false);
        MacroEvent {
            action: ButtonAction::Keyboard(KeyboardBinding::new(modifiers, key)),
            delay_ms,
        }
    }

    #[test]
    fn plans_a_keyboard_combo() {
        let planner = MacroPlanner::new(vec![mac("copy", vec![kb(Key::C, true, 50)])]);
        let steps = planner.plan("copy").unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].delay_ms, 50);
        assert_eq!(steps[0].events.len(), 6);
        assert_eq!(steps[0].events[0].code, 29); // LeftCtrl down
        assert_eq!(steps[0].events[1].code, 46); // C down
    }

    #[test]
    fn plans_mouse_and_scroll_steps() {
        let planner = MacroPlanner::new(vec![mac(
            "clicks",
            vec![
                MacroEvent {
                    action: ButtonAction::Mouse(MouseAction::Left),
                    delay_ms: 10,
                },
                MacroEvent {
                    action: ButtonAction::Mouse(MouseAction::ScrollUp),
                    delay_ms: 0,
                },
            ],
        )]);
        let steps = planner.plan("clicks").unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].events[0].code, 0x110);
        assert_eq!(steps[1].events[0].code, REL_WHEEL);
        assert_eq!(steps[1].events[0].value, 1);
    }

    #[test]
    fn internal_actions_keep_their_delay_with_no_events() {
        let planner = MacroPlanner::new(vec![mac(
            "internal",
            vec![MacroEvent {
                action: ButtonAction::Mouse(MouseAction::DpiUp),
                delay_ms: 250,
            }],
        )]);
        let steps = planner.plan("internal").unwrap();
        assert_eq!(steps.len(), 1);
        assert!(steps[0].events.is_empty());
        assert_eq!(steps[0].delay_ms, 250);
    }

    #[test]
    fn unknown_macro_is_an_error() {
        let planner = MacroPlanner::default();
        assert!(planner.plan("missing").is_err());
    }

    #[test]
    fn nested_macros_expand_in_order_with_outer_delay() {
        let nested = mac("inner", vec![kb(Key::A, false, 5)]);
        let outer = mac(
            "outer",
            vec![
                kb(Key::B, false, 1),
                MacroEvent {
                    action: ButtonAction::Macro("inner".into()),
                    delay_ms: 7,
                },
                kb(Key::D, false, 2),
            ],
        );
        let planner = MacroPlanner::new(vec![nested, outer]);
        let steps = planner.plan("outer").unwrap();
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].events[0].code, 48); // B
        assert_eq!(steps[1].events[0].code, 30); // A (inner)
        assert_eq!(steps[1].delay_ms, 5);
        assert!(steps[2].events.is_empty()); // outer delay
        assert_eq!(steps[2].delay_ms, 7);
        assert_eq!(steps[3].events[0].code, 32); // D
    }

    #[test]
    fn self_recursion_is_rejected() {
        let planner = MacroPlanner::new(vec![mac(
            "loop",
            vec![MacroEvent {
                action: ButtonAction::Macro("loop".into()),
                delay_ms: 0,
            }],
        )]);
        assert!(planner.plan("loop").is_err());
    }

    #[test]
    fn mutual_recursion_is_rejected() {
        let a = mac(
            "a",
            vec![MacroEvent {
                action: ButtonAction::Macro("b".into()),
                delay_ms: 0,
            }],
        );
        let b = mac(
            "b",
            vec![MacroEvent {
                action: ButtonAction::Macro("a".into()),
                delay_ms: 0,
            }],
        );
        let planner = MacroPlanner::new(vec![a, b]);
        assert!(planner.plan("a").is_err());
    }

    #[test]
    fn nesting_limit_is_enforced() {
        let inner = mac("inner", vec![kb(Key::A, false, 0)]);
        let outer = mac(
            "outer",
            vec![MacroEvent {
                action: ButtonAction::Macro("inner".into()),
                delay_ms: 0,
            }],
        );
        let mut planner = MacroPlanner::new(vec![inner, outer]);
        planner.set_max_depth(1);
        assert_eq!(planner.max_depth(), 1);
        assert!(planner.plan("outer").is_err());
    }

    #[test]
    fn media_macro_emits_media_key() {
        let planner = MacroPlanner::new(vec![mac(
            "media",
            vec![MacroEvent {
                action: ButtonAction::Media(MediaKey::Mute),
                delay_ms: 0,
            }],
        )]);
        let steps = planner.plan("media").unwrap();
        assert_eq!(steps[0].events[0].code, 113);
        assert!(planner.get("media").is_some());
    }
}

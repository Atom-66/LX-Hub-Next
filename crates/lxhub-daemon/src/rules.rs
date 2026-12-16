//! Active-window / Steam game rule engine mapping focused apps to profile slots.

use crate::config::{AppMatcher, WindowRule};

/// The focused-application context evaluated by the rule engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppContext<'a> {
    /// Case-insensitive process name of the focused window.
    pub process: Option<&'a str>,
    /// Window title of the focused window.
    pub window_title: Option<&'a str>,
    /// Steam application id when the focused app is a Steam game.
    pub steam_app_id: Option<u32>,
}

impl<'a> AppContext<'a> {
    /// Creates an empty context (matches nothing).
    pub fn new() -> Self {
        Self::default()
    }
}

impl AppMatcher {
    /// Returns `true` when every populated criterion matches `ctx`.
    ///
    /// An empty matcher never matches.
    pub fn matches(&self, ctx: &AppContext<'_>) -> bool {
        if self.is_empty() {
            return false;
        }
        if let Some(app_id) = self.steam_app_id
            && ctx.steam_app_id != Some(app_id)
        {
            return false;
        }
        if let Some(process) = &self.process {
            match ctx.process {
                Some(actual) if actual.eq_ignore_ascii_case(process) => {}
                _ => return false,
            }
        }
        if let Some(title) = &self.window_title {
            match ctx.window_title {
                Some(actual) if actual.to_lowercase().contains(&title.to_lowercase()) => {}
                _ => return false,
            }
        }
        true
    }

    /// Specificity weight used to prefer the most specific matching rule.
    pub fn specificity(&self) -> u32 {
        let mut score = 0;
        if self.steam_app_id.is_some() {
            score += 100;
        }
        if self.process.is_some() {
            score += 10;
        }
        if self.window_title.is_some() {
            score += 1;
        }
        score
    }
}

/// Evaluates window/Steam rules and resolves the most specific match.
#[derive(Debug, Clone, Default)]
pub struct RuleEngine {
    rules: Vec<WindowRule>,
}

impl RuleEngine {
    /// Creates an engine from a rule table.
    pub fn new(rules: Vec<WindowRule>) -> Self {
        Self { rules }
    }

    /// The configured rules, in declaration order.
    pub fn rules(&self) -> &[WindowRule] {
        &self.rules
    }

    /// Returns the profile slot of the most specific matching rule.
    ///
    /// Ties are broken by declaration order (first rule wins).
    pub fn resolve(&self, ctx: &AppContext<'_>) -> Option<u8> {
        let mut best: Option<(u32, u8)> = None;
        for rule in &self.rules {
            if !rule.matcher.matches(ctx) {
                continue;
            }
            let score = rule.matcher.specificity();
            match best {
                Some((best_score, _)) if score <= best_score => {}
                _ => best = Some((score, rule.profile_slot)),
            }
        }
        best.map(|(_, slot)| slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, matcher: AppMatcher, slot: u8) -> WindowRule {
        WindowRule {
            name: name.to_string(),
            matcher,
            profile_slot: slot,
        }
    }

    fn steam(app_id: u32) -> AppMatcher {
        AppMatcher {
            steam_app_id: Some(app_id),
            ..AppMatcher::default()
        }
    }

    fn process(name: &str) -> AppMatcher {
        AppMatcher {
            process: Some(name.to_string()),
            ..AppMatcher::default()
        }
    }

    fn title(text: &str) -> AppMatcher {
        AppMatcher {
            window_title: Some(text.to_string()),
            ..AppMatcher::default()
        }
    }

    #[test]
    fn empty_matcher_never_matches() {
        let ctx = AppContext {
            process: Some("cs2"),
            window_title: Some("x"),
            steam_app_id: Some(1),
        };
        assert!(!AppMatcher::default().matches(&ctx));
        assert_eq!(AppMatcher::default().specificity(), 0);
    }

    #[test]
    fn steam_rule_matches_by_app_id() {
        let m = steam(730);
        assert!(m.matches(&AppContext {
            steam_app_id: Some(730),
            ..AppContext::default()
        }));
        assert!(!m.matches(&AppContext {
            steam_app_id: Some(440),
            ..AppContext::default()
        }));
        assert!(!m.matches(&AppContext::default()));
        assert_eq!(m.specificity(), 100);
    }

    #[test]
    fn process_is_case_insensitive() {
        let m = process("CS2");
        assert!(m.matches(&AppContext {
            process: Some("cs2"),
            ..AppContext::default()
        }));
        assert!(!m.matches(&AppContext {
            process: Some("dota2"),
            ..AppContext::default()
        }));
        assert_eq!(m.specificity(), 10);
    }

    #[test]
    fn title_is_case_insensitive_substring() {
        let m = title("resident evil");
        assert!(m.matches(&AppContext {
            window_title: Some("RESIDENT EVIL 2"),
            ..AppContext::default()
        }));
        assert!(!m.matches(&AppContext {
            window_title: Some("Factorio"),
            ..AppContext::default()
        }));
        assert_eq!(m.specificity(), 1);
    }

    #[test]
    fn all_criteria_must_match() {
        let m = AppMatcher {
            process: Some("cs2".into()),
            window_title: Some("premier".into()),
            steam_app_id: Some(730),
        };
        let ctx = AppContext {
            process: Some("cs2"),
            window_title: Some("CS2 Premier"),
            steam_app_id: Some(730),
        };
        assert!(m.matches(&ctx));
        // Dropping any single criterion makes the match fail.
        assert!(!m.matches(&AppContext {
            process: None,
            window_title: Some("CS2 Premier"),
            steam_app_id: Some(730),
        }));
        assert!(!m.matches(&AppContext {
            process: Some("cs2"),
            window_title: Some("CS2 Premier"),
            steam_app_id: None,
        }));
        assert!(!m.matches(&AppContext {
            process: Some("cs2"),
            window_title: None,
            steam_app_id: Some(730),
        }));
        assert_eq!(m.specificity(), 111);
    }

    #[test]
    fn most_specific_rule_wins_regardless_of_order() {
        let engine = RuleEngine::new(vec![
            rule(
                "process+title",
                AppMatcher {
                    process: Some("cs2".into()),
                    window_title: Some("counter".into()),
                    steam_app_id: None,
                },
                2,
            ),
            rule("steam", steam(730), 1),
        ]);
        let ctx = AppContext {
            process: Some("cs2"),
            window_title: Some("Counter-Strike"),
            steam_app_id: Some(730),
        };
        assert_eq!(engine.resolve(&ctx), Some(1));
    }

    #[test]
    fn process_beats_title_and_ties_use_first_declared() {
        let engine = RuleEngine::new(vec![
            rule("title", title("Resident Evil"), 3),
            rule("process", process("re2"), 4),
            rule("process-dup", process("re2"), 5),
        ]);
        let ctx = AppContext {
            process: Some("re2"),
            window_title: Some("Resident Evil 2"),
            steam_app_id: None,
        };
        assert_eq!(engine.resolve(&ctx), Some(4));
    }

    #[test]
    fn unmatched_context_resolves_to_none() {
        let engine = RuleEngine::new(vec![rule("steam", steam(730), 1)]);
        assert_eq!(engine.resolve(&AppContext::default()), None);
        assert_eq!(engine.resolve(&AppContext::new()), None);
        assert_eq!(engine.rules().len(), 1);
        assert_eq!(RuleEngine::default().resolve(&AppContext::default()), None);
    }
}

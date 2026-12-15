//! Flexible, cooldown-guarded automation rules for schedules and power-state triggers.

use crate::PerformanceProfile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Condition that triggers an [`AutomationRule`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutomationTrigger {
    /// Active when local hour (`0..=23`) falls inside `[start_hour, end_hour]` (supports midnight wrap, e.g. `20..=6`).
    TimeWindow { start_hour: u8, end_hour: u8 },
    /// Active while running on battery power.
    OnBattery,
    /// Active while connected to AC / mains power.
    OnAcPower,
    /// Active when the foreground window belongs to a matching process name (e.g. `vlc` or `obs64.exe`).
    ForegroundApp { process_name: String },
}

fn normalize_process_name(name: &str) -> String {
    let trimmed = name.trim().to_ascii_lowercase();
    trimmed.strip_suffix(".exe").unwrap_or(&trimmed).to_string()
}

impl AutomationTrigger {
    pub fn matches(&self, local_hour: u8, on_battery: bool, foreground_process: &str) -> bool {
        match self {
            Self::TimeWindow {
                start_hour,
                end_hour,
            } => {
                let h = local_hour % 24;
                let s = start_hour % 24;
                let e = end_hour % 24;
                if s <= e {
                    h >= s && h <= e
                } else {
                    h >= s || h <= e
                }
            }
            Self::OnBattery => on_battery,
            Self::OnAcPower => !on_battery,
            Self::ForegroundApp { process_name } => {
                let target = normalize_process_name(process_name);
                let fg = normalize_process_name(foreground_process);
                !target.is_empty() && fg == target
            }
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::TimeWindow {
                start_hour,
                end_hour,
            } => format!("Time {:02}:00–{:02}:59", start_hour % 24, end_hour % 24),
            Self::OnBattery => "On battery power".to_string(),
            Self::OnAcPower => "On AC power".to_string(),
            Self::ForegroundApp { process_name } => format!("App active: {process_name}"),
        }
    }
}

/// Action executed when an [`AutomationRule`] fires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutomationAction {
    SetProfile {
        profile: PerformanceProfile,
    },
    ApplyPlaylist {
        playlist_id: String,
        #[serde(default)]
        monitor: Option<String>,
    },
    QuietMode {
        mute: bool,
        #[serde(default)]
        target_fps: Option<u32>,
    },
}

impl AutomationAction {
    pub fn describe(&self) -> String {
        match self {
            Self::SetProfile { profile } => format!("Switch profile to {profile:?}"),
            Self::ApplyPlaylist {
                playlist_id,
                monitor,
            } => match monitor.as_deref() {
                Some(m) => format!("Use playlist '{playlist_id}' on {m}"),
                None => format!("Use playlist '{playlist_id}'"),
            },
            Self::QuietMode { mute, target_fps } => match (mute, target_fps) {
                (true, Some(fps)) => format!("Quiet mode (mute + {fps} FPS)"),
                (true, None) => "Quiet mode (mute audio)".to_string(),
                (false, Some(fps)) => format!("Cap FPS to {fps}"),
                (false, None) => "Unmute audio".to_string(),
            },
        }
    }
}

/// User-configured automation rule with per-rule cooldown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub trigger: AutomationTrigger,
    pub action: AutomationAction,
    #[serde(default = "default_cooldown_secs")]
    pub cooldown_secs: u64,
}

fn default_true() -> bool {
    true
}

fn default_cooldown_secs() -> u64 {
    300
}

/// Result emitted when a rule transitions to active and passes its cooldown check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiredAutomationRule {
    pub rule_id: String,
    pub rule_name: String,
    pub action: AutomationAction,
    pub explanation: String,
}

/// Stateful evaluator that tracks rule activation edges and enforces cooldowns.
#[derive(Debug, Default)]
pub struct AutomationEngine {
    last_fired: HashMap<String, Instant>,
    active_state: HashMap<String, bool>,
}

impl AutomationEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluates `rules` and returns the first newly-activated rule whose cooldown has elapsed.
    pub fn evaluate(
        &mut self,
        rules: &[AutomationRule],
        local_hour: u8,
        on_battery: bool,
        foreground_process: &str,
        now: Instant,
    ) -> Option<FiredAutomationRule> {
        let mut fired: Option<FiredAutomationRule> = None;
        for rule in rules {
            if !rule.enabled {
                self.active_state.insert(rule.id.clone(), false);
                continue;
            }
            let currently_matches =
                rule.trigger
                    .matches(local_hour, on_battery, foreground_process);
            let was_active = self.active_state.get(&rule.id).copied().unwrap_or(false);
            self.active_state.insert(rule.id.clone(), currently_matches);

            if !currently_matches || was_active || fired.is_some() {
                continue;
            }

            let cooldown = Duration::from_secs(rule.cooldown_secs);
            let on_cooldown = self
                .last_fired
                .get(&rule.id)
                .is_some_and(|prev| now.saturating_duration_since(*prev) < cooldown);
            if on_cooldown {
                continue;
            }

            self.last_fired.insert(rule.id.clone(), now);
            let explanation = format!(
                "{}: {} -> {}",
                rule.name,
                rule.trigger.describe(),
                rule.action.describe()
            );
            fired = Some(FiredAutomationRule {
                rule_id: rule.id.clone(),
                rule_name: rule.name.clone(),
                action: rule.action.clone(),
                explanation,
            });
        }
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_window_handles_same_day_and_midnight_wrap() {
        let evening = AutomationTrigger::TimeWindow {
            start_hour: 20,
            end_hour: 6,
        };
        assert!(evening.matches(20, false, ""));
        assert!(evening.matches(23, false, ""));
        assert!(evening.matches(0, false, ""));
        assert!(evening.matches(6, false, ""));
        assert!(!evening.matches(7, false, ""));
        assert!(!evening.matches(19, false, ""));

        let daytime = AutomationTrigger::TimeWindow {
            start_hour: 9,
            end_hour: 17,
        };
        assert!(daytime.matches(9, false, ""));
        assert!(daytime.matches(17, false, ""));
        assert!(!daytime.matches(18, false, ""));

        let app = AutomationTrigger::ForegroundApp {
            process_name: "POWERPNT.EXE".into(),
        };
        assert!(app.matches(12, false, "powerpnt"));
        assert!(!app.matches(12, false, "chrome.exe"));
    }

    #[test]
    fn engine_enforces_cooldown_and_emits_explanation() {
        let t0 = Instant::now();
        let mut engine = AutomationEngine::new();
        let rules = vec![AutomationRule {
            id: "bat-quiet".into(),
            name: "Battery Quiet Mode".into(),
            enabled: true,
            trigger: AutomationTrigger::OnBattery,
            action: AutomationAction::QuietMode {
                mute: true,
                target_fps: Some(24),
            },
            cooldown_secs: 60,
        }];

        // Fires on initial battery transition
        let fired = engine.evaluate(&rules, 14, true, "", t0).unwrap();
        assert_eq!(fired.rule_id, "bat-quiet");
        assert!(fired.explanation.contains("Battery Quiet Mode"));
        assert!(fired.explanation.contains("24 FPS"));

        // Staying on battery does not re-fire
        assert!(engine
            .evaluate(&rules, 14, true, "", t0 + Duration::from_secs(5))
            .is_none());

        // Flapping off then back on within 60s cooldown is suppressed
        assert!(engine
            .evaluate(&rules, 14, false, "", t0 + Duration::from_secs(10))
            .is_none());
        assert!(engine
            .evaluate(&rules, 14, true, "", t0 + Duration::from_secs(20))
            .is_none());

        // Flapping off then back on after cooldown fires again
        assert!(engine
            .evaluate(&rules, 14, false, "", t0 + Duration::from_secs(70))
            .is_none());
        assert!(engine
            .evaluate(&rules, 14, true, "", t0 + Duration::from_secs(80))
            .is_some());
    }
}

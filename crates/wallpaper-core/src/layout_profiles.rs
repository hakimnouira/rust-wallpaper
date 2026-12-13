//! Monitor layout profiles that restore wallpaper assignments when display topologies change.

use crate::WallpaperId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Named snapshot of wallpaper assignments keyed by monitor identity and topology signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorLayoutProfile {
    pub id: String,
    pub name: String,
    pub topology_signature: String,
    #[serde(default)]
    pub monitor_assignments: BTreeMap<String, WallpaperId>,
    #[serde(default = "default_auto_apply")]
    pub auto_apply: bool,
}

fn default_auto_apply() -> bool {
    true
}

/// Computes a deterministic topology signature from `(monitor_key, width, height)` tuples.
pub fn compute_topology_signature(monitors: &[(String, u32, u32)]) -> String {
    let mut parts: Vec<String> = monitors
        .iter()
        .map(|(key, w, h)| format!("{}:{}x{}", key.trim().to_ascii_lowercase(), w, h))
        .collect();
    parts.sort();
    parts.join("|")
}

/// Finds the first auto-apply (or matching) layout profile for `signature`.
pub fn find_matching_profile<'a>(
    profiles: &'a [MonitorLayoutProfile],
    signature: &str,
) -> Option<&'a MonitorLayoutProfile> {
    if signature.is_empty() {
        return None;
    }
    profiles
        .iter()
        .find(|p| p.auto_apply && p.topology_signature == signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_signature_is_order_independent_and_distinguishes_docking() {
        let docked_a = compute_topology_signature(&[
            ("DP-1".into(), 2560, 1440),
            ("eDP-1".into(), 1920, 1080),
        ]);
        let docked_b = compute_topology_signature(&[
            ("edp-1".into(), 1920, 1080),
            ("dp-1".into(), 2560, 1440),
        ]);
        let undocked = compute_topology_signature(&[("eDP-1".into(), 1920, 1080)]);

        assert_eq!(docked_a, docked_b);
        assert_ne!(docked_a, undocked);
    }

    #[test]
    fn find_matching_profile_respects_auto_apply() {
        let sig = compute_topology_signature(&[("DISPLAY1".into(), 1920, 1080)]);
        let profiles = vec![
            MonitorLayoutProfile {
                id: "p1".into(),
                name: "Manual".into(),
                topology_signature: sig.clone(),
                monitor_assignments: BTreeMap::new(),
                auto_apply: false,
            },
            MonitorLayoutProfile {
                id: "p2".into(),
                name: "Desk".into(),
                topology_signature: sig.clone(),
                monitor_assignments: BTreeMap::new(),
                auto_apply: true,
            },
        ];

        let matched = find_matching_profile(&profiles, &sig).unwrap();
        assert_eq!(matched.id, "p2");
    }
}

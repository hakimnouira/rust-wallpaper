//! Offline library recommendations based on favorites, tags, collections, color palette, aspect ratios, and recent plays.

use crate::palette::color_distance;
use crate::{Wallpaper, WallpaperId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Ranked wallpaper suggestion derived purely from the user's local library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperRecommendation {
    pub wallpaper_id: WallpaperId,
    pub score: u32,
    pub reason: String,
}

fn aspect_bucket(width: u32, height: u32) -> Option<&'static str> {
    if width == 0 || height == 0 {
        return None;
    }
    let ratio = width as f32 / height as f32;
    if ratio >= 2.1 {
        Some("ultrawide")
    } else if ratio >= 1.25 {
        Some("landscape")
    } else if ratio <= 0.85 {
        Some("portrait")
    } else {
        Some("square")
    }
}

/// Scores and returns up to `limit` recommended wallpapers without any network access.
pub fn recommend_wallpapers(
    library: &[Wallpaper],
    target_aspect: Option<(u32, u32)>,
    limit: usize,
) -> Vec<WallpaperRecommendation> {
    if library.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut preferred_tags: HashMap<String, u32> = HashMap::new();
    let mut preferred_collections: HashMap<String, u32> = HashMap::new();
    let mut preferred_kinds: HashMap<String, u32> = HashMap::new();
    let mut preferred_colors: Vec<([u8; 3], u32)> = Vec::new();
    let has_non_favorite = library.iter().any(|w| !w.metadata.is_favorite);

    for wp in library {
        let weight = if wp.metadata.is_favorite {
            3
        } else if wp.metadata.last_played_at.is_some() {
            1
        } else {
            0
        };
        if weight == 0 {
            continue;
        }
        for tag in &wp.metadata.tags {
            let t = tag.trim().to_ascii_lowercase();
            if !t.is_empty() {
                *preferred_tags.entry(t).or_default() += weight;
            }
        }
        if let Some(ref col) = wp.metadata.collection {
            let c = col.trim().to_ascii_lowercase();
            if !c.is_empty() {
                *preferred_collections.entry(c).or_default() += weight;
            }
        }
        if let Some(rgb) = wp.metadata.dominant_color {
            preferred_colors.push((rgb, weight));
        }
        let kind_key = format!("{:?}", wp.kind);
        *preferred_kinds.entry(kind_key).or_default() += weight;
    }

    let target_bucket = target_aspect.and_then(|(w, h)| aspect_bucket(w, h));
    let mut scored: Vec<WallpaperRecommendation> = Vec::new();

    for wp in library {
        if has_non_favorite && wp.metadata.is_favorite {
            continue;
        }
        let mut score: u32 = 0;
        let mut reasons: Vec<String> = Vec::new();

        for tag in &wp.metadata.tags {
            let t = tag.trim().to_ascii_lowercase();
            if let Some(&w) = preferred_tags.get(&t) {
                score += 12 * w.min(3);
                if reasons.len() < 2 {
                    reasons.push(format!("tag #{tag}"));
                }
            }
        }

        if let Some(ref col) = wp.metadata.collection {
            let c = col.trim().to_ascii_lowercase();
            if let Some(&w) = preferred_collections.get(&c) {
                score += 18 * w.min(3);
                reasons.push(format!("collection '{col}'"));
            }
        }

        if let Some(rgb) = wp.metadata.dominant_color {
            let mut best_color_score: u32 = 0;
            for &(pref_rgb, weight) in &preferred_colors {
                let dist = color_distance(rgb, pref_rgb);
                if dist < 110.0 {
                    let similarity = (1.0 - dist / 110.0).clamp(0.0, 1.0);
                    let pts = (similarity * 8.0 * weight.min(3) as f32).round() as u32;
                    if pts > best_color_score {
                        best_color_score = pts;
                    }
                }
            }
            if best_color_score > 0 {
                score += best_color_score;
                if best_color_score >= 8 {
                    reasons.push("color palette".into());
                }
            }
        }

        let kind_key = format!("{:?}", wp.kind);
        if preferred_kinds.contains_key(&kind_key) {
            score += 8;
        }

        if let (Some(tb), Some(w), Some(h)) = (target_bucket, wp.metadata.width, wp.metadata.height)
        {
            if let Some(wb) = aspect_bucket(w, h) {
                if tb == wb {
                    score += 15;
                    reasons.push(format!("{tb} fit"));
                }
            }
        }

        if wp.metadata.last_played_at.is_none() && !wp.metadata.is_favorite {
            score += 10;
            if reasons.is_empty() {
                reasons.push("fresh in your library".into());
            }
        }

        if score > 0 {
            let reason = if reasons.is_empty() {
                "Matches your recent style".into()
            } else {
                format!("Matches {}", reasons.join(" · "))
            };
            scored.push(WallpaperRecommendation {
                wallpaper_id: wp.id,
                score,
                reason,
            });
        }
    }

    scored.sort_by_key(|b| std::cmp::Reverse(b.score));
    scored.truncate(limit);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WallpaperKind;

    #[test]
    fn recommends_matching_tags_collection_and_aspect_offline() {
        let mut fav = Wallpaper::new("Cyber City", "cyber.mp4", WallpaperKind::Video);
        fav.metadata.is_favorite = true;
        fav.metadata.tags = vec!["neon".into(), "night".into()];
        fav.metadata.collection = Some("Synth".into());
        fav.metadata.width = Some(1920);
        fav.metadata.height = Some(1080);

        let mut candidate = Wallpaper::new("Neon Alley", "alley.mp4", WallpaperKind::Video);
        candidate.metadata.tags = vec!["neon".into()];
        candidate.metadata.collection = Some("Synth".into());
        candidate.metadata.width = Some(2560);
        candidate.metadata.height = Some(1440);

        let mut unrelated = Wallpaper::new("Portrait Tree", "tree.mp4", WallpaperKind::Video);
        unrelated.metadata.tags = vec!["nature".into()];
        unrelated.metadata.width = Some(1080);
        unrelated.metadata.height = Some(1920);

        let recs = recommend_wallpapers(
            &[fav, candidate.clone(), unrelated.clone()],
            Some((1920, 1080)),
            2,
        );
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].wallpaper_id, candidate.id);
        assert!(recs[0].score > recs[1].score);
    }

    #[test]
    fn recommends_visually_similar_color_palette() {
        let mut fav = Wallpaper::new("Ocean Dusk", "ocean.mp4", WallpaperKind::Video);
        fav.metadata.is_favorite = true;
        fav.metadata.dominant_color = Some([25, 90, 210]);

        let mut similar = Wallpaper::new("Deep Blue", "blue.mp4", WallpaperKind::Video);
        similar.metadata.dominant_color = Some([32, 100, 200]);

        let mut contrasting = Wallpaper::new("Bright Sun", "sun.mp4", WallpaperKind::Video);
        contrasting.metadata.dominant_color = Some([245, 210, 20]);

        let recs = recommend_wallpapers(&[fav, similar.clone(), contrasting.clone()], None, 2);
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].wallpaper_id, similar.id);
        assert!(recs[0].score > recs[1].score);
        assert!(recs[0].reason.contains("color palette"));
    }
}

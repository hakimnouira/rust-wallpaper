//! Pure-Rust edge reveal, invertible easing, hover crossfade, and ring-gauge primitives
//! adapted from `way-edges` for Windows Dock, top bar, and edge-drawer overlays.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Analytical easing curves supporting exact inversion for glitch-free mid-flight reversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EasingCurve {
    Linear,
    EaseQuad,
    #[default]
    EaseCubic,
    EaseExpo,
}

impl EasingCurve {
    /// Forward easing `x in [0, 1] -> y in [0, 1]`.
    pub fn eval(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Linear => x,
            Self::EaseQuad => x * (2.0 - x),
            Self::EaseCubic => {
                let d = x - 1.0;
                1.0 + d * d * d
            }
            Self::EaseExpo => {
                if x >= 1.0 {
                    1.0
                } else {
                    1.0 - 2f64.powf(-10.0 * x)
                }
            }
        }
    }

    /// Exact analytical inverse `y in [0, 1] -> x in [0, 1]` used when flipping mid-animation.
    pub fn invert(self, y: f64) -> f64 {
        let y = y.clamp(0.0, 1.0);
        match self {
            Self::Linear => y,
            Self::EaseQuad => 1.0 - (1.0 - y).sqrt(),
            Self::EaseCubic => 1.0 + (y - 1.0).cbrt(),
            Self::EaseExpo => {
                if y >= 1.0 {
                    1.0
                } else {
                    -(1.0 - y).ln() / (10.0 * 2.0f64.ln())
                }
            }
        }
    }
}

/// Direction of a [`ToggleAnimation`] (Forward = shown/expanded, Backward = hidden/collapsed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToggleDirection {
    Forward,
    #[default]
    Backward,
}

impl From<bool> for ToggleDirection {
    fn from(shown: bool) -> Self {
        if shown {
            Self::Forward
        } else {
            Self::Backward
        }
    }
}

/// Invertible reveal/hide animation that reverses seamlessly from any in-flight progress.
#[derive(Debug, Clone)]
pub struct ToggleAnimation {
    start_time: Instant,
    duration: Duration,
    curve: EasingCurve,
    direction: ToggleDirection,
    raw_progress: f64,
}

impl ToggleAnimation {
    pub fn new(duration: Duration, curve: EasingCurve) -> Self {
        Self {
            start_time: Instant::now()
                .checked_sub(duration)
                .unwrap_or_else(Instant::now),
            duration,
            curve,
            direction: ToggleDirection::Backward,
            raw_progress: 1.0,
        }
    }

    pub fn direction(&self) -> ToggleDirection {
        self.direction
    }

    pub fn is_in_progress(&self) -> bool {
        !self.duration.is_zero() && self.raw_progress < 1.0
    }

    /// Advances internal progress to `now`.
    pub fn refresh_at(&mut self, now: Instant) -> f64 {
        if self.duration.is_zero() {
            self.raw_progress = 1.0;
        } else {
            let x = now.saturating_duration_since(self.start_time).as_secs_f64()
                / self.duration.as_secs_f64();
            self.raw_progress = self.curve.eval(x);
        }
        self.value()
    }

    /// Logical visibility value in `0.0` (hidden) ..= `1.0` (shown).
    pub fn value(&self) -> f64 {
        match self.direction {
            ToggleDirection::Forward => self.raw_progress,
            ToggleDirection::Backward => 1.0 - self.raw_progress,
        }
    }

    /// Changes direction while preserving visual position by analytically inverting the curve.
    pub fn set_direction_at(&mut self, direction: ToggleDirection, now: Instant) {
        if self.direction == direction {
            return;
        }
        self.refresh_at(now);
        self.direction = direction;
        if self.duration.is_zero() {
            self.start_time = now;
            self.raw_progress = 1.0;
            return;
        }
        if self.raw_progress >= 1.0 {
            self.start_time = now;
            self.raw_progress = 0.0;
        } else {
            let target_y = (1.0 - self.raw_progress).clamp(0.0, 1.0);
            let x = self.curve.invert(target_y).clamp(0.0, 1.0);
            let backdate = self.duration.mul_f64(x);
            self.start_time = now.checked_sub(backdate).unwrap_or(now);
            self.raw_progress = self.curve.eval(x);
        }
    }

    pub fn set_direction(&mut self, direction: ToggleDirection) {
        self.set_direction_at(direction, Instant::now());
    }
}

/// Race-free edge auto-hide & pin state machine.
///
/// Each delayed hide schedules a `Weak<()>` generation token; re-entering, toggling pin,
/// or starting a newer leave invalidates all older tokens so stale timers can never snap
/// an active Dock or edge drawer shut under the user's cursor.
#[derive(Debug)]
pub struct EdgePopState {
    pinnable: bool,
    pub pinned: bool,
    pub hide_delay: Duration,
    pending_hide: Option<Arc<()>>,
    pub animation: ToggleAnimation,
}

impl EdgePopState {
    pub fn new(animation: ToggleAnimation, pinnable: bool, hide_delay: Duration) -> Self {
        Self {
            pinnable,
            pinned: false,
            hide_delay,
            pending_hide: None,
            animation,
        }
    }

    pub fn invalidate_pending(&mut self) {
        drop(self.pending_hide.take());
    }

    pub fn enter(&mut self) {
        self.invalidate_pending();
        if !self.pinned {
            self.animation.set_direction(ToggleDirection::Forward);
        }
    }

    pub fn leave_immediately(&mut self) {
        self.invalidate_pending();
        if !self.pinned {
            self.animation.set_direction(ToggleDirection::Backward);
        }
    }

    /// Starts a delayed hide timer if configured; returns `(delay, token)` for the caller to
    /// pass back to [`complete_hide_timeout`] when the timer expires.
    pub fn defer_leave(&mut self) -> Option<(Duration, Weak<()>)> {
        self.invalidate_pending();
        if self.pinned {
            return None;
        }
        if self.hide_delay.is_zero() {
            self.leave_immediately();
            return None;
        }
        let guard = Arc::new(());
        let weak = Arc::downgrade(&guard);
        self.pending_hide = Some(guard);
        Some((self.hide_delay, weak))
    }

    /// Completes a deferred hide only if `token` is still active and the widget is neither
    /// hovered nor pinned. Returns `true` if a hide transition actually began.
    pub fn complete_hide_timeout(&mut self, token: &Weak<()>, hovering: bool) -> bool {
        let is_current = self
            .pending_hide
            .as_ref()
            .is_some_and(|active| token.ptr_eq(&Arc::downgrade(active)));
        if !is_current {
            return false;
        }
        self.invalidate_pending();
        if hovering || self.pinned {
            return false;
        }
        self.leave_immediately();
        true
    }

    pub fn toggle_pin(&mut self, is_hovering: bool) {
        if !self.pinnable {
            return;
        }
        self.invalidate_pending();
        self.pinned = !self.pinned;
        if !is_hovering {
            self.animation.set_direction(self.pinned.into());
        }
    }
}

/// Seamless multi-item hover crossfade state for Dock / launcher / drawer icons.
///
/// Captures in-flight opacities when rapidly sweeping across items, avoids restarting
/// transitions when motion stays inside the same item, and prunes items at `0.0`.
#[derive(Debug, Default, Clone)]
pub struct HoverCrossfade {
    from: HashMap<u64, f64>,
    target: Option<u64>,
}

impl HoverCrossfade {
    pub fn target(&self) -> Option<u64> {
        self.target
    }

    /// Retargets hover to `target`, snapshotting displayed opacities at `progress`.
    /// Returns `true` when the active target actually changed.
    pub fn retarget(&mut self, target: Option<u64>, progress: f64) -> bool {
        if self.target == target {
            return false;
        }
        self.from = self
            .from
            .keys()
            .chain(self.target.iter())
            .map(|&id| (id, self.opacity(id, progress)))
            .filter(|(_, op)| *op > 0.0)
            .collect();
        self.target = target;
        true
    }

    /// Current blended opacity (`0.0..=1.0`) for `id` at transition `progress`.
    pub fn opacity(&self, id: u64, progress: f64) -> f64 {
        let from = self.from.get(&id).copied().unwrap_or(0.0);
        let to = if self.target == Some(id) { 1.0 } else { 0.0 };
        from + (to - from) * progress.clamp(0.0, 1.0)
    }

    /// Clears completed fade-out entries once `progress` reaches `1.0`.
    pub fn prune_completed(&mut self) {
        self.from.clear();
    }
}

/// Compact ring-gauge telemetry presets inspired by `way-edges`'s `wrapbox/ring`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingGaugePreset {
    Cpu,
    Ram,
    Battery,
    Disk,
}

impl RingGaugePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Ram => "RAM",
            Self::Battery => "BAT",
            Self::Disk => "DISK",
        }
    }

    pub fn format_reading(self, ratio: f64, used_bytes: u64, total_bytes: u64) -> String {
        let pct = (ratio.clamp(0.0, 1.0) * 100.0).round();
        match self {
            Self::Cpu | Self::Battery => format!("{pct:.0}%"),
            Self::Ram | Self::Disk => {
                let (used, total, unit) = format_binary_pair(used_bytes, total_bytes);
                format!("{used:.1}/{total:.1} {unit}")
            }
        }
    }
}

/// Formats `(used, total)` byte counts using matching binary units (`B`, `KiB`, `MiB`, `GiB`, `TiB`).
pub fn format_binary_pair(used: u64, total: u64) -> (f64, f64, &'static str) {
    let mut unit_idx = 0usize;
    let mut t = total as f64;
    let mut u = used as f64;
    while t >= 1024.0 && unit_idx < 4 {
        t /= 1024.0;
        u /= 1024.0;
        unit_idx += 1;
    }
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    (u, t, UNITS[unit_idx])
}

/// Draws an anti-aliased circular progress ring into a premultiplied RGBA buffer (`w * h * 4`).
#[allow(clippy::too_many_arguments)]
pub fn draw_ring_arc_rgba(
    buf: &mut [u8],
    w: u32,
    h: u32,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    progress: f32,
    fg_rgba: [u8; 4],
    track_rgba: [u8; 4],
) {
    let progress = progress.clamp(0.0, 1.0);
    let half_t = (thickness * 0.5).max(0.5);
    let min_x = (cx - radius - half_t - 1.5).floor().max(0.0) as u32;
    let max_x = (cx + radius + half_t + 1.5).ceil().min(w as f32) as u32;
    let min_y = (cy - radius - half_t - 1.5).floor().max(0.0) as u32;
    let max_y = (cy + radius + half_t + 1.5).ceil().min(h as f32) as u32;
    let sweep = progress * std::f32::consts::TAU;

    for py in min_y..max_y {
        for px in min_x..max_x {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let ring_cov = (half_t + 0.5 - (dist - radius).abs()).clamp(0.0, 1.0);
            if ring_cov <= 0.0 {
                continue;
            }
            // Start angle at 12 o'clock (-PI/2), progressing clockwise.
            let mut angle = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
            if angle < 0.0 {
                angle += std::f32::consts::TAU;
            }
            let src = if angle <= sweep { fg_rgba } else { track_rgba };
            let sa = (src[3] as f32 / 255.0) * ring_cov;
            if sa <= 0.0 {
                continue;
            }
            let idx = ((py * w + px) * 4) as usize;
            if idx + 3 >= buf.len() {
                continue;
            }
            let da = buf[idx + 3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a <= 0.0 {
                continue;
            }
            for c in 0..3 {
                let sc = src[c] as f32 / 255.0;
                let dc = buf[idx + c] as f32 / 255.0;
                let out_c = (sc * sa + dc * da * (1.0 - sa)) / out_a;
                buf[idx + c] = (out_c.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            buf[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_invert_accurately() {
        for curve in [
            EasingCurve::Linear,
            EasingCurve::EaseQuad,
            EasingCurve::EaseCubic,
            EasingCurve::EaseExpo,
        ] {
            for i in 0..=10 {
                let x = i as f64 / 10.0;
                let y = curve.eval(x);
                let back = curve.invert(y);
                assert!(
                    (x - back).abs() < 1e-4,
                    "{curve:?}: x={x} -> y={y} -> back={back}"
                );
            }
        }
    }

    #[test]
    fn toggle_animation_reverses_mid_flight_without_jump() {
        let t0 = Instant::now();
        let mut anim = ToggleAnimation::new(Duration::from_millis(200), EasingCurve::EaseCubic);
        anim.set_direction_at(ToggleDirection::Forward, t0);
        let mid = t0 + Duration::from_millis(80);
        let before = anim.refresh_at(mid);
        assert!(before > 0.0 && before < 1.0);
        anim.set_direction_at(ToggleDirection::Backward, mid);
        let after = anim.value();
        assert!(
            (before - after).abs() < 1e-3,
            "mid-flight reversal jumped from {before} to {after}"
        );
    }

    #[test]
    fn edge_pop_state_invalidates_stale_hide_timers() {
        let anim = ToggleAnimation::new(Duration::from_millis(200), EasingCurve::EaseCubic);
        let mut pop = EdgePopState::new(anim, true, Duration::from_millis(800));
        pop.enter();
        let (delay, first) = pop.defer_leave().expect("deferred hide");
        assert_eq!(delay, Duration::from_millis(800));
        let _keep_alive = first.upgrade().unwrap();
        pop.enter();
        assert!(!pop.complete_hide_timeout(&first, false));
        assert_eq!(pop.animation.direction(), ToggleDirection::Forward);
        let (_, second) = pop.defer_leave().expect("second deferred hide");
        assert!(!pop.complete_hide_timeout(&first, false));
        assert!(pop.complete_hide_timeout(&second, false));
        assert_eq!(pop.animation.direction(), ToggleDirection::Backward);
    }

    #[test]
    fn edge_pop_state_pinned_ignores_leave_and_timeout() {
        let anim = ToggleAnimation::new(Duration::from_millis(200), EasingCurve::EaseCubic);
        let mut pop = EdgePopState::new(anim, true, Duration::from_millis(500));
        pop.enter();
        let (_, token) = pop.defer_leave().unwrap();
        pop.toggle_pin(false);
        assert!(pop.pinned);
        assert!(!pop.complete_hide_timeout(&token, false));
        assert!(pop.defer_leave().is_none());
        assert_eq!(pop.animation.direction(), ToggleDirection::Forward);
    }

    #[test]
    fn hover_crossfade_preserves_inflight_opacity() {
        let mut h = HoverCrossfade::default();
        assert!(!h.retarget(None, 1.0));
        assert!(h.retarget(Some(1), 1.0));
        assert_eq!(h.opacity(1, 0.5), 0.5);
        assert!(!h.retarget(Some(1), 0.5));
        assert!(h.retarget(Some(2), 0.4));
        assert!((h.opacity(1, 0.0) - 0.4).abs() < 1e-6);
        assert!((h.opacity(2, 0.5) - 0.5).abs() < 1e-6);
        assert!((h.opacity(1, 1.0) - 0.0).abs() < 1e-6);
        assert!((h.opacity(2, 1.0) - 1.0).abs() < 1e-6);
        h.prune_completed();
        assert!((h.opacity(2, 1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn binary_formatter_and_ring_gauge_work() {
        let (u, t, unit) = format_binary_pair(8 * 1024 * 1024 * 1024, 16 * 1024 * 1024 * 1024);
        assert_eq!(unit, "GiB");
        assert!((u - 8.0).abs() < 1e-6);
        assert!((t - 16.0).abs() < 1e-6);
        assert_eq!(RingGaugePreset::Cpu.format_reading(0.42, 0, 0), "42%");
        assert_eq!(
            RingGaugePreset::Ram.format_reading(
                0.5,
                8 * 1024 * 1024 * 1024,
                16 * 1024 * 1024 * 1024
            ),
            "8.0/16.0 GiB"
        );

        let mut buf = vec![0u8; 40 * 40 * 4];
        draw_ring_arc_rgba(
            &mut buf,
            40,
            40,
            20.0,
            20.0,
            14.0,
            4.0,
            0.5,
            [60, 180, 255, 255],
            [255, 255, 255, 60],
        );
        assert!(buf.iter().skip(3).step_by(4).any(|&a| a > 0));
    }
}

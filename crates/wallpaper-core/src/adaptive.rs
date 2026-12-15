//! Adaptive resource controller for battery, foreground load, RAM budget, and frame performance.

use std::time::{Duration, Instant};

const MIN_RENDER_SCALE: f32 = 0.50;
const MAX_RENDER_SCALE: f32 = 1.00;
const DEFAULT_RESTORE_COOLDOWN: Duration = Duration::from_secs(3);

/// Snapshot of runtime signals consumed by [`AdaptiveResourceController`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveInput {
    pub on_battery: bool,
    pub foreground_busy: bool,
    pub measured_fps: Option<f32>,
    pub base_fps_cap: Option<u32>,
    pub base_render_scale: f32,
    pub ram_over_budget: bool,
    pub gpu_over_budget: bool,
}

/// Output decision produced by [`AdaptiveResourceController::evaluate`].
#[derive(Debug, Clone, PartialEq)]
pub struct AdaptiveDecision {
    pub effective_fps_cap: Option<u32>,
    pub effective_render_scale: f32,
    pub throttled: bool,
    pub reason: Option<String>,
}

/// Stateful controller that lowers FPS / render scale under resource pressure
/// and restores quality after a cooldown once pressure clears.
#[derive(Debug, Clone)]
pub struct AdaptiveResourceController {
    restore_cooldown: Duration,
    last_pressure_at: Option<Instant>,
    last_reason: Option<String>,
    current_scale_offset: f32,
    active_fps_cap: Option<u32>,
    throttled: bool,
}

impl Default for AdaptiveResourceController {
    fn default() -> Self {
        Self::new(DEFAULT_RESTORE_COOLDOWN)
    }
}

impl AdaptiveResourceController {
    pub fn new(restore_cooldown: Duration) -> Self {
        Self {
            restore_cooldown,
            last_pressure_at: None,
            last_reason: None,
            current_scale_offset: 0.0,
            active_fps_cap: None,
            throttled: false,
        }
    }

    /// Resets any active throttle state immediately (e.g., when adaptive mode is disabled).
    pub fn reset(&mut self) {
        self.last_pressure_at = None;
        self.last_reason = None;
        self.current_scale_offset = 0.0;
        self.active_fps_cap = None;
        self.throttled = false;
    }

    pub fn evaluate(&mut self, input: AdaptiveInput, now: Instant) -> AdaptiveDecision {
        let base_scale = input
            .base_render_scale
            .clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE);
        let mut pressure_reasons: Vec<&'static str> = Vec::new();
        let mut target_fps = input.base_fps_cap;
        let mut target_scale = base_scale;

        if input.on_battery {
            pressure_reasons.push("Battery power");
            target_fps = Some(target_fps.map_or(15, |b| b.min(15)));
            target_scale = target_scale.min(0.70);
        }

        if input.ram_over_budget {
            pressure_reasons.push("Global RAM budget exceeded");
            target_fps = Some(target_fps.map_or(24, |b| b.min(24)));
            target_scale = target_scale.min(0.75);
        }

        if input.gpu_over_budget {
            pressure_reasons.push("Estimated GPU VRAM budget exceeded");
            target_scale = target_scale.min(0.65);
        }

        if input.foreground_busy {
            pressure_reasons.push("Foreground app active");
            target_fps = Some(target_fps.map_or(24, |b| b.min(24)));
            target_scale = target_scale.min(0.75);
        }

        if let Some(fps) = input.measured_fps {
            let expected = input.base_fps_cap.unwrap_or(60).max(1) as f32;
            if fps > 0.5 && fps < expected * 0.80 {
                pressure_reasons.push("Low measured FPS");
                let stepped_fps = ((expected * 0.75).round() as u32).clamp(15, 60);
                target_fps = Some(target_fps.map_or(stepped_fps, |b| b.min(stepped_fps)));
                target_scale = target_scale.min((base_scale - 0.15).max(MIN_RENDER_SCALE));
            }
        }

        if !pressure_reasons.is_empty() {
            let reason = pressure_reasons.join(" + ");
            self.last_pressure_at = Some(now);
            self.last_reason = Some(reason.clone());
            self.current_scale_offset = (base_scale - target_scale).max(0.0);
            self.active_fps_cap = target_fps;
            self.throttled = true;
            return AdaptiveDecision {
                effective_fps_cap: target_fps,
                effective_render_scale: target_scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE),
                throttled: true,
                reason: Some(reason),
            };
        }

        // Hysteresis: keep throttled settings during cooldown before restoring full quality.
        if self.throttled {
            if let Some(last) = self.last_pressure_at {
                if now.saturating_duration_since(last) < self.restore_cooldown {
                    let held_scale = (base_scale - self.current_scale_offset)
                        .clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE);
                    let held_fps = match (input.base_fps_cap, self.active_fps_cap) {
                        (Some(b), Some(t)) => Some(b.min(t)),
                        (None, Some(t)) => Some(t),
                        (b, None) => b,
                    };
                    return AdaptiveDecision {
                        effective_fps_cap: held_fps,
                        effective_render_scale: held_scale,
                        throttled: true,
                        reason: self.last_reason.clone(),
                    };
                }
            }
            self.reset();
        }

        AdaptiveDecision {
            effective_fps_cap: input.base_fps_cap,
            effective_render_scale: base_scale,
            throttled: false,
            reason: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_and_foreground_pressure_lower_fps_and_scale_then_restore_after_cooldown() {
        let t0 = Instant::now();
        let mut ctrl = AdaptiveResourceController::new(Duration::from_secs(3));

        // 1. Baseline: no pressure
        let d0 = ctrl.evaluate(
            AdaptiveInput {
                on_battery: false,
                foreground_busy: false,
                measured_fps: Some(60.0),
                base_fps_cap: Some(60),
                base_render_scale: 1.0,
                ram_over_budget: false,
                gpu_over_budget: false,
            },
            t0,
        );
        assert!(!d0.throttled);
        assert_eq!(d0.effective_fps_cap, Some(60));
        assert!((d0.effective_render_scale - 1.0).abs() < 1e-4);

        // 2. Battery pressure lowers to 15 FPS and 0.70x scale
        let d1 = ctrl.evaluate(
            AdaptiveInput {
                on_battery: true,
                foreground_busy: false,
                measured_fps: Some(60.0),
                base_fps_cap: Some(60),
                base_render_scale: 1.0,
                ram_over_budget: false,
                gpu_over_budget: false,
            },
            t0 + Duration::from_secs(1),
        );
        assert!(d1.throttled);
        assert_eq!(d1.effective_fps_cap, Some(15));
        assert!((d1.effective_render_scale - 0.70).abs() < 1e-4);
        assert!(d1.reason.as_deref().unwrap().contains("Battery"));

        // 3. Pressure clears, but within 3s cooldown -> stays throttled (hysteresis)
        let d2 = ctrl.evaluate(
            AdaptiveInput {
                on_battery: false,
                foreground_busy: false,
                measured_fps: Some(60.0),
                base_fps_cap: Some(60),
                base_render_scale: 1.0,
                ram_over_budget: false,
                gpu_over_budget: false,
            },
            t0 + Duration::from_secs(2),
        );
        assert!(d2.throttled);
        assert_eq!(d2.effective_fps_cap, Some(15));

        // 4. After cooldown -> restores full quality
        let d3 = ctrl.evaluate(
            AdaptiveInput {
                on_battery: false,
                foreground_busy: false,
                measured_fps: Some(60.0),
                base_fps_cap: Some(60),
                base_render_scale: 1.0,
                ram_over_budget: false,
                gpu_over_budget: false,
            },
            t0 + Duration::from_secs(5),
        );
        assert!(!d3.throttled);
        assert_eq!(d3.effective_fps_cap, Some(60));
        assert!((d3.effective_render_scale - 1.0).abs() < 1e-4);
    }

    #[test]
    fn low_measured_fps_and_ram_budget_trigger_adaptive_step_down() {
        let t0 = Instant::now();
        let mut ctrl = AdaptiveResourceController::new(Duration::from_secs(3));

        let d = ctrl.evaluate(
            AdaptiveInput {
                on_battery: false,
                foreground_busy: false,
                measured_fps: Some(32.0), // < 80% of 60
                base_fps_cap: Some(60),
                base_render_scale: 0.90,
                ram_over_budget: true,
                gpu_over_budget: false,
            },
            t0,
        );
        assert!(d.throttled);
        assert_eq!(d.effective_fps_cap, Some(24));
        assert!((d.effective_render_scale - 0.75).abs() < 1e-4);
        let reason = d.reason.unwrap();
        assert!(reason.contains("Global RAM budget"));
        assert!(reason.contains("Low measured FPS"));
    }
}

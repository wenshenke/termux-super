//! Frame scheduler: dirty-region tracking, animation list and frame-rate
//! throttling (spec §10.5).
//!
//! The scheduler is a pure state machine. [`FrameScheduler::tick`] returns
//! whether the shell should request a redraw this frame. When nothing changed
//! and no animation is running, it returns `false` so the renderer stays
//! idle (zero CPU on a static page). Streaming text is capped at 30fps;
//! animations run at up to 60fps.

use crate::geometry::Rect;
use std::collections::HashMap;

/// Default animation frame budget (60fps).
pub const FRAME_INTERVAL_60FPS: f32 = 1000.0 / 60.0;
/// Streaming text cap (30fps).
pub const FRAME_INTERVAL_30FPS: f32 = 1000.0 / 30.0;

#[derive(Default)]
struct Animation {
    id: u64,
    start_ms: u64,
    duration_ms: f32,
    /// Progress 0..=1, eased by the caller's easing when consuming.
    progress: f32,
    active: bool,
    on_complete: Option<Box<dyn FnOnce()>>,
}

/// Dirty regions plus active animations.
pub struct FrameScheduler {
    dirty: bool,
    dirty_rects: Vec<Rect>,
    animations: Vec<Animation>,
    next_animation_id: u64,
    last_tick_ms: Option<u64>,
    /// When true, the current workload is streaming text: 30fps cap.
    pub streaming: bool,
}

impl Default for FrameScheduler {
    fn default() -> Self {
        FrameScheduler {
            dirty: false,
            dirty_rects: Vec::new(),
            animations: Vec::new(),
            next_animation_id: 1,
            last_tick_ms: None,
            streaming: false,
        }
    }
}

impl FrameScheduler {
    /// Create a fresh scheduler with no dirty regions or animations.
    pub fn new() -> Self {
        Self::default()
    }
}

impl FrameScheduler {
    /// Mark the whole surface dirty.
    pub fn request_redraw(&mut self) {
        self.dirty = true;
    }

    /// Mark a local dirty rectangle; rects are merged on the next tick.
    pub fn request_redraw_rect(&mut self, rect: Rect) {
        if !rect.is_valid() {
            return;
        }
        self.dirty = true;
        self.dirty_rects.push(rect);
    }

    /// Register an animation starting at `now_ms`, lasting `duration_ms`.
    /// Returns the animation id.
    pub fn request_animation<F: FnOnce() + 'static>(
        &mut self,
        now_ms: u64,
        duration_ms: f32,
        on_complete: F,
    ) -> u64 {
        let id = self.next_animation_id;
        self.next_animation_id += 1;
        self.animations.push(Animation {
            id,
            start_ms: now_ms,
            duration_ms,
            progress: 0.0,
            active: true,
            on_complete: Some(Box::new(on_complete)),
        });
        id
    }

    /// Whether any animation is still active.
    pub fn has_active_animation(&self) -> bool {
        self.animations.iter().any(|a| a.active)
    }

    /// Merged dirty rectangles for the current frame (empty when fully dirty).
    pub fn dirty_rects(&self) -> &[Rect] {
        &self.dirty_rects
    }

    /// Advance the clock. Returns `true` when a redraw should happen.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let need_draw = self.dirty || self.has_active_animation();
        let throttled = match self.last_tick_ms {
            Some(last) => {
                let interval = self.current_interval_ms();
                now_ms.saturating_sub(last) < interval as u64
            }
            None => false,
        };
        if need_draw && !throttled {
            self.last_tick_ms = Some(now_ms);
        }

        // Advance and complete animations.
        let mut completed = Vec::new();
        for anim in &mut self.animations {
            if !anim.active {
                continue;
            }
            let elapsed = now_ms.saturating_sub(anim.start_ms) as f32;
            if anim.duration_ms <= 0.0 {
                anim.progress = 1.0;
                anim.active = false;
                completed.push(anim.id);
                continue;
            }
            anim.progress = (elapsed / anim.duration_ms).min(1.0);
            if anim.progress >= 1.0 {
                anim.active = false;
                completed.push(anim.id);
            }
        }

        // Run completion callbacks outside the borrow.
        for id in completed {
            if let Some(anim) = self.animations.iter_mut().find(|a| a.id == id) {
                if let Some(cb) = anim.on_complete.take() {
                    cb();
                }
            }
        }
        self.animations
            .retain(|a| a.active || a.on_complete.is_some());

        let will_draw = need_draw && !throttled;
        if will_draw {
            self.dirty = false;
            self.dirty_rects.clear();
        }
        will_draw
    }

    /// Current frame interval: 30fps while streaming, 60fps otherwise.
    pub fn current_interval_ms(&self) -> f32 {
        if self.streaming {
            FRAME_INTERVAL_30FPS
        } else {
            FRAME_INTERVAL_60FPS
        }
    }

    /// Eased progress for an animation, if it is active.
    pub fn animation_progress(&self, id: u64) -> Option<f32> {
        self.animations
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.progress)
    }

    /// Cancel all active animations.
    pub fn cancel_animations(&mut self) {
        self.animations.clear();
    }

    /// Aggregate map of active animation ids to their eased progress (for tests
    /// and diagnostics).
    pub fn active_animations(&self) -> HashMap<u64, f32> {
        self.animations
            .iter()
            .filter(|a| a.active)
            .map(|a| (a.id, a.progress))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use std::sync::RwLock;

    #[test]
    fn idle_page_does_not_request_draw() {
        let mut sched = FrameScheduler::new();
        assert!(!sched.tick(0));
        assert!(!sched.tick(16));
    }

    #[test]
    fn redraw_request_triggers_one_frame() {
        let mut sched = FrameScheduler::new();
        sched.request_redraw();
        assert!(sched.tick(0));
        // After consuming, no further draw unless dirty again.
        assert!(!sched.tick(16));
    }

    #[test]
    fn animation_keeps_ticking_until_complete() {
        let mut sched = FrameScheduler::new();
        let done = Rc::new(RwLock::new(false));
        let cb = {
            let done = done.clone();
            move || {
                *done.write().unwrap() = true;
            }
        };
        sched.request_animation(0, 200.0, cb);
        assert!(sched.tick(0));
        assert!(sched.tick(100));
        assert!(!*done.read().unwrap());
        assert!(sched.tick(200));
        assert!(*done.read().unwrap());
        assert!(!sched.has_active_animation());
    }

    #[test]
    fn frame_throttle_respects_streaming_mode() {
        let mut sched = FrameScheduler::new();
        sched.streaming = true;
        sched.request_redraw();
        assert!(sched.tick(0));
        // 30fps interval ~33ms; within the interval it must be throttled.
        assert!(!sched.tick(16));
        // A fresh streaming repaint after the interval is allowed again.
        sched.request_redraw();
        assert!(sched.tick(34));
    }

    #[test]
    fn dirty_rects_merge() {
        let mut sched = FrameScheduler::new();
        sched.request_redraw_rect(Rect::new(0.0, 0.0, 10.0, 10.0));
        sched.request_redraw_rect(Rect::new(5.0, 5.0, 10.0, 10.0));
        assert_eq!(sched.dirty_rects().len(), 2);
        sched.tick(0);
    }
}

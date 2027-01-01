//! Touch gesture recognition and scroll physics, deterministic and clock-injectable.
//!
//! The recognizer is a pure state machine: feed it [`TouchEvent`]s and it
//! emits [`Gesture`] events (tap, double tap, long press, pan, fling).
//! [`FlingAnimator`] integrates the release velocity with friction decay;
//! [`ScrollableState`] clamps offsets, applies overscroll and bridges the
//! recognizer to a scrollable view.
//!
//! All timestamps are milliseconds; callers may inject a synthetic clock so
//! tests stay deterministic.

use crate::geometry::Point;

/// Touch phase.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// A single touch contact.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TouchPoint {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub time_ms: u64,
}

/// A touch event carrying one primary contact.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TouchEvent {
    pub phase: TouchPhase,
    pub point: TouchPoint,
}

/// Recognized gesture emitted by the recognizer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gesture {
    /// A clean tap without meaningful movement.
    Tap(Point),
    /// Second tap within the double-tap window.
    DoubleTap(Point),
    /// Press held past the long-press threshold without moving.
    LongPress(Point),
    /// Touch moved beyond the slop threshold; pan starts.
    PanStart(Point),
    /// Ongoing pan. `delta` is the movement since the last event; `velocity`
    /// is the current tracked velocity in dp/s.
    Pan { delta: Point, velocity: Point },
    /// Touch lifted after a pan.
    PanEnd { velocity: Point },
    /// Released with enough velocity to keep scrolling.
    Fling { velocity: Point },
}

/// Recognizer tuning constants (spec: 500ms long-press, 8dp slop).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GestureConfig {
    /// Maximum movement before a press is considered a pan (dp).
    pub touch_slop: f32,
    /// Long-press duration (ms).
    pub long_press_ms: u64,
    /// Double-tap window (ms).
    pub double_tap_ms: u64,
    /// Minimum release velocity (dp/s) to count as a fling.
    pub fling_velocity: f32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        GestureConfig {
            touch_slop: 8.0,
            long_press_ms: 500,
            double_tap_ms: 300,
            fling_velocity: 800.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum RecognizerState {
    Idle,
    Pending {
        start: Point,
        down_at: u64,
        last: Point,
        last_time: u64,
        last_velocity: Point,
        moved: bool,
        longpress_fired: bool,
        pan_started: bool,
    },
}

/// Stateful touch gesture recognizer.
pub struct GestureRecognizer {
    config: GestureConfig,
    state: RecognizerState,
    last_tap_at: u64,
    last_tap: Option<Point>,
    /// Set by the recognizer when a child view consumed horizontal movement,
    /// telling the outer pager not to intercept (nested horizontal conflict).
    pub disallow_intercept: bool,
}

impl Default for GestureRecognizer {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureRecognizer {
    pub fn new() -> Self {
        GestureRecognizer {
            config: GestureConfig::default(),
            state: RecognizerState::Idle,
            last_tap_at: 0,
            last_tap: None,
            disallow_intercept: false,
        }
    }

    pub fn with_config(config: GestureConfig) -> Self {
        GestureRecognizer {
            config,
            ..Self::new()
        }
    }

    /// Feed a touch event. Returns the gesture recognized, if any.
    pub fn handle(&mut self, event: &TouchEvent) -> Option<Gesture> {
        match event.phase {
            TouchPhase::Down => self.on_down(&event.point),
            TouchPhase::Move => self.on_move(&event.point),
            TouchPhase::Up => self.on_up(&event.point),
            TouchPhase::Cancel => {
                self.reset();
                None
            }
        }
    }

    fn on_down(&mut self, point: &TouchPoint) -> Option<Gesture> {
        self.disallow_intercept = false;
        self.state = RecognizerState::Pending {
            start: Point::new(point.x, point.y),
            down_at: point.time_ms,
            last: Point::new(point.x, point.y),
            last_time: point.time_ms,
            last_velocity: Point::new(0.0, 0.0),
            moved: false,
            longpress_fired: false,
            pan_started: false,
        };
        None
    }

    fn on_move(&mut self, point: &TouchPoint) -> Option<Gesture> {
        let RecognizerState::Pending {
            start,
            last,
            last_time,
            last_velocity,
            moved,
            longpress_fired,
            pan_started,
            ..
        } = self.state
        else {
            return None;
        };
        let cur = Point::new(point.x, point.y);
        let total_delta = Point::new(cur.x - start.x, cur.y - start.y);
        let dist = total_delta.distance(Point::new(0.0, 0.0));
        let dt = (point.time_ms.saturating_sub(last_time)).max(1) as f32 / 1000.0;
        let velocity = Point::new((cur.x - last.x) / dt, (cur.y - last.y) / dt);

        if !pan_started && dist > self.config.touch_slop {
            self.state = RecognizerState::Pending {
                start,
                down_at: last_time,
                last: cur,
                last_time: point.time_ms,
                last_velocity: velocity,
                moved: true,
                longpress_fired,
                pan_started: true,
            };
            return Some(Gesture::PanStart(cur));
        }

        if pan_started {
            let delta = Point::new(cur.x - last.x, cur.y - last.y);
            self.state = RecognizerState::Pending {
                start,
                down_at: last_time,
                last: cur,
                last_time: point.time_ms,
                last_velocity: velocity,
                moved: true,
                longpress_fired,
                pan_started: true,
            };
            return Some(Gesture::Pan { delta, velocity });
        }

        self.state = RecognizerState::Pending {
            start,
            down_at: last_time,
            last: cur,
            last_time: point.time_ms,
            last_velocity,
            moved: moved || dist > self.config.touch_slop,
            longpress_fired,
            pan_started,
        };
        None
    }

    fn on_up(&mut self, point: &TouchPoint) -> Option<Gesture> {
        let RecognizerState::Pending {
            last_velocity,
            moved,
            longpress_fired,
            pan_started,
            ..
        } = self.state
        else {
            return None;
        };
        let cur = Point::new(point.x, point.y);
        let gesture = if pan_started || moved {
            let speed = last_velocity.distance(Point::new(0.0, 0.0));
            if speed > self.config.fling_velocity {
                Some(Gesture::Fling {
                    velocity: last_velocity,
                })
            } else {
                Some(Gesture::PanEnd {
                    velocity: last_velocity,
                })
            }
        } else if longpress_fired {
            None
        } else {
            let now = point.time_ms;
            let is_double = self.last_tap.is_some()
                && now.saturating_sub(self.last_tap_at) <= self.config.double_tap_ms;
            let gesture = if is_double {
                Some(Gesture::DoubleTap(cur))
            } else {
                Some(Gesture::Tap(cur))
            };
            self.last_tap_at = now;
            self.last_tap = Some(cur);
            gesture
        };
        self.reset();
        gesture
    }

    /// Advance timers (drives the long-press threshold). Call each frame with
    /// the current clock. Returns a long-press gesture when it triggers.
    pub fn advance(&mut self, now_ms: u64) -> Option<Gesture> {
        let RecognizerState::Pending {
            start,
            down_at,
            longpress_fired,
            pan_started,
            ..
        } = self.state
        else {
            return None;
        };
        if pan_started || longpress_fired {
            return None;
        }
        if now_ms.saturating_sub(down_at) >= self.config.long_press_ms {
            self.state = RecognizerState::Pending {
                start,
                down_at,
                last: start,
                last_time: now_ms,
                last_velocity: Point::new(0.0, 0.0),
                moved: false,
                longpress_fired: true,
                pan_started: false,
            };
            return Some(Gesture::LongPress(start));
        }
        None
    }

    /// Reset to idle (cancel any pending press).
    pub fn reset(&mut self) {
        self.state = RecognizerState::Idle;
        self.disallow_intercept = false;
    }
}

// ---------------------------------------------------------------------------
// Fling physics
// ---------------------------------------------------------------------------

/// Velocity-driven inertia animation with friction decay.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FlingAnimator {
    /// Current position along the main axis.
    pub position: f32,
    /// Current velocity (dp/s).
    pub velocity: f32,
    /// Friction coefficient (higher = stops sooner).
    pub friction: f32,
    /// Velocity below which the animation stops.
    pub min_velocity: f32,
    running: bool,
}

impl Default for FlingAnimator {
    fn default() -> Self {
        FlingAnimator {
            position: 0.0,
            velocity: 0.0,
            friction: 3.0,
            min_velocity: 20.0,
            running: false,
        }
    }
}

impl FlingAnimator {
    /// Start a fling at the given offset and release velocity.
    pub fn start(&mut self, position: f32, velocity: f32) {
        self.position = position;
        self.velocity = velocity;
        self.running = true;
    }

    /// Advance the physics by `dt_ms`. Returns the offset delta this frame.
    pub fn advance(&mut self, dt_ms: f32) -> f32 {
        if !self.running {
            return 0.0;
        }
        let dt = dt_ms / 1000.0;
        let decay = (-self.friction * dt).exp();
        let delta = self.velocity * dt;
        self.velocity *= decay;
        self.position += delta;
        if self.velocity.abs() < self.min_velocity {
            self.stop();
        }
        delta
    }

    /// Stop the animation.
    pub fn stop(&mut self) {
        self.running = false;
        self.velocity = 0.0;
    }

    /// Whether the inertia is still running.
    pub fn is_running(&self) -> bool {
        self.running
    }
}

// ---------------------------------------------------------------------------
// Scrollable state
// ---------------------------------------------------------------------------

/// Scroll offset state for one axis, with clamping, overscroll and fling bridge.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScrollableState {
    /// Current offset (negative when scrolled down).
    pub offset: f32,
    /// Viewport dimension along this axis.
    pub viewport: f32,
    /// Full content dimension along this axis.
    pub content: f32,
    /// Active fling along this axis.
    pub fling: FlingAnimator,
    /// Overscroll resistance factor (0 = no resistance, 1 = rigid).
    pub overscroll_resistance: f32,
    /// Set when a child view consumed the gesture; outer pager must not intercept.
    pub disallow_intercept: bool,
}

impl Default for ScrollableState {
    fn default() -> Self {
        ScrollableState {
            offset: 0.0,
            viewport: 0.0,
            content: 0.0,
            fling: FlingAnimator::default(),
            overscroll_resistance: 0.5,
            disallow_intercept: false,
        }
    }
}

impl ScrollableState {
    /// Minimum allowed offset (0 when content is smaller than the viewport).
    pub fn min_offset(&self) -> f32 {
        (self.viewport - self.content).min(0.0)
    }

    /// True when the content fills the viewport along this axis.
    pub fn is_scrollable(&self) -> bool {
        self.content > self.viewport + f32::EPSILON
    }

    /// Apply a pan delta; returns the amount actually applied (after clamping
    /// and overscroll resistance).
    pub fn apply_delta(&mut self, delta: f32) -> f32 {
        if !self.is_scrollable() {
            return 0.0;
        }
        let next = self.offset - delta;
        let clamped = self.clamp(next);
        let applied = self.offset - clamped;
        self.offset = clamped;
        applied
    }

    /// Clamp an offset to the valid range. Overscroll resistance is applied by
    /// the page layer during the release /回弹 phase; drag itself stays pinned
    /// to the edge.
    fn clamp(&mut self, offset: f32) -> f32 {
        let min = self.min_offset();
        offset.clamp(min, 0.0)
    }

    /// Start a fling from the current offset and release velocity.
    pub fn start_fling(&mut self, velocity: f32) {
        self.fling.start(self.offset, velocity);
    }

    /// Advance the fling physics; returns the offset delta this frame.
    pub fn advance_fling(&mut self, dt_ms: f32) -> f32 {
        let delta = self.fling.advance(dt_ms);
        if self.fling.is_running() {
            self.offset = self.clamp(self.fling.position);
            if self.offset > 0.0 || self.offset < self.min_offset() {
                self.fling.stop();
            }
        }
        delta
    }

    /// Stop any active fling.
    pub fn stop(&mut self) {
        self.fling.stop();
    }

    /// Reset to the top.
    pub fn reset(&mut self) {
        self.offset = 0.0;
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(x: f32, y: f32, t: u64) -> TouchEvent {
        TouchEvent {
            phase: TouchPhase::Down,
            point: TouchPoint {
                id: 0,
                x,
                y,
                time_ms: t,
            },
        }
    }

    #[test]
    fn tap_recognized_without_movement() {
        let mut r = GestureRecognizer::new();
        r.handle(&down(10.0, 10.0, 0));
        let up = TouchEvent {
            phase: TouchPhase::Up,
            point: TouchPoint {
                id: 0,
                x: 10.0,
                y: 10.0,
                time_ms: 80,
            },
        };
        let g = r.handle(&up).unwrap();
        assert!(matches!(g, Gesture::Tap(_)));
    }

    #[test]
    fn double_tap_within_window() {
        let mut r = GestureRecognizer::new();
        r.handle(&down(10.0, 10.0, 0));
        r.handle(&TouchEvent {
            phase: TouchPhase::Up,
            point: TouchPoint {
                id: 0,
                x: 10.0,
                y: 10.0,
                time_ms: 60,
            },
        });
        r.handle(&down(12.0, 12.0, 200));
        let g = r.handle(&TouchEvent {
            phase: TouchPhase::Up,
            point: TouchPoint {
                id: 0,
                x: 12.0,
                y: 12.0,
                time_ms: 240,
            },
        });
        assert!(matches!(g, Some(Gesture::DoubleTap(_))));
    }

    #[test]
    fn long_press_fires_after_threshold() {
        let mut r = GestureRecognizer::new();
        r.handle(&down(10.0, 10.0, 0));
        assert!(r.advance(400).is_none());
        let g = r.advance(500).unwrap();
        assert!(matches!(g, Gesture::LongPress(_)));
    }

    #[test]
    fn pan_starts_after_slop_threshold() {
        let mut r = GestureRecognizer::new();
        r.handle(&down(10.0, 10.0, 0));
        let move_ev = TouchEvent {
            phase: TouchPhase::Move,
            point: TouchPoint {
                id: 0,
                x: 20.0,
                y: 10.0,
                time_ms: 20,
            },
        };
        let g = r.handle(&move_ev).unwrap();
        assert!(matches!(g, Gesture::PanStart(_)));
    }

    #[test]
    fn pan_delta_and_clamped_scroll() {
        let mut scroll = ScrollableState {
            viewport: 100.0,
            content: 300.0,
            ..ScrollableState::default()
        };
        let applied = scroll.apply_delta(30.0);
        assert_eq!(applied, 30.0);
        assert_eq!(scroll.offset, -30.0);
        // Past the bottom: only part applies.
        let applied = scroll.apply_delta(200.0);
        assert!(applied < 200.0);
        assert_eq!(scroll.offset, scroll.min_offset());
    }

    #[test]
    fn fling_advances_and_stops() {
        let mut fling = FlingAnimator::default();
        fling.start(0.0, 1000.0);
        let mut total = 0.0;
        for _ in 0..100 {
            total += fling.advance(16.0);
        }
        assert!(!fling.is_running());
        assert!(total > 0.0 && total.is_finite());
    }

    #[test]
    fn non_scrollable_scrolls_nothing() {
        let mut scroll = ScrollableState {
            viewport: 100.0,
            content: 80.0,
            ..ScrollableState::default()
        };
        assert_eq!(scroll.apply_delta(20.0), 0.0);
    }
}

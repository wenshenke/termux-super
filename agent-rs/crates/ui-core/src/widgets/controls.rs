//! Basic controls: switch, segmented control, progress bar, divider, status dot.

use crate::canvas::{Canvas, Paint};
use crate::geometry::{Point, Rect};
use crate::prefs::UiPrefs;
use crate::theme::Theme;

// ---------------------------------------------------------------------------
// Toggle
// ---------------------------------------------------------------------------

/// Switch state.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct ToggleState {
    pub on: bool,
}

/// Standard toggle dimensions (dp).
pub const TOGGLE_W: f32 = 44.0;
pub const TOGGLE_H: f32 = 22.0;

/// Draw a switch inside `rect` (track centered on the rect).
pub fn draw_toggle(canvas: &mut Canvas, rect: Rect, theme: &Theme, state: &ToggleState) {
    let c = &theme.colors;
    let track_color = if state.on { c.accent } else { c.surface_subtle };
    let track = Rect::new(rect.x, rect.center().y - TOGGLE_H / 2.0, TOGGLE_W, TOGGLE_H);
    canvas.fill_round_rect(track, TOGGLE_H / 2.0, &Paint::solid(track_color));

    let knob = 18.0;
    let knob_x = if state.on {
        track.right() - knob - 2.0
    } else {
        track.x + 2.0
    };
    let knob_rect = Rect::new(knob_x, track.center().y - knob / 2.0, knob, knob);
    canvas.fill_circle(knob_rect.center(), knob / 2.0, &Paint::solid(c.surface));
}

// ---------------------------------------------------------------------------
// Segmented control
// ---------------------------------------------------------------------------

/// Two-option segmented control (e.g. 插队 / 排队).
#[derive(Clone, PartialEq, Debug)]
pub struct SegmentedControl {
    pub options: Vec<String>,
    pub selected: usize,
}

/// Hit-test a segment index at the point.
pub fn segment_hit(rect: Rect, options: &[String], x: f32, y: f32) -> Option<usize> {
    if !rect.contains_point(Point::new(x, y)) || options.is_empty() {
        return None;
    }
    let w = rect.width / options.len() as f32;
    let idx = ((x - rect.x) / w).floor() as usize;
    Some(idx.min(options.len() - 1))
}

/// Draw the segmented control.
#[allow(clippy::too_many_arguments)]
pub fn draw_segmented(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    _prefs: &UiPrefs,
    control: &SegmentedControl,
) {
    let c = &theme.colors;
    canvas.fill_round_rect(rect, rect.height / 2.0, &Paint::solid(c.surface_subtle));
    let w = rect.width / control.options.len().max(1) as f32;
    for (i, _) in control.options.iter().enumerate() {
        let seg = Rect::new(rect.x + i as f32 * w, rect.y, w, rect.height);
        if i == control.selected {
            canvas.fill_round_rect(seg, seg.height / 2.0, &Paint::solid(c.accent_soft));
        }
    }
}

// ---------------------------------------------------------------------------
// Progress
// ---------------------------------------------------------------------------

/// Progress state.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct ProgressState {
    /// 0.0..=1.0 fraction.
    pub fraction: f32,
    /// Draw a circular ring instead of a linear bar.
    pub circular: bool,
}

/// Draw a linear progress bar (thin track + accent fill).
pub fn draw_progress(canvas: &mut Canvas, rect: Rect, theme: &Theme, state: &ProgressState) {
    let c = &theme.colors;
    let fraction = state.fraction.clamp(0.0, 1.0);
    if state.circular {
        let center = rect.center();
        let radius = rect.width.min(rect.height) / 2.0;
        let stroke = 2.0;
        canvas.stroke_circle(center, radius, stroke, &Paint::solid(c.surface_subtle));
        // Ring fill approximated by an arc path is left to the page layer;
        // here we draw an accent dot at the head position.
        if fraction > 0.0 {
            let head_x = center.x - fraction * radius;
            canvas.fill_circle(
                Point::new(head_x, center.y),
                stroke,
                &Paint::solid(c.accent),
            );
        }
    } else {
        let h = 4.0;
        let track = Rect::new(rect.x, rect.center().y - h / 2.0, rect.width, h);
        canvas.fill_round_rect(track, h / 2.0, &Paint::solid(c.surface_subtle));
        let fill_w = track.width * fraction;
        if fill_w > 0.0 {
            let fill = Rect::new(track.x, track.y, fill_w, h);
            canvas.fill_round_rect(fill, h / 2.0, &Paint::solid(c.accent));
        }
    }
}

// ---------------------------------------------------------------------------
// Divider
// ---------------------------------------------------------------------------

/// Draw a 0.75dp hairline divider across the rect width.
pub fn draw_divider(canvas: &mut Canvas, rect: Rect, theme: &Theme) {
    let line = Rect::new(
        rect.x,
        rect.center().y - theme.dims.stroke_hairline / 2.0,
        rect.width,
        theme.dims.stroke_hairline,
    );
    canvas.fill_rect(line, &Paint::solid(theme.colors.hairline));
}

// ---------------------------------------------------------------------------
// Status dot
// ---------------------------------------------------------------------------

/// Semantic status of a status dot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusKind {
    /// Idle / neutral.
    Idle,
    /// Success / running.
    Ok,
    /// Error / non-zero exit.
    Danger,
    /// Warning / truncated.
    Warning,
}

/// Draw a small status dot at `center`.
pub fn draw_status_dot(
    canvas: &mut Canvas,
    center: Point,
    theme: &Theme,
    kind: StatusKind,
    size: f32,
) {
    let color = match kind {
        StatusKind::Idle => theme.colors.text_tertiary,
        StatusKind::Ok => theme.colors.success,
        StatusKind::Danger => theme.colors.danger,
        StatusKind::Warning => theme.colors.warning,
    };
    canvas.fill_circle(center, size, &Paint::solid(color));
}

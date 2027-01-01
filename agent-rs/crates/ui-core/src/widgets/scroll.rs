//! Scrollable view: two-axis scroll state, scrollbar painting and list
//! virtualization helpers.

use crate::canvas::{Canvas, Paint};
use crate::geometry::{Rect, Size};
use crate::gesture::ScrollableState;
use crate::theme::Theme;

/// Two-axis scroll state for a [`ScrollView`](crate::widgets).
#[derive(Clone, PartialEq, Debug)]
pub struct ScrollViewState {
    pub x: ScrollableState,
    pub y: ScrollableState,
    /// Full content size in dp.
    pub content_size: Size,
}

impl Default for ScrollViewState {
    fn default() -> Self {
        ScrollViewState {
            x: ScrollableState::default(),
            y: ScrollableState::default(),
            content_size: Size::ZERO,
        }
    }
}

impl ScrollViewState {
    /// Set the viewport size and content size, preserving current offsets.
    pub fn set_viewport(&mut self, viewport: Size) {
        self.x.viewport = viewport.width;
        self.y.viewport = viewport.height;
        self.x.content = self.content_size.width;
        self.y.content = self.content_size.height;
    }

    /// Set the full content size.
    pub fn set_content_size(&mut self, content: Size) {
        self.content_size = content;
        self.x.content = content.width;
        self.y.content = content.height;
    }

    /// Apply a pan delta to both axes.
    pub fn apply_delta(&mut self, dx: f32, dy: f32) {
        self.x.apply_delta(dx);
        self.y.apply_delta(dy);
    }

    /// Start a fling on both axes.
    pub fn start_fling(&mut self, vx: f32, vy: f32) {
        self.x.start_fling(vx);
        self.y.start_fling(vy);
    }

    /// Advance fling physics by `dt_ms`. Returns true when still moving.
    pub fn advance_fling(&mut self, dt_ms: f32) -> bool {
        self.x.advance_fling(dt_ms);
        self.y.advance_fling(dt_ms);
        self.x.fling.is_running() || self.y.fling.is_running()
    }

    /// Current horizontal offset.
    pub fn offset_x(&self) -> f32 {
        self.x.offset
    }

    /// Current vertical offset.
    pub fn offset_y(&self) -> f32 {
        self.y.offset
    }

    /// Stop any active fling.
    pub fn stop(&mut self) {
        self.x.stop();
        self.y.stop();
    }

    /// Reset to the origin.
    pub fn reset(&mut self) {
        self.x.reset();
        self.y.reset();
    }
}

/// Paint the vertical scrollbar along the right edge of `viewport`.
pub fn draw_scrollbar_v(canvas: &mut Canvas, viewport: Rect, y: &ScrollableState, theme: &Theme) {
    if !y.is_scrollable() {
        return;
    }
    let thumb_w = 3.0;
    let thumb_h = (viewport.height * y.viewport / y.content).clamp(20.0, viewport.height);
    let scroll_range = y.content - y.viewport;
    let progress = if scroll_range <= 0.0 {
        0.0
    } else {
        (-y.offset / scroll_range).clamp(0.0, 1.0)
    };
    let thumb_y = viewport.y + progress * (viewport.height - thumb_h);
    let thumb = Rect::new(viewport.right() - thumb_w - 2.0, thumb_y, thumb_w, thumb_h);
    canvas.fill_round_rect(
        thumb,
        thumb_w / 2.0,
        &Paint::solid(theme.colors.text_tertiary.with_alpha(0.5)),
    );
}

/// Paint the horizontal scrollbar along the bottom edge of `viewport`.
pub fn draw_scrollbar_h(canvas: &mut Canvas, viewport: Rect, x: &ScrollableState, theme: &Theme) {
    if !x.is_scrollable() {
        return;
    }
    let thumb_h = 3.0;
    let thumb_w = (viewport.width * x.viewport / x.content).clamp(20.0, viewport.width);
    let scroll_range = x.content - x.viewport;
    let progress = if scroll_range <= 0.0 {
        0.0
    } else {
        (-x.offset / scroll_range).clamp(0.0, 1.0)
    };
    let thumb_x = viewport.x + progress * (viewport.width - thumb_w);
    let thumb = Rect::new(thumb_x, viewport.bottom() - thumb_h - 2.0, thumb_w, thumb_h);
    canvas.fill_round_rect(
        thumb,
        thumb_h / 2.0,
        &Paint::solid(theme.colors.text_tertiary.with_alpha(0.5)),
    );
}

// ---------------------------------------------------------------------------
// List virtualization
// ---------------------------------------------------------------------------

/// Compute the visible row range `(start, end)` for a fixed-height list.
///
/// `offset` is the current vertical offset (negative when scrolled down).
pub fn visible_range(
    item_count: usize,
    item_h: f32,
    viewport_h: f32,
    offset: f32,
) -> (usize, usize) {
    if item_count == 0 || item_h <= 0.0 {
        return (0, 0);
    }
    let scroll_top = (-offset).max(0.0);
    let first = (scroll_top / item_h).floor() as usize;
    let last_f = ((scroll_top + viewport_h) / item_h).ceil() as usize;
    let last = last_f.min(item_count);
    (first.min(item_count), last)
}

/// Which rows should keep their rendered nodes in the recycling pool, given
/// the current visible range and an existing pool size.
///
/// Rows just outside the visible band are kept warm; rows far outside are
/// candidates for release. The returned list lists row indices to retain.
pub fn recycle_hint(visible: (usize, usize), pool_size: usize) -> Vec<usize> {
    let (first, last) = visible;
    let margin = (pool_size / 2).max(1);
    let lo = first.saturating_sub(margin);
    let hi = last + margin;
    (lo..hi).collect()
}

/// Fixed-height list virtualization helper: tracks the row count and fixed row
/// height, and reports the visible range plus the recycling pool.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct ListView {
    pub item_count: usize,
    pub item_height: f32,
    pub viewport_height: f32,
}

impl ListView {
    /// Create a list with `item_count` rows of `item_height` each.
    pub fn new(item_count: usize, item_height: f32) -> Self {
        ListView {
            item_count,
            item_height,
            viewport_height: 0.0,
        }
    }

    /// Set the current viewport height.
    pub fn set_viewport(&mut self, viewport_height: f32) {
        self.viewport_height = viewport_height;
    }

    /// Visible row range for the current vertical offset (negative when scrolled).
    pub fn visible_range(&self, offset: f32) -> (usize, usize) {
        visible_range(
            self.item_count,
            self.item_height,
            self.viewport_height,
            offset,
        )
    }

    /// Row indices to keep warm in the node recycling pool.
    pub fn recycle(&self, offset: f32, pool_size: usize) -> Vec<usize> {
        recycle_hint(self.visible_range(offset), pool_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_range_covers_viewport() {
        let (start, end) = visible_range(100, 56.0, 300.0, 0.0);
        assert_eq!(start, 0);
        assert_eq!(end, 6);
        let (start, end) = visible_range(100, 56.0, 300.0, -112.0);
        assert_eq!(start, 2);
        assert!(end > 2);
    }

    #[test]
    fn empty_list_range() {
        assert_eq!(visible_range(0, 56.0, 300.0, 0.0), (0, 0));
    }

    #[test]
    fn recycle_hint_expands_margin() {
        let hint = recycle_hint((10, 15), 4);
        assert!(hint.contains(&10));
        assert!(hint.first().copied().unwrap() < 10);
    }
}

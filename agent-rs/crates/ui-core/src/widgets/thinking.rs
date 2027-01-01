//! Thinking block collapsible header: wave icon, elapsed time and chevron.

use crate::canvas::Canvas;
use crate::geometry::Rect;
use crate::icons::{self, Icon};
use crate::prefs::UiPrefs;
use crate::text::{FontStore, TextLayout};
use crate::theme::{Motion, Theme};

/// Collapsible reasoning block state.
#[derive(Clone, PartialEq, Debug)]
pub struct ThinkingBlockState {
    /// Elapsed reasoning time in milliseconds.
    pub elapsed_ms: u64,
    /// Whether the body is collapsed.
    pub collapsed: bool,
    /// Expand/collapse animation progress: 0 fully collapsed, 1 expanded.
    pub progress: f32,
}

impl Default for ThinkingBlockState {
    fn default() -> Self {
        ThinkingBlockState {
            elapsed_ms: 0,
            collapsed: true,
            progress: 0.0,
        }
    }
}

/// Format an elapsed duration as a short meta label.
pub fn format_elapsed(ms: u64) -> String {
    if ms < 1000 {
        format!("{}ms", ms)
    } else {
        let secs = ms as f32 / 1000.0;
        if secs < 10.0 {
            format!("{secs:.1}s")
        } else {
            format!("{:.0}s", secs)
        }
    }
}

/// Header row height (dp).
pub const THINKING_HEADER_H: f32 = 40.0;

/// Draw the thinking block header.
#[allow(clippy::too_many_arguments)]
pub fn draw_thinking(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    prefs: &UiPrefs,
    state: &ThinkingBlockState,
    store: &mut FontStore,
    layout: Option<&TextLayout>,
) {
    let c = &theme.colors;
    let eased = Motion::ease(state.progress);

    // Wave icon pulses softly while still reasoning (collapsed).
    let icon_color = if state.collapsed {
        c.text_secondary
    } else {
        c.accent
    };
    let icon_size = 20.0;
    let icon_rect = Rect::new(
        rect.x + theme.dims.spacing(2),
        rect.center().y - icon_size / 2.0,
        icon_size,
        icon_size,
    );
    icons::draw_icon(
        canvas,
        Icon::ThinkingWave,
        icon_rect,
        icon_color,
        prefs.icon_stroke_width_dp,
    );

    if let Some(layout) = layout {
        let size = layout.measure();
        let x = icon_rect.right() + theme.dims.spacing(2);
        let y = rect.center().y - size.height / 2.0;
        layout.draw(store, canvas, x, y, c.text_secondary, None);
    }

    // Chevron rotates between down (expanded) and up (collapsed) per the eased
    // progress; the page layer owns the body height animation.
    let chevron = if state.collapsed {
        Icon::ChevronDown
    } else {
        Icon::ChevronUp
    };
    let chevron_size = 18.0;
    let chevron_rect = Rect::new(
        rect.right() - theme.dims.spacing(2) - chevron_size,
        rect.center().y - chevron_size / 2.0,
        chevron_size,
        chevron_size,
    );
    icons::draw_icon(
        canvas,
        chevron,
        chevron_rect,
        c.text_tertiary,
        prefs.icon_stroke_width_dp,
    );

    let _ = eased;
}

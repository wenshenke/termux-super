//! The Via-style input capsule: adjustable radius, border and background
//! opacity, multiline adaptive height, accent caret and IME composing underline.

use crate::canvas::{Canvas, Paint};
use crate::editor::TextEditorState;
use crate::geometry::Rect;
use crate::prefs::UiPrefs;
use crate::text::{FontStore, TextLayout};
use crate::theme::Theme;

/// Static appearance configuration for the input capsule.
#[derive(Clone, PartialEq, Debug)]
pub struct InputCapsule {
    pub placeholder: String,
    /// Currently focused (draws accent border and caret).
    pub focused: bool,
    /// Allow wrapping onto several lines.
    pub multiline: bool,
}

impl Default for InputCapsule {
    fn default() -> Self {
        InputCapsule {
            placeholder: String::new(),
            focused: false,
            multiline: true,
        }
    }
}

/// Horizontal inner padding (dp).
pub const INPUT_PADDING_X: f32 = 12.0;
/// Vertical inner padding (dp).
pub const INPUT_PADDING_Y: f32 = 10.0;
/// Maximum lines for an adaptive multiline input.
pub const MAX_LINES: u32 = 5;

/// Draw the input capsule.
///
/// `text_layout` and `placeholder_layout` are prepared by the page layer. The
/// caret and selection are derived from the [`TextEditorState`].
#[allow(clippy::too_many_arguments)]
pub fn draw_input_capsule(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    prefs: &UiPrefs,
    state: &TextEditorState,
    capsule: &InputCapsule,
    store: &mut FontStore,
    text_layout: Option<&TextLayout>,
    placeholder_layout: Option<&TextLayout>,
    now_ms: u64,
) {
    let c = &theme.colors;
    let radius = prefs.input_corner_radius_dp;
    let border_w = prefs.border_stroke_width_dp;

    // Background: surface with configurable opacity.
    let bg = c.surface.with_alpha(prefs.surface_opacity);
    canvas.fill_round_rect(rect, radius, &Paint::solid(bg));

    // Border: hairline by default, accent while focused.
    let border_color = if capsule.focused {
        c.accent
    } else {
        c.hairline
    };
    let stroke_paint = Paint::solid(border_color);
    canvas.stroke_round_rect(rect, radius, border_w, &stroke_paint);

    let text_x = rect.x + INPUT_PADDING_X;
    let text_y = rect.y + INPUT_PADDING_Y;

    // Selection highlight behind the text.
    if let Some(layout) = text_layout {
        let sel = state.selection_bounds();
        if let Some((start, end)) = sel {
            for s in layout.selection_rects(start, end) {
                let s = Rect::new(text_x + s.x, text_y + s.y, s.width, s.height);
                canvas.fill_round_rect(s, theme.dims.radius_small, &Paint::solid(c.accent_soft));
            }
        }
    }

    if state.text().is_empty() {
        if let Some(layout) = placeholder_layout {
            layout.draw(store, canvas, text_x, text_y, c.text_tertiary, None);
        }
    } else if let Some(layout) = text_layout {
        layout.draw(store, canvas, text_x, text_y, c.text_primary, None);
    }

    // IME composing underline.
    if let Some(composing) = state.composing() {
        if let Some(layout) = text_layout {
            for s in layout.selection_rects(composing.start, composing.end) {
                let underline = Rect::new(
                    text_x + s.x,
                    text_y + s.y + s.height - 1.0,
                    s.width,
                    theme.dims.stroke_accent,
                );
                canvas.fill_rect(underline, &Paint::solid(c.accent));
            }
        }
    }

    // Caret (2dp accent, breathing blink).
    if capsule.focused && state.caret_visible(now_ms, 500) {
        if let Some(layout) = text_layout {
            let caret = layout.cursor_rect(state.cursor());
            let caret_rect = Rect::new(
                text_x + caret.x,
                text_y + caret.y,
                theme.dims.stroke_accent,
                caret.height,
            );
            canvas.fill_round_rect(caret_rect, 1.0, &Paint::solid(c.accent));
        }
    }
}

/// Preferred capsule height for a given number of laid-out lines.
pub fn preferred_height(line_height: f32, lines: u32) -> f32 {
    let lines = lines.clamp(1, MAX_LINES);
    line_height * lines as f32 + INPUT_PADDING_Y * 2.0
}

//! Overlays: scrim, popover menu, bottom sheet and non-modal toast.
//!
//! Floating surfaces are the only elements allowed to carry a soft shadow
//! (spec §10.2: zero elevation elsewhere). Enter/exit lasts 220ms and is
//! driven by an external animation progress value; the widget itself stays a
//! pure painter.

use crate::canvas::{Canvas, Paint};
use crate::geometry::Rect;
use crate::prefs::UiPrefs;
use crate::text::{FontStore, TextLayout};
use crate::theme::{Motion, Theme};

/// Draw the modal scrim covering `bounds`.
pub fn draw_scrim(canvas: &mut Canvas, bounds: Rect, theme: &Theme) {
    canvas.fill_rect(bounds, &Paint::solid(theme.colors.scrim));
}

/// Draw a popover menu rectangle. `progress` 0..=1 fades and slides it in.
#[allow(clippy::too_many_arguments)]
pub fn draw_popover(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    prefs: &UiPrefs,
    progress: f32,
) {
    let alpha = Motion::ease(progress);
    let bg = theme.colors.surface.with_alpha(alpha);
    let border = theme.colors.hairline.with_alpha(alpha);
    canvas.fill_round_rect(rect, theme.dims.radius_medium, &Paint::solid(bg));
    canvas.stroke_round_rect(
        rect,
        theme.dims.radius_medium,
        prefs.border_stroke_width_dp,
        &Paint::solid(border),
    );
}

/// Draw a bottom sheet anchored at the bottom of `bounds`. `progress` 0..=1
/// slides it up from the bottom.
#[allow(clippy::too_many_arguments)]
pub fn draw_bottom_sheet(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    prefs: &UiPrefs,
    progress: f32,
) {
    let alpha = Motion::ease(progress);
    let bg = theme.colors.surface.with_alpha(alpha);
    // Soft 8% shadow: a translucent dark rounded band just above the sheet.
    let shadow = Rect::new(rect.x, rect.y - 4.0, rect.width, 4.0);
    let shadow_color = theme.colors.bg.with_alpha(0.08 * alpha);
    canvas.fill_round_rect(shadow, theme.dims.radius_large, &Paint::solid(shadow_color));
    canvas.fill_round_rect(rect, theme.dims.radius_large, &Paint::solid(bg));
    let _ = prefs;
}

// ---------------------------------------------------------------------------
// Toast
// ---------------------------------------------------------------------------

/// A non-modal toast that auto-dismisses after `max_ms`.
#[derive(Clone, PartialEq, Debug)]
pub struct ToastState {
    pub text: String,
    /// Remaining milliseconds before dismissal.
    pub remaining_ms: u64,
    /// Total lifetime in milliseconds.
    pub max_ms: u64,
}

impl ToastState {
    /// Construct a toast with a default 2.4s lifetime.
    pub fn new(text: String) -> Self {
        ToastState {
            text,
            remaining_ms: 2400,
            max_ms: 2400,
        }
    }

    /// Advance the lifetime clock. Returns true when the toast should still show.
    pub fn advance(&mut self, dt_ms: u64) -> bool {
        self.remaining_ms = self.remaining_ms.saturating_sub(dt_ms);
        self.remaining_ms > 0
    }

    /// Fade-out factor: 1 fully visible, 0 gone. Fades during the last 200ms.
    pub fn fade(&self) -> f32 {
        if self.remaining_ms > 200 {
            1.0
        } else {
            self.remaining_ms as f32 / 200.0
        }
    }
}

/// Draw the toast centered horizontally near the lower third of `bounds`.
#[allow(clippy::too_many_arguments)]
pub fn draw_toast(
    canvas: &mut Canvas,
    bounds: Rect,
    theme: &Theme,
    state: &ToastState,
    store: &mut FontStore,
    layout: Option<&TextLayout>,
) {
    let alpha = state.fade();
    let bg = theme.colors.surface_subtle.with_alpha(alpha);
    let height = 36.0;
    let width = layout
        .map(|l| l.measure().width + 24.0)
        .unwrap_or(120.0)
        .min(bounds.width - 32.0);
    let rect = Rect::new(
        bounds.center().x - width / 2.0,
        bounds.bottom() - bounds.height * 0.25 - height / 2.0,
        width,
        height,
    );
    canvas.fill_round_rect(rect, height / 2.0, &Paint::solid(bg));
    if let Some(layout) = layout {
        let size = layout.measure();
        let x = rect.center().x - size.width / 2.0;
        let y = rect.center().y - size.height / 2.0;
        layout.draw(
            store,
            canvas,
            x,
            y,
            theme.colors.text_secondary.with_alpha(alpha),
            None,
        );
    }
}

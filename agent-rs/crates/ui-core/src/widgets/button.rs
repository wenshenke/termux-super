//! Button variants: primary, ghost, capsule, icon button.

use crate::canvas::{Canvas, Paint};
use crate::geometry::{Color, Rect};
use crate::icons::{self, Icon};
use crate::prefs::UiPrefs;
use crate::text::{FontStore, TextLayout};
use crate::theme::Theme;

/// Button appearance.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonKind {
    /// Solid accent fill, light text.
    Primary,
    /// Bare, no background; text-colored label.
    Ghost,
    /// Tinted accent-soft capsule.
    Capsule,
    /// Bare icon-only button (40dp touch target).
    Icon,
}

/// Transient interaction state.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct ButtonState {
    /// Finger currently pressed (100ms press feedback).
    pub pressed: bool,
    /// Disabled: muted colors, no press feedback.
    pub enabled: bool,
}

/// Button content.
#[derive(Clone, PartialEq, Debug)]
pub struct Button {
    pub kind: ButtonKind,
    pub label: String,
    pub icon: Option<Icon>,
}

/// Draw a button. `label_layout` is the laid-out label; pass [`None`] for an
/// icon-only button.
#[allow(clippy::too_many_arguments)]
pub fn draw_button(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    prefs: &UiPrefs,
    button: &Button,
    state: &ButtonState,
    store: &mut FontStore,
    label_layout: Option<&TextLayout>,
) {
    let c = &theme.colors;
    let (bg, fg) = match button.kind {
        ButtonKind::Primary => {
            if state.enabled {
                (c.accent, c.surface)
            } else {
                (c.surface_subtle, c.text_tertiary)
            }
        }
        ButtonKind::Ghost => (Color::TRANSPARENT, c.text_primary),
        ButtonKind::Capsule => (c.accent_soft, c.accent),
        ButtonKind::Icon => (Color::TRANSPARENT, c.text_primary),
    };

    let radius = match button.kind {
        ButtonKind::Capsule => rect.height / 2.0,
        _ => theme.dims.radius_medium,
    };

    if bg != Color::TRANSPARENT {
        let mut bg = bg;
        if state.pressed && state.enabled {
            bg = bg.with_alpha(0.85);
        }
        canvas.fill_round_rect(rect, radius, &Paint::solid(bg));
    } else if state.pressed && state.enabled {
        canvas.fill_round_rect(rect, radius, &Paint::solid(c.surface_subtle));
    }

    if let Some(icon) = button.icon {
        let box_size = rect.height.min(24.0);
        let icon_rect = Rect::new(
            rect.x + theme.dims.spacing(1),
            rect.center().y - box_size / 2.0,
            box_size,
            box_size,
        );
        icons::draw_icon(canvas, icon, icon_rect, fg, prefs.icon_stroke_width_dp);
    }

    if let Some(layout) = label_layout {
        let label_size = layout.measure();
        let total_w = match button.icon {
            Some(_) => 24.0 + theme.dims.spacing(1) + label_size.width,
            None => label_size.width,
        };
        let x = rect.center().x - total_w / 2.0;
        let y = rect.center().y - label_size.height / 2.0;
        layout.draw(store, canvas, x, y, fg, None);
    }
}

/// Minimum recommended touch target for a button (40dp).
pub fn touch_target() -> f32 {
    40.0
}

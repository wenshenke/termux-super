//! Label chips / removable capsules (path chips, tag lists, quick chips).

use crate::canvas::{Canvas, Paint};
use crate::geometry::Rect;
use crate::icons::{self, Icon};
use crate::prefs::UiPrefs;
use crate::text::{FontStore, TextLayout};
use crate::theme::Theme;

/// A pill-shaped label.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Capsule {
    pub label: String,
    /// Shows a close × the user can tap.
    pub removable: bool,
    /// Selected / active appearance.
    pub selected: bool,
}

/// Standard capsule height (dp).
pub const CAPSULE_HEIGHT: f32 = 28.0;

/// The close-button hit area inside a capsule.
pub fn close_rect(rect: Rect) -> Rect {
    let side = rect.height.min(20.0);
    Rect::new(rect.right() - rect.height, rect.y, rect.height, rect.height)
        .intersection(Rect::new(rect.right() - side, rect.y, side, side))
        .unwrap_or(Rect::new(rect.right() - side, rect.y, side, side))
}

/// Draw the capsule.
#[allow(clippy::too_many_arguments)]
pub fn draw_capsule(
    canvas: &mut Canvas,
    rect: Rect,
    theme: &Theme,
    prefs: &UiPrefs,
    capsule: &Capsule,
    store: &mut FontStore,
    label_layout: Option<&TextLayout>,
) {
    let c = &theme.colors;
    let (bg, fg) = if capsule.selected {
        (c.accent_soft, c.accent)
    } else {
        (c.surface_subtle, c.text_primary)
    };
    canvas.fill_round_rect(rect, rect.height / 2.0, &Paint::solid(bg));

    if let Some(layout) = label_layout {
        let label_size = layout.measure();
        let x = rect.x + theme.dims.spacing(2);
        let y = rect.center().y - label_size.height / 2.0;
        layout.draw(store, canvas, x, y, fg, None);
    }

    if capsule.removable {
        let close = close_rect(rect);
        let size = 12.0;
        let icon_rect = Rect::new(
            close.center().x - size / 2.0,
            close.center().y - size / 2.0,
            size,
            size,
        );
        icons::draw_icon(
            canvas,
            Icon::Close,
            icon_rect,
            fg,
            prefs.icon_stroke_width_dp,
        );
    }
}

/// Preferred horizontal padding inside a capsule.
pub fn horizontal_padding(theme: &Theme) -> f32 {
    theme.dims.spacing(2)
}

/// Gap between adjacent chips in a [`ChipGroup`].
pub const CHIP_GAP: f32 = 8.0;

/// A horizontal row of capsules (tag list / quick chips).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ChipGroup {
    pub chips: Vec<Capsule>,
}

impl ChipGroup {
    /// Number of chips.
    pub fn len(&self) -> usize {
        self.chips.len()
    }

    /// Whether the group has no chips.
    pub fn is_empty(&self) -> bool {
        self.chips.is_empty()
    }
}

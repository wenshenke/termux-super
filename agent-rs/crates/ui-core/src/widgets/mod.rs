//! Self-drawn widgets (spec §10.2, §10.3, §8.2).
//!
//! Every widget is a plain state struct plus a [`draw`] helper that paints
//! straight onto a [`Canvas`] using the active [`Theme`] and [`UiPrefs`]. There
//! are no Android template widgets here: buttons, capsules, switches, segments,
//! sheets, toasts, progress, dividers and the thinking block are all rasterized
//! by the pure-Rust engine.
//!
//! Hit testing is exposed as small pure functions so the page layer can route
//! gestures to the right component without owning any drawing code.

pub mod button;
pub mod capsule;
pub mod controls;
pub mod input;
pub mod overlay;
pub mod scroll;
pub mod thinking;

pub use button::*;
pub use capsule::*;
pub use controls::*;
pub use input::*;
pub use overlay::*;
pub use scroll::*;
pub use thinking::*;

use crate::geometry::Rect;

/// Returns true when a point falls inside the rectangle (standard hit area).
pub fn hit_test(rect: Rect, x: f32, y: f32) -> bool {
    rect.contains_point(crate::geometry::Point::new(x, y))
}

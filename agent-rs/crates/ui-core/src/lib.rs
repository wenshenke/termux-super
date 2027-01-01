//! # ui-core
//!
//! Pure-Rust self-drawn UI engine for the Termux Agent shell. It has **zero**
//! Android / JNI / system template-widget dependency: everything the UI paints
//! is rasterized by this crate on a [`Canvas`] (tiny-skia), laid out with the
//! flexbox engine ([`LayoutTree`], taffy), shaped with cosmic-text + swash, and
//! driven by deterministic gesture / animation / frame schedulers.
//!
//! ## Modules
//!
//! * [`theme`] — ViaCore design tokens (light/dark colors, spacing, radii,
//!   strokes, type scale, motion easing) derived from persisted [`prefs::UiPrefs`].
//! * [`prefs`] — persisted `ui-prefs.json` preferences with atomic writes and
//!   corrupt-file fallback.
//! * [`canvas`] — tiny-skia raster surface, painter primitives, raw pixel
//!   access for the Android shell blit.
//! * [`geometry`] — pure value types: [`Color`], [`Point`], [`Size`], [`Rect`].
//! * [`text`] — font store, paragraph layout, hit-testing, cursor/selection
//!   rectangles, glyph blitting and a markdown block model.
//! * [`editor`] — text editor state, IME composing bridge, undo/redo,
//!   grapheme-safe deletion.
//! * [`layout`] — taffy-backed layout tree and style builder.
//! * [`gesture`] — touch recognizer, fling physics and scrollable state.
//! * [`icons`] — the hand-drawn 24×24 vector icon catalog.
//! * [`frame`] — dirty-region and animation frame scheduler with frame caps.
//! * [`widgets`] — self-drawn components: buttons, capsules, input capsule,
//!   toggle, segmented control, scroll view, popover / sheet, toast, progress,
//!   divider, thinking block, status dot.

pub mod canvas;
pub mod editor;
pub mod frame;
pub mod geometry;
pub mod gesture;
pub mod icons;
pub mod layout;
pub mod prefs;
pub mod text;
pub mod theme;
pub mod widgets;

// ---------------------------------------------------------------------------
// Stable public re-exports for the page layer and the Android shell.
// ---------------------------------------------------------------------------

pub use canvas::{Canvas, Paint, PaintKind};
pub use editor::{ComposingRange, TextEditorState};
pub use frame::{FrameScheduler, FRAME_INTERVAL_30FPS, FRAME_INTERVAL_60FPS};
pub use geometry::{Color, ColorParseError, Point, Rect, Size};
pub use gesture::{
    FlingAnimator, Gesture, GestureConfig, GestureRecognizer, ScrollableState, TouchEvent,
    TouchPhase, TouchPoint,
};
pub use icons::{build_path, draw_icon, icon_path_bounds, Icon};
pub use layout::styles;
pub use layout::{LayoutBox, LayoutTree, MeasureFn};
pub use prefs::UiPrefs;
pub use text::markdown::{block_text_style, BlockKind, MarkdownBlock, MarkdownDoc, TextSpan};
pub use text::{EmojiFallback, FontStore, TextLayout, TextStyle, WrapMode};
pub use theme::{
    AccentPreset, ColorTokens, Dimensions, Motion, Theme, ThemeMode, Typography, ACCENT_PRESETS,
};

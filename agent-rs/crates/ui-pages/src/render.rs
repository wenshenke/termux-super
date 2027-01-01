//! Shared per-frame drawing context and the render result handed back to the
//! shell.
//!
//! ## Frame buffer format
//!
//! The [`Canvas`](ui_core::Canvas) pixmap is **RGBA8, premultiplied alpha**,
//! row-major, top-left origin, stride `width * 4` bytes. The shell blits it
//! into an `android.graphics.Bitmap` configured with
//! `Config.HARDWARE`/`ARGB_8888` and the matching density. All coordinates
//! passed to helpers here are in dp; the shell converts touches from physical
//! pixels to dp by dividing by the surface density.

use crate::action::UiAction;
use ui_core::{
    Canvas, Color, FontStore, Icon, Paint, Point, Rect, Size, TextLayout, TextStyle, Theme,
    UiPrefs, WrapMode,
};

/// Per-frame mutable context handed to every page view.
pub struct Ctx<'a> {
    /// Raster target.
    pub canvas: &'a mut Canvas,
    /// Resolved color / spacing / motion tokens.
    pub theme: &'a Theme,
    /// Persisted preferences (font scale, reduced motion, collapse lines…).
    pub prefs: &'a UiPrefs,
    /// Shared font store (glyph cache lives here between frames).
    pub fonts: &'a mut FontStore,
    /// Available page rect in dp.
    pub bounds: Rect,
    /// Current clock in milliseconds.
    pub now_ms: u64,
}

impl<'a> Ctx<'a> {
    /// Global font scale from preferences (already clamped by the prefs store).
    pub fn font_scale(&self) -> f32 {
        self.prefs.font_scale.clamp(0.85, 1.3)
    }

    /// Body text style scaled by the preference font scale.
    pub fn body_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.body * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }

    /// Auxiliary / secondary text style.
    pub fn aux_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.aux * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }

    /// Tiny caption style.
    pub fn tiny_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.tiny * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }

    /// Monospace code style.
    pub fn code_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.code * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: true,
        }
    }

    /// Title / headline style.
    pub fn title_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.title * self.font_scale(),
            line_height: 0.0,
            weight: Some(600),
            mono: false,
        }
    }

    /// Layout a paragraph without painting it.
    pub fn layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        wrap: WrapMode,
    ) -> TextLayout {
        self.fonts
            .layout_text(text, style, max_width.max(1.0), wrap)
    }

    /// Measure a paragraph without painting it.
    pub fn measure(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        wrap: WrapMode,
    ) -> Size {
        self.layout(text, style, max_width, wrap).measure()
    }

    /// Lay out and draw a paragraph at `(x, y)`, returning its size.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        style: &TextStyle,
        max_width: f32,
        wrap: WrapMode,
    ) -> Size {
        let layout = self.layout(text, style, max_width, wrap);
        let size = layout.measure();
        layout.draw(self.fonts, self.canvas, x, y, color, None);
        size
    }

    /// Fill a solid rectangle.
    pub fn fill(&mut self, rect: Rect, color: Color) {
        self.canvas.fill_rect(rect, &Paint::solid(color));
    }

    /// Fill a rounded rectangle.
    pub fn fill_round(&mut self, rect: Rect, radius: f32, color: Color) {
        self.canvas
            .fill_round_rect(rect, radius, &Paint::solid(color));
    }

    /// Stroke a rounded rectangle.
    pub fn stroke_round(&mut self, rect: Rect, radius: f32, color: Color, width: f32) {
        self.canvas
            .stroke_round_rect(rect, radius, width, &Paint::solid(color));
    }

    /// Draw a catalog icon centered inside `rect`.
    pub fn icon(&mut self, icon: Icon, rect: Rect, color: Color) {
        let stroke = self.prefs.icon_stroke_width_dp;
        ui_core::draw_icon(self.canvas, icon, rect, color, stroke);
    }

    /// Full-width horizontal hairline at `y`.
    pub fn hairline_h(&mut self, y: f32, color: Color) {
        let rect = make_rect(self.bounds.x, y, self.bounds.right(), y + 1.0);
        self.fill(rect, color);
    }

    /// Spacing token at the given index (0..=7).
    pub fn spacing(&self, index: usize) -> f32 {
        self.theme.dims.spacing(index)
    }

    /// Viewport top bar height.
    pub fn top_bar_height(&self) -> f32 {
        self.theme.dims.top_bar
    }

    /// Touch target minimum side.
    pub fn touch_target(&self) -> f32 {
        self.theme.dims.touch_target
    }
}

/// Result of rendering one page surface.
pub struct RenderResult<'a> {
    /// Rasterized frame buffer (RGBA8 premultiplied).
    pub canvas: &'a Canvas,
    /// Page id that was rendered.
    pub page_id: i32,
    /// Surface size in dp.
    pub size: Size,
    /// Actions accumulated during the frame (haptic, navigation, commands…).
    pub actions: Vec<UiAction>,
    /// Rectangles (dp) where the shell must embed a native surface (terminal
    /// viewport, WebView). Empty for pure self-drawn pages.
    pub native_rects: Vec<Rect>,
    /// Whether the page wants another frame soon (streaming caret, toast…).
    pub needs_redraw: bool,
}

impl<'a> RenderResult<'a> {
    /// Convenience: borrow the pixel bytes of the frame buffer.
    pub fn pixels(&self) -> &[u8] {
        self.canvas.pixels()
    }

    /// Byte stride of the frame buffer.
    pub fn stride(&self) -> usize {
        self.canvas.stride()
    }
}

/// Construct a rectangle from its top-left and bottom-right bounds (dp).
///
/// [`Rect::new`] takes `(x, y, width, height)`; page code mostly reasons in
/// top-left / bottom-right coordinates, so this helper keeps call sites explicit.
pub fn make_rect(x1: f32, y1: f32, x2: f32, y2: f32) -> Rect {
    Rect::new(x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0))
}

/// Hit region registered during drawing, resolved on the next touch.
#[derive(Clone, PartialEq, Debug)]
pub struct HitRegion<T> {
    pub rect: Rect,
    pub target: T,
}

impl<T> HitRegion<T> {
    /// Construct a hit region.
    pub fn new(rect: Rect, target: T) -> Self {
        HitRegion { rect, target }
    }
}

/// First hit (topmost) whose rect contains `point`, walking regions in reverse
/// draw order so later-drawn overlays win.
pub fn hit_at<T>(regions: &[HitRegion<T>], point: Point) -> Option<&T> {
    regions
        .iter()
        .rev()
        .find(|region| region.rect.contains_point(point))
        .map(|region| &region.target)
}

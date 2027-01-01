//! Shared per-frame drawing context and the render result handed back to the
//! shell.
//!
//! ## Coordinate convention
//!
//! All **layout** coordinates, sizes, radii and font sizes passed to page code
//! are in **dp** (density-independent pixels). The [`Ctx`] holds the active
//! density (`scale`) and converts every dp value to physical pixels at draw
//! time: geometry is rasterized on the physical-pixel canvas, and text is
//! laid out with `font_size × scale` so glyphs are rasterized at the physical
//! resolution (the frame is **not** a dp-sized buffer later upscaled).
//!
//! ## Frame buffer format
//!
//! The [`Canvas`](ui_core::Canvas) pixmap is **RGBA8, premultiplied alpha**,
//! row-major, top-left origin. The buffer is `width_px × height_px` physical
//! pixels; byte stride is `width_px * 4`. The shell blits it into an
//! `android.graphics.Bitmap` configured with `Config.HARDWARE`/`ARGB_8888`.
//! Hit regions and [`RenderResult`] geometry stay in dp; the shell converts
//! touches from physical pixels to dp by dividing by the surface density.

use crate::action::UiAction;
use ui_core::{
    Canvas, Color, FontStore, Icon, Paint, Point, Rect, Size, TextLayout, TextStyle, Theme,
    UiPrefs, WrapMode,
};

/// Per-frame mutable context handed to every page view.
pub struct Ctx<'a> {
    /// Raster target (physical-pixel buffer).
    pub canvas: &'a mut Canvas,
    /// Resolved color / spacing / motion tokens.
    pub theme: &'a Theme,
    /// Persisted preferences (font scale, reduced motion, collapse…).
    pub prefs: &'a UiPrefs,
    /// Shared font store (glyph cache lives between frames).
    pub fonts: &'a mut FontStore,
    /// Available page rect in dp.
    pub bounds: Rect,
    /// Current clock in milliseconds.
    pub now_ms: u64,
    /// Active density (physical pixels per dp), always `>= 1.0`.
    pub scale: f32,
}

impl<'a> Ctx<'a> {
    /// Effective density, clamped to at least 1.0.
    #[inline]
    fn s(&self) -> f32 {
        self.scale.max(1.0)
    }

    /// Convert a dp length/offset to physical pixels.
    #[inline]
    fn p(&self, dp: f32) -> f32 {
        dp * self.s()
    }

    /// Convert a dp rect to a physical-pixel rect.
    fn p_rect(&self, r: Rect) -> Rect {
        Rect::new(self.p(r.x), self.p(r.y), self.p(r.width), self.p(r.height))
    }

    /// Convert a dp point to a physical-pixel point.
    fn p_point(&self, p: Point) -> Point {
        Point::new(self.p(p.x), self.p(p.y))
    }

    /// Scale a text style to physical pixels while preserving weight/mono.
    fn scaled_style(&self, style: &TextStyle) -> TextStyle {
        TextStyle {
            font_size: self.p(style.font_size),
            line_height: if style.line_height > 0.0 {
                self.p(style.line_height)
            } else {
                0.0
            },
            weight: style.weight,
            mono: style.mono,
        }
    }

    /// Global font scale from preferences (already clamped by the prefs store).
    pub fn font_scale(&self) -> f32 {
        self.prefs.font_scale.clamp(0.85, 1.3)
    }

    /// Body text style (dp).
    pub fn body_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.body * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }

    /// Auxiliary / secondary text style (dp).
    pub fn aux_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.aux * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }

    /// Tiny caption style (dp).
    pub fn tiny_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.tiny * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }

    /// Monospace code style (dp).
    pub fn code_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.code * self.font_scale(),
            line_height: 0.0,
            weight: None,
            mono: true,
        }
    }

    /// Title / headline style (dp).
    pub fn title_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.theme.typography.title * self.font_scale(),
            line_height: 0.0,
            weight: Some(600),
            mono: false,
        }
    }

    /// Layout a paragraph without painting (physical-pixel layout).
    pub fn layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        wrap: WrapMode,
    ) -> TextLayout {
        let scaled = self.scaled_style(style);
        self.fonts
            .layout_text(text, &scaled, self.p(max_width.max(1.0)), wrap)
    }

    /// Measure a paragraph without painting. The returned size is in **dp**.
    pub fn measure(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        wrap: WrapMode,
    ) -> Size {
        let layout = self.layout(text, style, max_width, wrap);
        let size = layout.measure();
        Size::new(size.width / self.s(), size.height / self.s())
    }

    /// Lay out and draw a paragraph at `(x, y)` dp, returning its dp size.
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
        let scaled = self.scaled_style(style);
        let layout = self
            .fonts
            .layout_text(text, &scaled, self.p(max_width.max(1.0)), wrap);
        let size = layout.measure();
        layout.draw(self.fonts, self.canvas, self.p(x), self.p(y), color, None);
        Size::new(size.width / self.s(), size.height / self.s())
    }

    /// Fill a solid rectangle (dp rect).
    pub fn fill(&mut self, rect: Rect, color: Color) {
        self.canvas
            .fill_rect(self.p_rect(rect), &Paint::solid(color));
    }

    /// Fill a rounded rectangle (dp rect, dp radius).
    pub fn fill_round(&mut self, rect: Rect, radius: f32, color: Color) {
        self.canvas
            .fill_round_rect(self.p_rect(rect), self.p(radius), &Paint::solid(color));
    }

    /// Stroke a rounded rectangle (dp rect, dp radius, dp width).
    pub fn stroke_round(&mut self, rect: Rect, radius: f32, color: Color, width: f32) {
        self.canvas.stroke_round_rect(
            self.p_rect(rect),
            self.p(radius),
            self.p(width),
            &Paint::solid(color),
        );
    }

    /// Draw a catalog icon centered inside `rect` (dp rect).
    pub fn icon(&mut self, icon: Icon, rect: Rect, color: Color) {
        let stroke = self.p(self.prefs.icon_stroke_width_dp);
        ui_core::draw_icon(self.canvas, icon, self.p_rect(rect), color, stroke);
    }

    /// Full-width horizontal hairline at dp `y`.
    pub fn hairline_h(&mut self, y: f32, color: Color) {
        let rect = make_rect(self.bounds.x, y, self.bounds.right(), y + 1.0);
        self.fill(rect, color);
    }

    /// Push a clip rectangle (dp).
    pub fn push_clip(&mut self, rect: Rect) {
        self.canvas.push_clip(self.p_rect(rect));
    }

    /// Pop the current clip rectangle.
    pub fn pop_clip(&mut self) {
        self.canvas.pop_clip();
    }

    /// Fill a circle at a dp center with dp radius.
    pub fn fill_circle(&mut self, center: Point, radius: f32, color: Color) {
        self.canvas
            .fill_circle(self.p_point(center), self.p(radius), &Paint::solid(color));
    }

    /// Spacing token at the given index (0..=7), in dp.
    pub fn spacing(&self, index: usize) -> f32 {
        self.theme.dims.spacing(index)
    }

    /// Viewport top bar height, in dp.
    pub fn top_bar_height(&self) -> f32 {
        self.theme.dims.top_bar
    }

    /// Touch target minimum side, in dp.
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
    /// Logical surface size in dp.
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

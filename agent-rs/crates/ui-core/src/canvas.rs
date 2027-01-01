//! Tiny-Skia backed canvas: the single rasterization target for every self-drawn
//! widget. Wraps a premultiplied RGBA [`Pixmap`], provides a small painter
//! API matching the ViaCore primitives, and exposes the raw pixel buffer so the
//! Android shell can blit it into an `android.graphics.Bitmap`.

use crate::geometry::{Point, Rect, Size};
use std::path::Path;
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, IntSize, LineCap, LineJoin, LinearGradient, Mask,
    Paint as SkPaint, Pixmap, Shader, SpreadMode, Stroke, Transform,
};

// ---------------------------------------------------------------------------
// Paint
// ---------------------------------------------------------------------------

/// A solid color or a two-stop linear gradient.
#[derive(Clone, Debug)]
pub enum PaintKind {
    /// Uniform solid color.
    Solid(crate::geometry::Color),
    /// Linear gradient from `start` to `end`.
    LinearGradient {
        start: Point,
        end: Point,
        stops: Vec<(f32, crate::geometry::Color)>,
    },
}

/// Painting parameters: color/shader, anti-aliasing and blend mode.
#[derive(Clone, Debug)]
pub struct Paint {
    pub kind: PaintKind,
    pub anti_alias: bool,
}

impl Paint {
    /// A solid color paint with anti-aliasing enabled.
    pub fn solid(color: crate::geometry::Color) -> Self {
        Paint {
            kind: PaintKind::Solid(color),
            anti_alias: true,
        }
    }

    /// A linear gradient paint.
    pub fn linear_gradient(
        start: Point,
        end: Point,
        stops: impl IntoIterator<Item = (f32, crate::geometry::Color)>,
    ) -> Self {
        Paint {
            kind: PaintKind::LinearGradient {
                start,
                end,
                stops: stops.into_iter().collect(),
            },
            anti_alias: true,
        }
    }

    fn to_skia(&self) -> SkPaint<'_> {
        let shader = match &self.kind {
            PaintKind::Solid(c) => Shader::SolidColor(c.to_skia()),
            PaintKind::LinearGradient { start, end, stops } => {
                let gradient_stops: Vec<GradientStop> = stops
                    .iter()
                    .map(|(pos, color)| GradientStop::new(*pos, color.to_skia()))
                    .collect();
                let s = tiny_skia::Point::from_xy(start.x, start.y);
                let e = tiny_skia::Point::from_xy(end.x, end.y);
                match LinearGradient::new(
                    s,
                    e,
                    gradient_stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    Some(shader) => shader,
                    None => Shader::SolidColor(
                        stops
                            .last()
                            .map(|(_, c)| c.to_skia())
                            .unwrap_or(tiny_skia::Color::BLACK),
                    ),
                }
            }
        };
        SkPaint {
            shader,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            anti_alias: self.anti_alias,
            force_hq_pipeline: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Canvas
// ---------------------------------------------------------------------------

/// A raster drawing surface.
pub struct Canvas {
    pixmap: Pixmap,
    clip_stack: Vec<Rect>,
}

impl Canvas {
    /// Create a new transparent canvas of the given size. Returns [`None`] when
    /// the dimensions are zero or too large.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        Pixmap::new(width, height).map(|pixmap| Canvas {
            pixmap,
            clip_stack: Vec::new(),
        })
    }

    /// Reallocate to a new size (existing pixels are discarded).
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        match Pixmap::new(width, height) {
            Some(pixmap) => {
                self.pixmap = pixmap;
                self.clip_stack.clear();
                true
            }
            None => false,
        }
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// Size in pixels.
    pub fn size(&self) -> Size {
        Size::new(self.width() as f32, self.height() as f32)
    }

    /// Byte stride: always `width * 4` (one RGBA pixel = 4 bytes).
    pub fn stride(&self) -> usize {
        self.width() as usize * 4
    }

    /// Fill the whole canvas with a color.
    pub fn clear(&mut self, color: crate::geometry::Color) {
        self.pixmap.fill(color.to_skia());
    }

    /// Current effective clip (intersection of the clip stack with the bounds).
    fn current_clip(&self) -> Option<Rect> {
        let bounds = Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32);
        let mut clip = bounds;
        for c in &self.clip_stack {
            clip = clip.intersection(*c)?;
        }
        Some(clip)
    }

    /// Current clip as an alpha coverage mask (255 inside the clip rect, 0 outside).
    fn clip_mask(&self) -> Option<Mask> {
        let clip = self.current_clip()?;
        let w = self.width();
        let h = self.height();
        let mut data = vec![0u8; w as usize * h as usize];
        for y in 0..h {
            for x in 0..w {
                if clip.contains_point(Point::new(x as f32 + 0.5, y as f32 + 0.5)) {
                    data[y as usize * w as usize + x as usize] = 255;
                }
            }
        }
        let size = IntSize::from_wh(w, h)?;
        Mask::from_vec(data, size)
    }

    /// Fill a plain rectangle.
    pub fn fill_rect(&mut self, rect: Rect, paint: &Paint) {
        let Some(rect) = rect.to_skia() else { return };
        let Some(mask) = self.clip_mask() else { return };
        let sk = paint.to_skia();
        self.pixmap
            .as_mut()
            .fill_rect(rect, &sk, Transform::identity(), Some(&mask));
    }

    /// Fill a rounded rectangle.
    pub fn fill_round_rect(&mut self, rect: Rect, radius: f32, paint: &Paint) {
        let path = round_rect_path(rect, radius);
        self.fill_path(&path, paint);
    }

    /// Stroke a rounded rectangle.
    pub fn stroke_round_rect(&mut self, rect: Rect, radius: f32, stroke_width: f32, paint: &Paint) {
        let path = round_rect_path(rect, radius);
        self.stroke_path(&path, stroke_width, paint, LineCap::Round, LineJoin::Round);
    }

    /// Fill a circle.
    pub fn fill_circle(&mut self, center: Point, radius: f32, paint: &Paint) {
        if let Some(path) = tiny_skia::PathBuilder::from_circle(center.x, center.y, radius) {
            self.fill_path(&path, paint);
        }
    }

    /// Stroke a circle.
    pub fn stroke_circle(&mut self, center: Point, radius: f32, stroke_width: f32, paint: &Paint) {
        if let Some(path) = tiny_skia::PathBuilder::from_circle(center.x, center.y, radius) {
            self.stroke_path(&path, stroke_width, paint, LineCap::Round, LineJoin::Round);
        }
    }

    /// Stroke a straight line with round caps.
    pub fn stroke_line(&mut self, a: Point, b: Point, width: f32, paint: &Paint) {
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(a.x, a.y);
        pb.line_to(b.x, b.y);
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, width, paint, LineCap::Round, LineJoin::Round);
        }
    }

    /// Fill a path.
    pub fn fill_path(&mut self, path: &tiny_skia::Path, paint: &Paint) {
        let Some(mask) = self.clip_mask() else { return };
        let sk = paint.to_skia();
        self.pixmap.as_mut().fill_path(
            path,
            &sk,
            FillRule::Winding,
            Transform::identity(),
            Some(&mask),
        );
    }

    /// Stroke a path.
    pub fn stroke_path(
        &mut self,
        path: &tiny_skia::Path,
        stroke_width: f32,
        paint: &Paint,
        cap: LineCap,
        join: LineJoin,
    ) {
        let stroke = Stroke {
            width: stroke_width,
            miter_limit: 4.0,
            line_cap: cap,
            line_join: join,
            dash: None,
        };
        let Some(mask) = self.clip_mask() else { return };
        let sk = paint.to_skia();
        self.pixmap
            .as_mut()
            .stroke_path(path, &sk, &stroke, Transform::identity(), Some(&mask));
    }

    /// Push a clip rectangle; subsequent draws are clipped to it (intersected
    /// with the parent clip).
    pub fn push_clip(&mut self, rect: Rect) {
        self.clip_stack.push(rect);
    }

    /// Pop the last pushed clip.
    pub fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    /// Blit an RGBA8 (non-premultiplied) source image into `dst`, scaling it to
    /// fit the destination rectangle. `quality` is forwarded to the rasterizer.
    pub fn draw_image_rgba(
        &mut self,
        rgba: &[u8],
        src_w: u32,
        src_h: u32,
        dst: Rect,
        quality: FilterQuality,
    ) -> bool {
        let src_len = (src_w as usize) * (src_h as usize) * 4;
        if rgba.len() < src_len || src_w == 0 || src_h == 0 {
            return false;
        }
        // Premultiply into an owned buffer for the source pixmap.
        let mut data = Vec::with_capacity(src_len);
        for chunk in rgba[..src_len].chunks(4) {
            let a = chunk[3] as f32 / 255.0;
            let r = (chunk[0] as f32 * a + 0.5) as u8;
            let g = (chunk[1] as f32 * a + 0.5) as u8;
            let b = (chunk[2] as f32 * a + 0.5) as u8;
            data.extend_from_slice(&[r, g, b, chunk[3]]);
        }
        let Some(size) = tiny_skia::IntSize::from_wh(src_w, src_h) else {
            return false;
        };
        let Some(src) = Pixmap::from_vec(data, size) else {
            return false;
        };
        let sx = dst.width / src_w as f32;
        let sy = dst.height / src_h as f32;
        let transform = Transform::from_row(sx, 0.0, 0.0, sy, dst.x, dst.y);
        let paint = tiny_skia::PixmapPaint {
            opacity: 1.0,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality,
        };
        self.pixmap
            .as_mut()
            .draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
        true
    }

    /// Encode the current pixels as PNG.
    pub fn encode_png(&self) -> Result<Vec<u8>, png::EncodingError> {
        self.pixmap.encode_png()
    }

    /// Save the current pixels as a PNG file.
    pub fn save_png<P: AsRef<Path>>(&self, path: P) -> Result<(), png::EncodingError> {
        self.pixmap.save_png(path)
    }

    /// Raw premultiplied RGBA pixels, row-major.
    ///
    /// The Android shell copies this slice into a locked `Bitmap`; use
    /// [`Self::stride`] for the row pitch.
    pub fn pixels(&self) -> &[u8] {
        self.pixmap.data()
    }

    /// Mutable raw pixels.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        self.pixmap.data_mut()
    }
}

// ---------------------------------------------------------------------------
// Shared path helpers
// ---------------------------------------------------------------------------

/// Build a rounded-rectangle path. Radius is clamped to half the smallest side.
pub fn round_rect_path(rect: Rect, radius: f32) -> tiny_skia::Path {
    let r = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
    let mut pb = tiny_skia::PathBuilder::new();
    if r <= f32::EPSILON {
        return tiny_skia::PathBuilder::from_rect(rect.into());
    }
    let k = 0.5523 * r;
    let x = rect.x;
    let y = rect.y;
    let w = rect.width;
    let h = rect.height;

    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
        .unwrap_or_else(|| tiny_skia::PathBuilder::from_rect(rect.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel_at(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let idx = (y as usize * canvas.width() as usize + x as usize) * 4;
        let p = &canvas.pixels()[idx..idx + 4];
        [p[0], p[1], p[2], p[3]]
    }

    #[test]
    fn canvas_smoke_solid_and_bounds() {
        let mut canvas = Canvas::new(32, 32).unwrap();
        assert_eq!(canvas.width(), 32);
        assert_eq!(canvas.stride(), 32 * 4);
        canvas.clear(crate::geometry::Color::WHITE);
        let paint = Paint::solid(crate::geometry::Color::from_rgba8(14, 124, 102, 255));
        canvas.fill_rect(Rect::new(0.0, 0.0, 16.0, 16.0), &paint);
        assert_eq!(pixel_at(&canvas, 8, 8), [14, 124, 102, 255]);
        // Outside the filled rect stays white.
        assert_eq!(pixel_at(&canvas, 24, 24), [255, 255, 255, 255]);
    }

    #[test]
    fn round_rect_corner_is_transparent() {
        let mut canvas = Canvas::new(24, 24).unwrap();
        canvas.clear(crate::geometry::Color::WHITE);
        let paint = Paint::solid(crate::geometry::Color::from_rgba8(14, 124, 102, 255));
        canvas.fill_round_rect(Rect::new(2.0, 2.0, 20.0, 20.0), 6.0, &paint);
        // Center is covered by the fill; the outer corner keeps the white
        // background (the rounded arc did not paint it).
        assert_eq!(pixel_at(&canvas, 12, 12), [14, 124, 102, 255]);
        assert!(pixel_at(&canvas, 2, 2)[0] > 128);
    }

    #[test]
    fn pixels_are_valid_bytes() {
        let mut canvas = Canvas::new(16, 16).unwrap();
        canvas.clear(crate::geometry::Color::BLACK);
        let paint = Paint::solid(crate::geometry::Color::from_rgba8(14, 124, 102, 128));
        canvas.fill_round_rect(Rect::new(0.0, 0.0, 16.0, 16.0), 6.0, &paint);
        assert_eq!(canvas.pixels().len(), 16 * 16 * 4);
    }

    #[test]
    fn push_pop_clip_clips_drawing() {
        let mut canvas = Canvas::new(20, 20).unwrap();
        canvas.clear(crate::geometry::Color::WHITE);
        canvas.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0));
        let paint = Paint::solid(crate::geometry::Color::BLACK);
        canvas.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), &paint);
        canvas.pop_clip();
        // Inside the clip is black, outside is untouched white.
        assert_eq!(pixel_at(&canvas, 5, 5), [0, 0, 0, 255]);
        assert_eq!(pixel_at(&canvas, 15, 15), [255, 255, 255, 255]);
    }
}

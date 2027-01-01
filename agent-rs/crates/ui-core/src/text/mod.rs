//! Text shaping, layout, hit-testing and glyph rasterization on top of
//! `cosmic-text` + `swash`, isolated behind a small pure-Rust API.
//!
//! * [`FontStore`](crate::text::FontStore) owns the font database and the glyph
//!   rasterization cache. It scans system font directories automatically and
//!   tolerates an empty font database (layout degrades to zero-width, never
//!   panics).
//! * [`TextLayout`](crate::text::TextLayout) is an immutable laid-out paragraph:
//!   measurement, hit-testing, cursor / selection rectangles and drawing.
//! * [`EmojiFallback`](crate::text::EmojiFallback) lets the shell plug a
//!   native static-layout bitmap renderer for color emoji that the pure-Rust
//!   stack cannot shape well (spec §10.5).

pub mod markdown;

use crate::canvas::Canvas;
use crate::geometry::{Color, Rect, Size};
use cosmic_text::{Attrs, Buffer, Cursor, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use std::path::Path;

/// Which wrapping strategy to apply when text exceeds the available width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WrapMode {
    /// Wrap at word boundaries (default for paragraphs).
    Word,
    /// Never wrap; the line overflows horizontally.
    None,
}

/// Font / size / weight attributes for a laid-out paragraph.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    /// Font size in pixels.
    pub font_size: f32,
    /// Absolute line height in pixels. Use 0 to fall back to `font_size * 1.5`.
    pub line_height: f32,
    /// Optional weight (400 normal, 500 medium, 700 bold).
    pub weight: Option<u16>,
    /// Use the monospace font family.
    pub mono: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font_size: 14.0,
            line_height: 0.0,
            weight: None,
            mono: false,
        }
    }
}

/// Plug-in for rendering color emoji that the pure-Rust shaping stack cannot
/// handle. Receives the emoji character, the destination rect and the canvas.
pub trait EmojiFallback: Send + Sync {
    /// Render one emoji glyph into the given rect.
    fn draw_emoji(&self, ch: char, canvas: &mut Canvas, rect: Rect, color: Color);
}

/// Owns the system font database and the glyph raster cache. Construct once at
/// startup and share it between all text layouts.
pub struct FontStore {
    system: FontSystem,
    swash: SwashCache,
    face_count: usize,
}

impl Default for FontStore {
    fn default() -> Self {
        Self::new()
    }
}

impl FontStore {
    /// Construct a font store, scanning the standard system font directories.
    ///
    /// On Android this covers `/system/fonts`; on desktop Linux the usual
    /// `/usr/share/fonts` and `/usr/local/share/fonts`. An empty font database
    /// is valid: text layout still runs, glyphs simply have zero coverage.
    pub fn new() -> Self {
        let system = FontSystem::new();
        let face_count = system.db().len();
        if face_count == 0 {
            tracing::warn!("no system fonts found; text layout will degrade to zero-width");
        }
        FontStore {
            system,
            swash: SwashCache::new(),
            face_count,
        }
    }

    /// Load an additional font file (regular or monospace override). Returns
    /// `true` when the file was accepted.
    pub fn add_font_file<P: AsRef<Path>>(&mut self, path: P) -> bool {
        let path_ref = path.as_ref();
        match self.system.db_mut().load_font_file(path_ref) {
            Ok(()) => {
                self.face_count = self.system.db().len();
                true
            }
            Err(e) => {
                tracing::warn!("failed to load font {path_ref:?}: {e}");
                false
            }
        }
    }

    /// Number of font faces available in the database.
    pub fn face_count(&self) -> usize {
        self.face_count
    }

    /// True when at least one font face is registered.
    pub fn has_fonts(&self) -> bool {
        self.face_count > 0
    }

    pub(crate) fn system_mut(&mut self) -> &mut FontSystem {
        &mut self.system
    }

    /// Borrow both the font system and the glyph cache at once (disjoint fields).
    pub(crate) fn split(&mut self) -> (&mut FontSystem, &mut SwashCache) {
        (&mut self.system, &mut self.swash)
    }
}

impl std::fmt::Debug for FontStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontStore")
            .field("face_count", &self.face_count)
            .finish()
    }
}

/// A laid-out paragraph. Construct via [`FontStore::layout_text`].
#[derive(Debug)]
pub struct TextLayout {
    buffer: Buffer,
    text: String,
    max_width: f32,
    size: Size,
    /// Byte offset where each buffer line begins in the whole text.
    line_starts: Vec<usize>,
}

impl FontStore {
    /// Layout `text` with the given style, constrained to `max_width`.
    pub fn layout_text(
        &mut self,
        text: &str,
        style: &TextStyle,
        max_width: f32,
        wrap: WrapMode,
    ) -> TextLayout {
        let line_height = if style.line_height > 0.0 {
            style.line_height
        } else {
            style.font_size * 1.5
        };
        let metrics = Metrics::new(style.font_size, line_height);
        let mut attrs = Attrs::new().metrics(metrics);
        attrs = if style.mono {
            attrs.family(cosmic_text::Family::Monospace)
        } else {
            attrs.family(cosmic_text::Family::SansSerif)
        };
        if let Some(weight) = style.weight {
            attrs = attrs.weight(cosmic_text::Weight(weight));
        }

        let mut buffer = Buffer::new_empty(metrics);
        buffer.set_size(self.system_mut(), Some(max_width), None);
        buffer.set_wrap(
            self.system_mut(),
            match wrap {
                WrapMode::Word => Wrap::Word,
                WrapMode::None => Wrap::None,
            },
        );
        buffer.set_text(self.system_mut(), text, attrs, Shaping::Advanced);

        let mut line_starts = Vec::new();
        let mut offset = 0usize;
        for line in text.split('\n') {
            line_starts.push(offset);
            offset += line.len() + 1; // account for the '\n'
        }
        if line_starts.is_empty() {
            line_starts.push(0);
        }

        let (w, h) = buffer.size();
        let size = if text.is_empty() {
            Size::ZERO
        } else {
            Size::new(
                w.unwrap_or(0.0),
                h.unwrap_or(line_height * line_starts.len() as f32),
            )
        };

        TextLayout {
            buffer,
            text: text.to_string(),
            max_width,
            size,
            line_starts,
        }
    }
}

impl TextLayout {
    /// The laid-out text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Measured size in pixels.
    pub fn measure(&self) -> Size {
        self.size
    }

    /// Preferred maximum width used during layout.
    pub fn max_width(&self) -> f32 {
        self.max_width
    }

    /// Convert a whole-text byte index to a cosmic-text cursor.
    fn whole_to_cursor(&self, mut index: usize) -> Cursor {
        index = index.min(self.text.len());
        let mut line = 0usize;
        for (i, &start) in self.line_starts.iter().enumerate() {
            if index >= start {
                line = i;
            } else {
                break;
            }
        }
        let line_start = self.line_starts.get(line).copied().unwrap_or(0);
        let mut line_index = index.saturating_sub(line_start);
        // Clamp the line index to the actual line length.
        let line_end = self
            .line_starts
            .get(line + 1)
            .map(|s| s - 1)
            .unwrap_or(self.text.len());
        let line_text = &self.text[line_start..line_end.min(self.text.len())];
        line_index = line_index.min(line_text.len());
        Cursor::new(line, line_index)
    }

    /// Convert a cosmic-text cursor to a whole-text byte index.
    fn cursor_to_whole(&self, cursor: Cursor) -> usize {
        let line_start = self.line_starts.get(cursor.line).copied().unwrap_or(0);
        line_start + cursor.index
    }

    /// Hit-test a point in laid-out coordinates. Returns the byte index of the
    /// character cluster boundary nearest to the point.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<usize> {
        if self.text.is_empty() {
            return None;
        }
        let cursor = self.buffer.hit(x, y)?;
        Some(self.cursor_to_whole(cursor))
    }

    /// Rectangle for the caret at the given whole-text byte index.
    pub fn cursor_rect(&self, index: usize) -> Rect {
        let cursor = self.whole_to_cursor(index);
        let caret_x = self
            .buffer
            .layout_runs()
            .find(|run| run.line_i == cursor.line)
            .and_then(|run| {
                run.glyphs
                    .iter()
                    .find(|g| cursor.index >= g.start && cursor.index <= g.end)
                    .map(|g| g.x)
            })
            .unwrap_or(0.0);
        let (line_top, line_height) = self
            .buffer
            .layout_runs()
            .find(|run| run.line_i == cursor.line)
            .map(|run| (run.line_top, run.line_height))
            .unwrap_or((0.0, self.size.height));
        Rect::new(caret_x, line_top, 2.0, line_height.max(1.0))
    }

    /// Selection rectangles covering the whole-text byte range `[start, end)`.
    pub fn selection_rects(&self, start: usize, end: usize) -> Vec<Rect> {
        let start_c = self.whole_to_cursor(start.min(end));
        let end_c = self.whole_to_cursor(start.max(end));
        let mut rects = Vec::new();
        for run in self.buffer.layout_runs() {
            if let Some((x, w)) = run.highlight(start_c, end_c) {
                rects.push(Rect::new(x, run.line_top, w.max(1.0), run.line_height));
            }
        }
        rects
    }

    /// Draw the laid-out text at `(x, y)` in the given color.
    pub fn draw(
        &self,
        store: &mut FontStore,
        canvas: &mut Canvas,
        x: f32,
        y: f32,
        color: Color,
        emoji: Option<&dyn EmojiFallback>,
    ) {
        if self.text.is_empty() {
            return;
        }
        let (system, swash) = store.split();
        for run in self.buffer.layout_runs() {
            for glyph in run.glyphs.iter() {
                let ch = self.text[self.line_starts.get(run.line_i).unwrap_or(&0) + glyph.start
                    ..self.line_starts.get(run.line_i).unwrap_or(&0) + glyph.end]
                    .chars()
                    .next();
                if let (Some(ch), Some(fallback)) = (ch, emoji) {
                    if is_emoji_char(ch) {
                        let glyph_rect =
                            Rect::new(x + glyph.x, y + run.line_top, glyph.w, run.line_height);
                        fallback.draw_emoji(ch, canvas, glyph_rect, color);
                        continue;
                    }
                }
                let physical = glyph.physical((0.0, 0.0), 1.0);
                let Some(image) = swash.get_image(system, physical.cache_key).clone() else {
                    continue;
                };
                let left = physical.x + image.placement.left;
                let top = physical.y + image.placement.top;
                blit_glyph(canvas, &image, x + left as f32, y + top as f32, color);
            }
        }
    }
}

/// Blend a swash glyph image (alpha mask or color bitmap) onto the canvas.
fn blit_glyph(
    canvas: &mut Canvas,
    image: &cosmic_text::SwashImage,
    ox: f32,
    oy: f32,
    color: Color,
) {
    let w = image.placement.width as i32;
    let h = image.placement.height as i32;
    if w == 0 || h == 0 {
        return;
    }
    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    let data = canvas.pixels_mut();
    let src_is_color = matches!(image.content, cosmic_text::SwashContent::Color);
    let mut i = 0;
    for dy in 0..h {
        for dx in 0..w {
            let px = ox as i32 + dx;
            let py = oy as i32 + dy;
            if px < 0 || py < 0 || px >= cw || py >= ch {
                i += if src_is_color { 4 } else { 1 };
                continue;
            }
            let (sr, sg, sb, sa) = if src_is_color {
                let a = image.data[i + 3];
                (image.data[i], image.data[i + 1], image.data[i + 2], a)
            } else {
                let a = image.data[i];
                (
                    (color.r * 255.0) as u8,
                    (color.g * 255.0) as u8,
                    (color.b * 255.0) as u8,
                    a,
                )
            };
            i += if src_is_color { 4 } else { 1 };
            if sa == 0 {
                continue;
            }
            let alpha = sa as f32 / 255.0;
            let idx = (py as usize) * (cw as usize) * 4 + (px as usize) * 4;
            let dst_r = data[idx];
            let dst_g = data[idx + 1];
            let dst_b = data[idx + 2];
            let sa_p = (sa as f32 * alpha) as u8;
            data[idx] = (sr as f32 * alpha + dst_r as f32 * (1.0 - alpha)) as u8;
            data[idx + 1] = (sg as f32 * alpha + dst_g as f32 * (1.0 - alpha)) as u8;
            data[idx + 2] = (sb as f32 * alpha + dst_b as f32 * (1.0 - alpha)) as u8;
            data[idx + 3] = sa_p.saturating_add((data[idx + 3] as f32 * (1.0 - alpha)) as u8);
        }
    }
}

/// Heuristic emoji / pictographic detection for the fallback hook.
pub fn is_emoji_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(u,
        0x1F600..=0x1F64F | // emoticons
        0x1F300..=0x1F5FF | // misc symbols & pictographs
        0x1F680..=0x1F6FF | // transport
        0x1F900..=0x1F9FF | // supplemental symbols
        0x1FA70..=0x1FAFF | // extended pictographs
        0x2600..=0x26FF |   // misc symbols
        0x2700..=0x27BF |   // dingbats
        0x1F1E6..=0x1F1F9   // regional indicators
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_measures_and_hit_tests() {
        let mut store = FontStore::new();
        let text = "hello 世界";
        let layout = store.layout_text(text, &TextStyle::default(), 200.0, WrapMode::Word);
        assert!(layout.measure().width > 0.0 || !store.has_fonts());
        assert!(layout.measure().height > 0.0);
        if store.has_fonts() {
            let hit = layout.hit_test(5.0, 5.0).unwrap();
            assert!(hit <= text.len());
            let rect = layout.cursor_rect(hit);
            assert!(rect.width > 0.0);
            let sel = layout.selection_rects(0, text.len());
            assert!(!sel.is_empty());
        }
    }

    #[test]
    fn empty_text_is_valid() {
        let mut store = FontStore::new();
        let layout = store.layout_text("", &TextStyle::default(), 200.0, WrapMode::Word);
        assert_eq!(layout.measure().height, 0.0);
        assert!(layout.hit_test(0.0, 0.0).is_none());
    }

    #[test]
    fn multi_line_line_starts() {
        let mut store = FontStore::new();
        let layout = store.layout_text("ab\ncde", &TextStyle::default(), 200.0, WrapMode::None);
        assert_eq!(layout.line_starts, vec![0, 3]);
        // Index 4 sits on line 1.
        let cursor = layout.whole_to_cursor(4);
        assert_eq!(cursor.line, 1);
        assert_eq!(cursor.index, 1);
    }

    #[test]
    fn emoji_detection_heuristic() {
        assert!(is_emoji_char('✅'));
        assert!(is_emoji_char('😀'));
        assert!(!is_emoji_char('A'));
        assert!(!is_emoji_char('世'));
    }
}

//! Pure value geometry types: [`Color`], [`Point`], [`Size`], [`Rect`].
//!
//! All coordinates are in logical dp units (f32), as defined by the ViaCore
//! design tokens. No allocation, no platform dependency.

use std::fmt;

/// A color with 8-bit channel semantics kept as f32 in the range `0.0..=1.0`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const WHITE: Color = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    pub const BLACK: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    pub const TRANSPARENT: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    /// Construct from channels already in `0.0..=1.0`.
    pub const fn from_rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Color { r, g, b, a }
    }

    /// Construct from 8-bit channels `0..=255`.
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Color {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    /// Return a copy with the given alpha (keeps RGB channels).
    pub fn with_alpha(self, a: f32) -> Self {
        Color {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }

    /// Premultiplied representation used by the underlying rasterizer.
    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(
            (self.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        )
    }

    /// Parse a color literal. Accepted forms:
    ///
    /// * `#RGB`, `#RRGGBB`, `#RRGGBBAA`
    /// * `rgba(r, g, b, a)` — RGB in `0..=255`, alpha in `0.0..=1.0`
    /// * `rgb(r, g, b)`
    pub fn parse(input: &str) -> Result<Color, ColorParseError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(ColorParseError::Empty);
        }
        if let Some(hex) = s.strip_prefix('#') {
            return Self::parse_hex(hex);
        }
        if let Some(rest) = s.strip_prefix("rgba(") {
            let inner = rest.strip_suffix(')').ok_or(ColorParseError::Malformed)?;
            let mut parts = inner.split(',').map(|p| p.trim());
            let r = parts.next().ok_or(ColorParseError::Malformed)?;
            let g = parts.next().ok_or(ColorParseError::Malformed)?;
            let b = parts.next().ok_or(ColorParseError::Malformed)?;
            let a = parts.next().unwrap_or("1.0").trim();
            let r: f32 = r.parse().map_err(|_| ColorParseError::Malformed)?;
            let g: f32 = g.parse().map_err(|_| ColorParseError::Malformed)?;
            let b: f32 = b.parse().map_err(|_| ColorParseError::Malformed)?;
            let a: f32 = a.parse().map_err(|_| ColorParseError::Malformed)?;
            return Ok(Color::from_rgba8(
                r as u8,
                g as u8,
                b as u8,
                (a * 255.0) as u8,
            ));
        }
        if let Some(rest) = s.strip_prefix("rgb(") {
            let inner = rest.strip_suffix(')').ok_or(ColorParseError::Malformed)?;
            let mut parts = inner.split(',').map(|p| p.trim());
            let r = parts.next().ok_or(ColorParseError::Malformed)?;
            let g = parts.next().ok_or(ColorParseError::Malformed)?;
            let b = parts.next().ok_or(ColorParseError::Malformed)?;
            let r: u8 = r.parse().map_err(|_| ColorParseError::Malformed)?;
            let g: u8 = g.parse().map_err(|_| ColorParseError::Malformed)?;
            let b: u8 = b.parse().map_err(|_| ColorParseError::Malformed)?;
            return Ok(Color::from_rgba8(r, g, b, 255));
        }
        Err(ColorParseError::Malformed)
    }

    fn parse_hex(hex: &str) -> Result<Color, ColorParseError> {
        let hex = hex.trim();
        let bytes = hex.as_bytes();
        let val = |i: usize| -> Result<u8, ColorParseError> {
            u8::from_str_radix(&[bytes[i] as char].iter().collect::<String>(), 16)
                .map_err(|_| ColorParseError::Malformed)
        };
        match bytes.len() {
            3 => {
                let r = val(0)? * 16 + val(0)?;
                let g = val(1)? * 16 + val(1)?;
                let b = val(2)? * 16 + val(2)?;
                Ok(Color::from_rgba8(r, g, b, 255))
            }
            6 => {
                let pair = |hi: usize, lo: usize| -> Result<u8, ColorParseError> {
                    let hi = val(hi)?;
                    let lo = val(lo)?;
                    Ok(hi * 16 + lo)
                };
                Ok(Color::from_rgba8(
                    pair(0, 1)?,
                    pair(2, 3)?,
                    pair(4, 5)?,
                    255,
                ))
            }
            8 => {
                let pair = |hi: usize, lo: usize| -> Result<u8, ColorParseError> {
                    let hi = val(hi)?;
                    let lo = val(lo)?;
                    Ok(hi * 16 + lo)
                };
                Ok(Color::from_rgba8(
                    pair(0, 1)?,
                    pair(2, 3)?,
                    pair(4, 5)?,
                    pair(6, 7)?,
                ))
            }
            _ => Err(ColorParseError::Malformed),
        }
    }
}

/// Failure returned when a color literal cannot be parsed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorParseError {
    Empty,
    Malformed,
}

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ColorParseError::Empty => write!(f, "empty color literal"),
            ColorParseError::Malformed => write!(f, "malformed color literal"),
        }
    }
}

impl std::error::Error for ColorParseError {}

/// A 2D point in logical dp units.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };

    pub fn new(x: f32, y: f32) -> Self {
        Point { x, y }
    }

    pub fn distance(self, other: Point) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// A 2D size in logical dp units.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Size = Size {
        width: 0.0,
        height: 0.0,
    };

    pub fn new(width: f32, height: f32) -> Self {
        Size { width, height }
    }
}

/// An axis-aligned rectangle in logical dp units.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_origin(size: Size) -> Self {
        Rect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center(self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn size(self) -> Size {
        Size::new(self.width, self.height)
    }

    /// True when width and height are both finite and non-negative.
    pub fn is_valid(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width >= 0.0 && self.height >= 0.0
    }

    pub fn contains_point(self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    /// Intersect two rectangles. Returns [`None`] when they do not overlap.
    pub fn intersection(self, other: Rect) -> Option<Rect> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right > x && bottom > y {
            Some(Rect {
                x,
                y,
                width: right - x,
                height: bottom - y,
            })
        } else {
            None
        }
    }

    /// Move the origin by the given offset.
    pub fn translate(self, dx: f32, dy: f32) -> Rect {
        Rect {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    /// Expand the rectangle by the given margin on every side.
    pub fn inset(self, inset: f32) -> Rect {
        Rect {
            x: self.x - inset,
            y: self.y - inset,
            width: self.width + inset * 2.0,
            height: self.height + inset * 2.0,
        }
    }

    /// Convert to the rasterizer's non-zero rectangle.
    pub fn to_skia(self) -> Option<tiny_skia::Rect> {
        tiny_skia::Rect::from_xywh(self.x, self.y, self.width, self.height)
    }
}

impl From<Rect> for tiny_skia::Rect {
    fn from(r: Rect) -> Self {
        tiny_skia::Rect::from_xywh(r.x, r.y, r.width, r.height)
            .unwrap_or_else(|| tiny_skia::Rect::from_xywh(0.0, 0.0, 0.0, 0.0).unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_rgba() {
        assert_eq!(
            Color::parse("#0E7C66").unwrap(),
            Color::from_rgba8(14, 124, 102, 255)
        );
        assert_eq!(Color::parse("#FFF").unwrap(), Color::WHITE);
        assert_eq!(
            Color::parse("rgba(0,0,0,0.28)").unwrap(),
            Color::from_rgba8(0, 0, 0, (0.28 * 255.0) as u8)
        );
        assert!(Color::parse("not a color").is_err());
    }

    #[test]
    fn rect_intersection() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        let i = a.intersection(b).unwrap();
        assert_eq!(i, Rect::new(5.0, 5.0, 5.0, 5.0));
        let c = Rect::new(20.0, 20.0, 1.0, 1.0);
        assert!(a.intersection(c).is_none());
    }
}

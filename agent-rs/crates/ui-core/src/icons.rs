//! Self-drawn vector icon set (spec §10.4).
//!
//! Every icon is hand-built as a 24×24dp stroke path with round caps and round
//! joins; no emoji, no system glyph. [`draw_icon`] scales the 24-grid path to
//! the target rectangle, and [`icon_path_bounds`] lets tests assert that a
//! path exists and stays inside the 24 grid.

use crate::canvas::{Canvas, Paint};
use crate::geometry::{Color, Rect};
use tiny_skia::{Path, PathBuilder, Transform};

/// The built-in icon catalog.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Icon {
    NavGrid,
    Back,
    Forward,
    Close,
    More,
    Plus,
    ChevronDown,
    ChevronUp,
    Menu,
    PageAgent,
    PageTerm,
    PageFiles,
    PageBrowser,
    Send,
    Stop,
    Search,
    Copy,
    Cut,
    Edit,
    Trash,
    Download,
    Upload,
    Star,
    Share,
    Refresh,
    Settings,
    Tool,
    Folder,
    Code,
    Archive,
    Apk,
    Image,
    Doc,
    Database,
    Terminal,
    Link,
    RootShield,
    ShizukuKey,
    CheckCircle,
    XCircle,
    AlertTriangle,
    ThinkingWave,
}

impl Icon {
    /// All catalog variants, for enumeration / tests.
    pub const ALL: &[Icon] = &[
        Icon::NavGrid,
        Icon::Back,
        Icon::Forward,
        Icon::Close,
        Icon::More,
        Icon::Plus,
        Icon::ChevronDown,
        Icon::ChevronUp,
        Icon::Menu,
        Icon::PageAgent,
        Icon::PageTerm,
        Icon::PageFiles,
        Icon::PageBrowser,
        Icon::Send,
        Icon::Stop,
        Icon::Search,
        Icon::Copy,
        Icon::Cut,
        Icon::Edit,
        Icon::Trash,
        Icon::Download,
        Icon::Upload,
        Icon::Star,
        Icon::Share,
        Icon::Refresh,
        Icon::Settings,
        Icon::Tool,
        Icon::Folder,
        Icon::Code,
        Icon::Archive,
        Icon::Apk,
        Icon::Image,
        Icon::Doc,
        Icon::Database,
        Icon::Terminal,
        Icon::Link,
        Icon::RootShield,
        Icon::ShizukuKey,
        Icon::CheckCircle,
        Icon::XCircle,
        Icon::AlertTriangle,
        Icon::ThinkingWave,
    ];

    /// Human-readable stable key (used by the page layer for state/state).
    pub fn as_key(self) -> &'static str {
        match self {
            Icon::NavGrid => "nav_grid",
            Icon::Back => "back",
            Icon::Forward => "forward",
            Icon::Close => "close",
            Icon::More => "more",
            Icon::Plus => "plus",
            Icon::ChevronDown => "chevron_down",
            Icon::ChevronUp => "chevron_up",
            Icon::Menu => "menu",
            Icon::PageAgent => "page_agent",
            Icon::PageTerm => "page_term",
            Icon::PageFiles => "page_files",
            Icon::PageBrowser => "page_browser",
            Icon::Send => "send",
            Icon::Stop => "stop",
            Icon::Search => "search",
            Icon::Copy => "copy",
            Icon::Cut => "cut",
            Icon::Edit => "edit",
            Icon::Trash => "trash",
            Icon::Download => "download",
            Icon::Upload => "upload",
            Icon::Star => "star",
            Icon::Share => "share",
            Icon::Refresh => "refresh",
            Icon::Settings => "settings",
            Icon::Tool => "tool",
            Icon::Folder => "folder",
            Icon::Code => "code",
            Icon::Archive => "archive",
            Icon::Apk => "apk",
            Icon::Image => "image",
            Icon::Doc => "doc",
            Icon::Database => "database",
            Icon::Terminal => "terminal",
            Icon::Link => "link",
            Icon::RootShield => "root_shield",
            Icon::ShizukuKey => "shizuku_key",
            Icon::CheckCircle => "check_circle",
            Icon::XCircle => "x_circle",
            Icon::AlertTriangle => "alert_triangle",
            Icon::ThinkingWave => "thinking_wave",
        }
    }
}

/// Build the 24×24 stroke path for an icon.
pub fn build_path(icon: Icon) -> Path {
    let mut pb = PathBuilder::new();
    match icon {
        Icon::NavGrid => {
            for (x, y) in [(5.0, 5.0), (14.0, 5.0), (5.0, 14.0), (14.0, 14.0)] {
                let r = PathBuilder::from_rect(Rect::new(x, y, 5.0, 5.0).into());
                pb = append_path(pb, r);
            }
        }
        Icon::Back => {
            line(&mut pb, 15.0, 5.0, 8.0, 12.0);
        }
        Icon::Forward => {
            line(&mut pb, 9.0, 5.0, 16.0, 12.0);
        }
        Icon::Close => {
            line(&mut pb, 7.0, 7.0, 17.0, 17.0);
            line(&mut pb, 17.0, 7.0, 7.0, 17.0);
        }
        Icon::More => {
            for x in [7.0, 12.0, 17.0] {
                if let Some(c) = PathBuilder::from_circle(x, 12.0, 1.6) {
                    pb = append_path(pb, c);
                }
            }
        }
        Icon::Plus => {
            line(&mut pb, 12.0, 5.0, 12.0, 19.0);
            line(&mut pb, 5.0, 12.0, 19.0, 12.0);
        }
        Icon::ChevronDown => {
            line(&mut pb, 6.0, 9.0, 12.0, 15.0);
            line(&mut pb, 12.0, 15.0, 18.0, 9.0);
        }
        Icon::ChevronUp => {
            line(&mut pb, 6.0, 15.0, 12.0, 9.0);
            line(&mut pb, 12.0, 9.0, 18.0, 15.0);
        }
        Icon::Menu => {
            line(&mut pb, 5.0, 7.0, 19.0, 7.0);
            line(&mut pb, 5.0, 12.0, 19.0, 12.0);
            line(&mut pb, 5.0, 17.0, 19.0, 17.0);
        }
        Icon::PageAgent => {
            for (x, y) in [(12.0, 4.0), (20.0, 12.0), (12.0, 20.0), (4.0, 12.0)] {
                line(&mut pb, 12.0, 12.0, x, y);
            }
            if let Some(c) = PathBuilder::from_circle(12.0, 12.0, 1.6) {
                pb = append_path(pb, c);
            }
        }
        Icon::PageTerm => {
            rect(&mut pb, 4.0, 5.0, 16.0, 14.0);
            line(&mut pb, 7.0, 9.0, 10.0, 12.0);
            line(&mut pb, 7.0, 15.0, 10.0, 12.0);
            line(&mut pb, 11.0, 15.0, 16.0, 15.0);
        }
        Icon::PageFiles => {
            rect(&mut pb, 3.0, 8.0, 13.0, 10.0);
            rect(&mut pb, 8.0, 5.0, 13.0, 10.0);
        }
        Icon::PageBrowser => {
            if let Some(c) = PathBuilder::from_circle(12.0, 12.0, 8.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 4.0, 12.0, 20.0, 12.0);
            line(&mut pb, 12.0, 4.0, 12.0, 20.0);
            line(&mut pb, 12.0, 8.0, 14.0, 12.0);
            line(&mut pb, 14.0, 12.0, 12.0, 16.0);
            line(&mut pb, 12.0, 16.0, 10.0, 12.0);
            line(&mut pb, 10.0, 12.0, 12.0, 8.0);
        }
        Icon::Send => {
            pb.move_to(4.0, 12.0);
            pb.line_to(20.0, 4.0);
            pb.line_to(14.0, 20.0);
            pb.line_to(12.0, 14.0);
            pb.close();
        }
        Icon::Stop => {
            let r = PathBuilder::from_rect(Rect::new(8.0, 8.0, 8.0, 8.0).into());
            pb = append_path(pb, r);
        }
        Icon::Search => {
            if let Some(c) = PathBuilder::from_circle(11.0, 11.0, 6.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 15.5, 15.5, 19.0, 19.0);
        }
        Icon::Copy => {
            rect(&mut pb, 8.0, 8.0, 10.0, 12.0);
            rect(&mut pb, 4.0, 4.0, 10.0, 12.0);
        }
        Icon::Cut => {
            if let Some(c) = PathBuilder::from_circle(6.0, 6.0, 2.0) {
                pb = append_path(pb, c);
            }
            if let Some(c) = PathBuilder::from_circle(6.0, 18.0, 2.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 8.0, 8.0, 18.0, 18.0);
            line(&mut pb, 8.0, 16.0, 18.0, 6.0);
        }
        Icon::Edit => {
            pb.move_to(15.0, 4.0);
            pb.line_to(20.0, 9.0);
            pb.line_to(8.0, 21.0);
            pb.line_to(4.0, 21.0);
            pb.line_to(4.0, 17.0);
            pb.close();
            line(&mut pb, 13.0, 6.0, 17.0, 10.0);
        }
        Icon::Trash => {
            line(&mut pb, 5.0, 7.0, 19.0, 7.0);
            line(&mut pb, 7.0, 7.0, 7.0, 20.0);
            line(&mut pb, 17.0, 7.0, 17.0, 20.0);
            line(&mut pb, 7.0, 20.0, 17.0, 20.0);
            line(&mut pb, 9.0, 4.0, 15.0, 4.0);
        }
        Icon::Download => {
            line(&mut pb, 12.0, 4.0, 12.0, 15.0);
            line(&mut pb, 7.0, 10.0, 12.0, 15.0);
            line(&mut pb, 12.0, 15.0, 17.0, 10.0);
            line(&mut pb, 5.0, 19.0, 19.0, 19.0);
        }
        Icon::Upload => {
            line(&mut pb, 12.0, 20.0, 12.0, 9.0);
            line(&mut pb, 7.0, 14.0, 12.0, 9.0);
            line(&mut pb, 12.0, 9.0, 17.0, 14.0);
            line(&mut pb, 5.0, 5.0, 19.0, 5.0);
        }
        Icon::Star => {
            let pts = [
                (12.0, 4.0),
                (14.2, 10.0),
                (20.0, 10.0),
                (15.4, 14.3),
                (17.0, 20.0),
                (12.0, 17.0),
                (7.0, 20.0),
                (8.6, 14.3),
                (4.0, 10.0),
                (9.8, 10.0),
            ];
            pb.move_to(pts[0].0, pts[0].1);
            for (x, y) in pts.iter().skip(1) {
                pb.line_to(*x, *y);
            }
            pb.close();
        }
        Icon::Share => {
            rect(&mut pb, 3.0, 9.0, 6.0, 6.0);
            line(&mut pb, 13.0, 12.0, 21.0, 12.0);
            line(&mut pb, 17.0, 8.0, 21.0, 12.0);
            line(&mut pb, 21.0, 12.0, 17.0, 16.0);
        }
        Icon::Refresh => {
            // Approximate circular arc plus arrow head near the top.
            pb.move_to(17.5, 12.0);
            pb.cubic_to(17.5, 15.6, 14.8, 18.0, 12.0, 18.0);
            pb.cubic_to(9.2, 18.0, 6.5, 15.6, 6.5, 12.0);
            pb.cubic_to(6.5, 8.4, 9.2, 6.0, 12.0, 6.0);
            line(&mut pb, 15.0, 4.0, 12.0, 6.0);
            line(&mut pb, 15.0, 4.0, 18.0, 7.0);
        }
        Icon::Settings => {
            line(&mut pb, 5.0, 12.0, 19.0, 12.0);
            line(&mut pb, 12.0, 5.0, 12.0, 19.0);
            if let Some(c) = PathBuilder::from_circle(9.0, 12.0, 2.0) {
                pb = append_path(pb, c);
            }
            if let Some(c) = PathBuilder::from_circle(15.0, 12.0, 2.0) {
                pb = append_path(pb, c);
            }
        }
        Icon::Tool => {
            if let Some(c) = PathBuilder::from_circle(15.0, 9.0, 4.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 12.0, 12.0, 5.0, 19.0);
        }
        Icon::Folder => {
            pb.move_to(3.0, 6.0);
            pb.line_to(9.0, 6.0);
            pb.line_to(11.0, 9.0);
            pb.line_to(21.0, 9.0);
            pb.line_to(21.0, 19.0);
            pb.line_to(3.0, 19.0);
            pb.close();
        }
        Icon::Code => {
            line(&mut pb, 8.0, 7.0, 4.0, 12.0);
            line(&mut pb, 4.0, 12.0, 8.0, 17.0);
            line(&mut pb, 16.0, 7.0, 20.0, 12.0);
            line(&mut pb, 20.0, 12.0, 16.0, 17.0);
        }
        Icon::Archive => {
            rect(&mut pb, 3.0, 7.0, 18.0, 13.0);
            line(&mut pb, 3.0, 10.0, 21.0, 10.0);
            rect(&mut pb, 9.0, 4.0, 6.0, 6.0);
        }
        Icon::Apk => {
            rect(&mut pb, 6.0, 8.0, 12.0, 10.0);
            line(&mut pb, 9.0, 8.0, 7.0, 5.0);
            line(&mut pb, 15.0, 8.0, 17.0, 5.0);
            if let Some(c) = PathBuilder::from_circle(9.5, 12.0, 1.2) {
                pb = append_path(pb, c);
            }
            if let Some(c) = PathBuilder::from_circle(14.5, 12.0, 1.2) {
                pb = append_path(pb, c);
            }
        }
        Icon::Image => {
            rect(&mut pb, 4.0, 5.0, 16.0, 14.0);
            pb.move_to(5.0, 17.0);
            pb.line_to(10.0, 11.0);
            pb.line_to(14.0, 15.0);
            pb.line_to(19.0, 9.0);
            if let Some(c) = PathBuilder::from_circle(8.0, 9.0, 1.5) {
                pb = append_path(pb, c);
            }
        }
        Icon::Doc => {
            rect(&mut pb, 5.0, 3.0, 14.0, 18.0);
            line(&mut pb, 8.0, 8.0, 16.0, 8.0);
            line(&mut pb, 8.0, 12.0, 16.0, 12.0);
            line(&mut pb, 8.0, 16.0, 13.0, 16.0);
        }
        Icon::Database => {
            if let Some(o) = PathBuilder::from_oval(Rect::new(4.0, 4.0, 16.0, 5.0).into()) {
                pb = append_path(pb, o);
            }
            line(&mut pb, 4.0, 6.5, 4.0, 17.0);
            line(&mut pb, 20.0, 6.5, 20.0, 17.0);
            pb.move_to(4.0, 12.0);
            pb.cubic_to(4.0, 13.4, 7.6, 14.5, 12.0, 14.5);
            pb.cubic_to(16.4, 14.5, 20.0, 13.4, 20.0, 12.0);
            pb.move_to(4.0, 17.0);
            pb.cubic_to(4.0, 18.4, 7.6, 19.5, 12.0, 19.5);
            pb.cubic_to(16.4, 19.5, 20.0, 18.4, 20.0, 17.0);
        }
        Icon::Terminal => {
            rect(&mut pb, 4.0, 5.0, 16.0, 14.0);
            line(&mut pb, 7.0, 9.0, 10.0, 12.0);
            line(&mut pb, 7.0, 15.0, 10.0, 12.0);
            line(&mut pb, 11.0, 15.0, 16.0, 15.0);
        }
        Icon::Link => {
            rect(&mut pb, 9.0, 6.0, 7.0, 7.0);
            rect(&mut pb, 8.0, 11.0, 7.0, 7.0);
            line(&mut pb, 11.0, 9.0, 13.0, 12.0);
        }
        Icon::RootShield => {
            pb.move_to(12.0, 3.0);
            pb.line_to(19.0, 6.0);
            pb.line_to(19.0, 12.0);
            pb.line_to(12.0, 21.0);
            pb.line_to(5.0, 12.0);
            pb.line_to(5.0, 6.0);
            pb.close();
            line(&mut pb, 8.5, 12.0, 11.0, 14.5);
            line(&mut pb, 11.0, 14.5, 15.5, 9.0);
        }
        Icon::ShizukuKey => {
            if let Some(c) = PathBuilder::from_circle(8.0, 12.0, 4.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 12.0, 12.0, 20.0, 12.0);
            line(&mut pb, 17.0, 12.0, 17.0, 15.0);
            line(&mut pb, 19.0, 12.0, 19.0, 14.0);
        }
        Icon::CheckCircle => {
            if let Some(c) = PathBuilder::from_circle(12.0, 12.0, 9.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 8.0, 12.0, 11.0, 15.0);
            line(&mut pb, 11.0, 15.0, 16.0, 9.0);
        }
        Icon::XCircle => {
            if let Some(c) = PathBuilder::from_circle(12.0, 12.0, 9.0) {
                pb = append_path(pb, c);
            }
            line(&mut pb, 8.0, 8.0, 16.0, 16.0);
            line(&mut pb, 16.0, 8.0, 8.0, 16.0);
        }
        Icon::AlertTriangle => {
            pb.move_to(12.0, 4.0);
            pb.line_to(21.0, 18.0);
            pb.line_to(3.0, 18.0);
            pb.close();
            line(&mut pb, 12.0, 9.0, 12.0, 14.0);
            if let Some(c) = PathBuilder::from_circle(12.0, 16.5, 1.0) {
                pb = append_path(pb, c);
            }
        }
        Icon::ThinkingWave => {
            for i in 0..3 {
                let x = 6.0 + i as f32 * 6.0;
                pb.move_to(x, 12.0);
                pb.quad_to(x + 1.5, 9.0, x + 3.0, 12.0);
                pb.quad_to(x + 1.5, 15.0, x, 12.0);
            }
        }
    }
    pb.finish().unwrap_or_else(|| {
        let zero = tiny_skia::Rect::from_xywh(0.0, 0.0, 0.0, 0.0).unwrap();
        PathBuilder::from_rect(zero)
    })
}

fn line(pb: &mut PathBuilder, x1: f32, y1: f32, x2: f32, y2: f32) {
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
}

fn rect(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32) {
    let r = PathBuilder::from_rect(Rect::new(x, y, w, h).into());
    *pb = append_path(std::mem::take(pb), r);
}

fn append_path(mut pb: PathBuilder, other: Path) -> PathBuilder {
    // Re-emit the other path's segments into the current builder.
    for seg in other.segments() {
        match seg {
            tiny_skia::PathSegment::MoveTo(p) => pb.move_to(p.x, p.y),
            tiny_skia::PathSegment::LineTo(p) => pb.line_to(p.x, p.y),
            tiny_skia::PathSegment::QuadTo(ctrl, end) => pb.quad_to(ctrl.x, ctrl.y, end.x, end.y),
            tiny_skia::PathSegment::CubicTo(c1, c2, end) => {
                pb.cubic_to(c1.x, c1.y, c2.x, c2.y, end.x, end.y)
            }
            tiny_skia::PathSegment::Close => pb.close(),
        }
    }
    pb
}

/// Draw an icon centered in `rect` with the given color and stroke width.
pub fn draw_icon(canvas: &mut Canvas, icon: Icon, rect: Rect, color: Color, stroke_width: f32) {
    let sx = rect.width / 24.0;
    let sy = rect.height / 24.0;
    let path = build_path(icon)
        .transform(Transform::from_row(sx, 0.0, 0.0, sy, rect.x, rect.y))
        .unwrap_or_else(|| build_path(icon));
    let paint = Paint::solid(color);
    canvas.stroke_path(
        &path,
        stroke_width,
        &paint,
        tiny_skia::LineCap::Round,
        tiny_skia::LineJoin::Round,
    );
}

/// Bounds of the 24-grid path, asserted non-empty and inside the grid.
pub fn icon_path_bounds(icon: Icon) -> Option<Rect> {
    let path = build_path(icon);
    if path.is_empty() {
        return None;
    }
    let b = path.bounds();
    Some(Rect::new(b.x(), b.y(), b.width(), b.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_non_empty_path_inside_grid() {
        for icon in Icon::ALL {
            let bounds = icon_path_bounds(*icon).expect("icon has an empty path");
            assert!(bounds.width > 0.0, "{} width zero", icon.as_key());
            assert!(bounds.height > 0.0, "{} height zero", icon.as_key());
            assert!(bounds.x >= -0.01, "{} outside left", icon.as_key());
            assert!(bounds.y >= -0.01, "{} outside top", icon.as_key());
            assert!(bounds.right() <= 24.01, "{} outside right", icon.as_key());
            assert!(bounds.bottom() <= 24.01, "{} outside bottom", icon.as_key());
        }
    }

    #[test]
    fn draw_icon_smoke() {
        let mut canvas = Canvas::new(48, 48).unwrap();
        canvas.clear(crate::geometry::Color::WHITE);
        for icon in Icon::ALL {
            draw_icon(
                &mut canvas,
                *icon,
                Rect::new(12.0, 12.0, 24.0, 24.0),
                crate::geometry::Color::BLACK,
                1.75,
            );
        }
        assert!(canvas.pixels().len() == 48 * 48 * 4);
    }

    #[test]
    fn keys_are_unique() {
        let mut keys: Vec<&str> = Icon::ALL.iter().map(|i| i.as_key()).collect();
        keys.sort();
        let before = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), before);
    }
}

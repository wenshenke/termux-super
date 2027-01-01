//! ViaCore design tokens (design spec §10.3): exact light/dark color values,
//! 4dp spacing grid, radii, stroke widths, heights, type sizes, motion
//! durations and the shared cubic-bezier easing.
//!
//! A [`Theme`] is derived from a [`ThemeMode`], the system dark preference and
//! the persisted [`crate::prefs::UiPrefs`].

use crate::geometry::Color;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Theme mode
// ---------------------------------------------------------------------------

/// How the light/dark appearance is chosen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    /// Follow the system setting.
    #[default]
    System,
    /// Force light appearance.
    Light,
    /// Force dark appearance.
    Dark,
}

impl ThemeMode {
    /// Resolve the concrete effective mode given the system dark preference.
    pub fn resolve_is_dark(self, system_is_dark: bool) -> bool {
        match self {
            ThemeMode::System => system_is_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }
}

// ---------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------

/// All color tokens for one concrete (resolved) appearance.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ColorTokens {
    pub bg: Color,
    pub surface: Color,
    pub surface_subtle: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_tertiary: Color,
    pub hairline: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub danger: Color,
    pub warning: Color,
    pub success: Color,
    pub diff_add_bg: Color,
    pub diff_del_bg: Color,
    pub scrim: Color,
}

impl ColorTokens {
    /// Light scheme, values exactly as in §10.3.
    pub fn light() -> Self {
        ColorTokens {
            bg: Color::from_rgba8(0xF6, 0xF6, 0xF4, 255),
            surface: Color::from_rgba8(0xFF, 0xFF, 0xFF, 255),
            surface_subtle: Color::from_rgba8(0xEF, 0xEF, 0xF0, 255),
            text_primary: Color::from_rgba8(0x17, 0x19, 0x1C, 255),
            text_secondary: Color::from_rgba8(0x6D, 0x72, 0x78, 255),
            text_tertiary: Color::from_rgba8(0xA0, 0xA5, 0xAB, 255),
            hairline: Color::from_rgba8(0xE3, 0xE4, 0xE6, 255),
            accent: Color::from_rgba8(0x0E, 0x7C, 0x66, 255),
            accent_soft: Color::from_rgba8(0xE4, 0xF3, 0xEE, 255),
            danger: Color::from_rgba8(0xC8, 0x40, 0x3A, 255),
            warning: Color::from_rgba8(0xB0, 0x7A, 0x1E, 255),
            success: Color::from_rgba8(0x2B, 0x8A, 0x57, 255),
            diff_add_bg: Color::from_rgba8(0xE8, 0xF5, 0xEE, 255),
            diff_del_bg: Color::from_rgba8(0xFB, 0xEC, 0xEB, 255),
            scrim: Color::from_rgba8(0, 0, 0, (0.28 * 255.0) as u8),
        }
    }

    /// Dark scheme, values exactly as in §10.3.
    pub fn dark() -> Self {
        ColorTokens {
            bg: Color::from_rgba8(0x0A, 0x0B, 0x0C, 255),
            surface: Color::from_rgba8(0x12, 0x14, 0x17, 255),
            surface_subtle: Color::from_rgba8(0x18, 0x1B, 0x1F, 255),
            text_primary: Color::from_rgba8(0xE9, 0xEB, 0xEE, 255),
            text_secondary: Color::from_rgba8(0x87, 0x8E, 0x98, 255),
            text_tertiary: Color::from_rgba8(0x5D, 0x64, 0x6E, 255),
            hairline: Color::from_rgba8(0x24, 0x28, 0x2E, 255),
            accent: Color::from_rgba8(0x3C, 0xCF, 0x9E, 255),
            accent_soft: Color::from_rgba8(0x14, 0x33, 0x2A, 255),
            danger: Color::from_rgba8(0xE5, 0x6B, 0x64, 255),
            warning: Color::from_rgba8(0xE0, 0xA8, 0x4B, 255),
            success: Color::from_rgba8(0x4C, 0xC3, 0x8A, 255),
            diff_add_bg: Color::from_rgba8(0x13, 0x2C, 0x21, 255),
            diff_del_bg: Color::from_rgba8(0x33, 0x1B, 0x1B, 255),
            scrim: Color::from_rgba8(0, 0, 0, (0.55 * 255.0) as u8),
        }
    }
}

/// A low-saturation accent preset. The accent color differs slightly between
/// light and dark appearances; the default is the ViaCore teal.
#[derive(Clone, PartialEq, Debug)]
pub struct AccentPreset {
    pub key: &'static str,
    pub light: &'static str,
    pub dark: &'static str,
}

/// The six built-in low-saturation accent palettes (§11.4).
pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        key: "teal",
        light: "#0E7C66",
        dark: "#3CCF9E",
    },
    AccentPreset {
        key: "blue",
        light: "#2563A6",
        dark: "#5AA2E6",
    },
    AccentPreset {
        key: "violet",
        light: "#6C59C7",
        dark: "#A99BE8",
    },
    AccentPreset {
        key: "orange",
        light: "#B4631E",
        dark: "#E89A5A",
    },
    AccentPreset {
        key: "red",
        light: "#C04A42",
        dark: "#E57972",
    },
    AccentPreset {
        key: "green",
        light: "#2B8A57",
        dark: "#4CC38A",
    },
];

// ---------------------------------------------------------------------------
// Dimensions
// ---------------------------------------------------------------------------

/// Spacing and size tokens (4dp grid, radii, stroke widths, standard heights).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Dimensions {
    /// 4dp grid: 4 / 8 / 12 / 16 / 20 / 24 / 32 / 40.
    pub spacing: [f32; 8],
    /// Small radius 6dp (inline tags, inline code).
    pub radius_small: f32,
    /// Medium radius 10dp (message blocks, cards).
    pub radius_medium: f32,
    /// Large radius 16dp (input capsules, large sheets).
    pub radius_large: f32,
    /// Hairline separator 0.75dp.
    pub stroke_hairline: f32,
    /// Control border 1dp.
    pub stroke_control: f32,
    /// Icon main stroke 1.75dp.
    pub stroke_icon: f32,
    /// Focus / accent underline 2dp.
    pub stroke_accent: f32,
    /// Top bar height 46dp.
    pub top_bar: f32,
    /// Bottom tool bar height 44dp.
    pub bottom_bar: f32,
    /// Single-line input minimum height 44dp.
    pub input_min_height: f32,
    /// Compact list row minimum 56dp.
    pub row_min: f32,
    /// Compact list row maximum 64dp.
    pub row_max: f32,
    /// Minimum touch target 40×40dp.
    pub touch_target: f32,
}

impl Default for Dimensions {
    fn default() -> Self {
        Dimensions {
            spacing: [4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0, 40.0],
            radius_small: 6.0,
            radius_medium: 10.0,
            radius_large: 16.0,
            stroke_hairline: 0.75,
            stroke_control: 1.0,
            stroke_icon: 1.75,
            stroke_accent: 2.0,
            top_bar: 46.0,
            bottom_bar: 44.0,
            input_min_height: 44.0,
            row_min: 56.0,
            row_max: 64.0,
            touch_target: 40.0,
        }
    }
}

impl Dimensions {
    /// Grid spacing by index 0..=7 (4, 8, 12, 16, 20, 24, 32, 40).
    pub fn spacing(&self, index: usize) -> f32 {
        self.spacing[index.min(self.spacing.len() - 1)]
    }
}

// ---------------------------------------------------------------------------
// Typography
// ---------------------------------------------------------------------------

/// Type scale tokens (§10.3).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Typography {
    /// Body 14sp.
    pub body: f32,
    /// Title / session name 15sp (Medium weight).
    pub title: f32,
    /// Auxiliary meta 12sp.
    pub aux: f32,
    /// Tiny label 11sp.
    pub tiny: f32,
    /// Code / terminal / path 13sp monospace.
    pub code: f32,
    /// Line height multiplier 1.5.
    pub line_height: f32,
    /// Global font scale lower bound 0.85.
    pub font_scale_min: f32,
    /// Global font scale upper bound 1.3.
    pub font_scale_max: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Typography {
            body: 14.0,
            title: 15.0,
            aux: 12.0,
            tiny: 11.0,
            code: 13.0,
            line_height: 1.5,
            font_scale_min: 0.85,
            font_scale_max: 1.3,
        }
    }
}

// ---------------------------------------------------------------------------
// Motion
// ---------------------------------------------------------------------------

/// Motion durations (milliseconds) and the shared easing (§10.3).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Motion {
    /// Press feedback 100ms.
    pub press_ms: f32,
    /// Expand / collapse 180ms.
    pub expand_ms: f32,
    /// Expand / collapse long variant 200ms.
    pub expand_long_ms: f32,
    /// Sheet / popover enter/exit 220ms.
    pub sheet_ms: f32,
    /// Page / four-pane switch 260ms.
    pub page_ms: f32,
    /// Reduced animation preference: animations collapse to near-instant.
    pub reduced: bool,
    /// Per-user animation scale 0.0..=1.0 (0 disables animations).
    pub scale: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            press_ms: 100.0,
            expand_ms: 180.0,
            expand_long_ms: 200.0,
            sheet_ms: 220.0,
            page_ms: 260.0,
            reduced: false,
            scale: 1.0,
        }
    }
}

impl Motion {
    /// Apply the configured scale and reduced-animation preference to a base
    /// duration in milliseconds.
    pub fn effective(&self, base_ms: f32) -> f32 {
        if self.reduced || self.scale <= 0.0 {
            return 0.0;
        }
        base_ms * self.scale.clamp(0.0, 1.0)
    }

    /// Shared easing: cubic-bezier(0.2, 0.0, 0.0, 1.0) (fast-out, steady).
    ///
    /// Implemented by solving the cubic Bézier x(t) = t parameter numerically
    /// (Newton iteration, fallback bisection), then returning y(t). Input and
    /// output are clamped to `0.0..=1.0`.
    pub fn ease(t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let p1 = (0.2, 0.0);
        let p2 = (0.0, 1.0);
        let x = bezier_axis(t, p1.0, p2.0);
        let u = solve_bezier_x(x, p1.0, p2.0);
        bezier_axis(u, p1.1, p2.1)
    }
}

fn bezier_axis(a: f32, p1: f32, p2: f32) -> f32 {
    let one_minus = 1.0 - a;
    3.0 * one_minus * one_minus * a * p1 + 3.0 * one_minus * a * a * p2 + a.powi(3)
}

fn bezier_slope(a: f32, p1: f32, p2: f32) -> f32 {
    let one_minus = 1.0 - a;
    3.0 * (one_minus * one_minus * p1 + 2.0 * one_minus * a * (p2 - p1) + a * a * (1.0 - p2))
}

fn solve_bezier_x(x: f32, p1: f32, p2: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let mut u = x;
    for _ in 0..8 {
        let x_u = bezier_axis(u, p1, p2) - x;
        if x_u.abs() < 1e-4 {
            return u;
        }
        let slope = bezier_slope(u, p1, p2);
        if slope.abs() < 1e-4 {
            break;
        }
        u -= x_u / slope;
        u = u.clamp(0.0, 1.0);
    }
    // Fallback bisection.
    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut u = x;
    for _ in 0..20 {
        u = (lo + hi) / 2.0;
        let x_u = bezier_axis(u, p1, p2);
        if (x_u - x).abs() < 1e-4 {
            return u;
        }
        if x_u < x {
            lo = u;
        } else {
            hi = u;
        }
    }
    u
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

/// The fully resolved visual environment handed to every widget.
#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    /// Effective resolved appearance.
    pub is_dark: bool,
    pub mode: ThemeMode,
    pub colors: ColorTokens,
    pub dims: Dimensions,
    pub typography: Typography,
    pub motion: Motion,
}

impl Theme {
    /// Derive a theme from the persisted preferences and the system preference.
    ///
    /// `system_is_dark` comes from the Android system configuration; on
    /// headless unit tests it can be supplied explicitly.
    pub fn derive(mode: ThemeMode, system_is_dark: bool, prefs: &crate::prefs::UiPrefs) -> Self {
        let is_dark = mode.resolve_is_dark(system_is_dark);
        let mut colors = if is_dark {
            ColorTokens::dark()
        } else {
            ColorTokens::light()
        };

        // User override accent: parse best-effort; fall back to the scheme accent.
        if let Ok(accent) = Color::parse(&prefs.accent_color) {
            colors.accent = accent;
            // Keep accentSoft tied to the accent: reuse the scheme's soft token so
            // the tint stays low-saturation.
        } else if let Some(preset) = ACCENT_PRESETS.iter().find(|p| p.key == prefs.accent_color) {
            let hex = if is_dark { preset.dark } else { preset.light };
            if let Ok(accent) = Color::parse(hex) {
                colors.accent = accent;
            }
        }

        let motion = Motion {
            scale: prefs.animation_scale.clamp(0.0, 1.0),
            reduced: prefs.animation_scale <= 0.0,
            ..Motion::default()
        };

        Theme {
            is_dark,
            mode,
            colors,
            dims: Dimensions::default(),
            typography: Typography::default(),
            motion,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::UiPrefs;

    #[test]
    fn token_values_match_spec() {
        let light = ColorTokens::light();
        assert_eq!(light.bg, Color::parse("#F6F6F4").unwrap());
        assert_eq!(light.surface, Color::parse("#FFFFFF").unwrap());
        assert_eq!(light.accent, Color::parse("#0E7C66").unwrap());
        assert_eq!(light.scrim, Color::parse("rgba(0,0,0,0.28)").unwrap());

        let dark = ColorTokens::dark();
        assert_eq!(dark.bg, Color::parse("#0A0B0C").unwrap());
        assert_eq!(dark.surface, Color::parse("#121417").unwrap());
        assert_eq!(dark.accent, Color::parse("#3CCF9E").unwrap());
        assert_eq!(dark.scrim, Color::parse("rgba(0,0,0,0.55)").unwrap());
    }

    #[test]
    fn theme_mode_resolution() {
        assert!(ThemeMode::Dark.resolve_is_dark(false));
        assert!(!ThemeMode::Light.resolve_is_dark(true));
        assert!(ThemeMode::System.resolve_is_dark(true));
        assert!(!ThemeMode::System.resolve_is_dark(false));
    }

    #[test]
    fn easing_matches_endpoints_and_monotonic() {
        assert!((Motion::ease(0.0) - 0.0).abs() < 1e-3);
        assert!((Motion::ease(1.0) - 1.0).abs() < 1e-3);
        let mut prev = 0.0;
        for i in 1..=20 {
            let t = i as f32 / 20.0;
            let v = Motion::ease(t);
            assert!(v >= prev - 1e-3, "not monotonic at {t}");
            prev = v;
        }
    }

    #[test]
    fn derive_applies_prefs() {
        let prefs = UiPrefs {
            animation_scale: 0.5,
            ..UiPrefs::default()
        };
        let theme = Theme::derive(ThemeMode::System, false, &prefs);
        assert!(!theme.is_dark);
        assert!((theme.motion.effective(200.0) - 100.0).abs() < 1e-3);
        let prefs = UiPrefs {
            animation_scale: 0.0,
            ..prefs
        };
        let theme = Theme::derive(ThemeMode::Dark, true, &prefs);
        assert!(theme.is_dark);
        assert_eq!(theme.motion.effective(200.0), 0.0);
    }
}

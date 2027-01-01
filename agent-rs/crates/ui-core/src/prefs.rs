//! Persisted UI preferences (`ui-prefs.json`, spec §11.4).
//!
//! The file is UI-private: the agent kernel never reads it. Load is
//! fault-tolerant: a corrupt file is backed up to `<name>.bak` and the caller
//! gets the default preferences. Writes are atomic: a temporary file is
//! written first, then `rename` over the destination.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// All tunable appearance / behavior preferences for the self-drawn UI.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct UiPrefs {
    /// `system` / `light` / `dark` appearance.
    pub theme_mode: crate::theme::ThemeMode,
    /// Accent color literal (`#RRGGBB`) or one of the [`crate::theme::ACCENT_PRESETS`](crate::theme::ACCENT_PRESETS) keys.
    pub accent_color: String,
    /// Global font scale, clamped to 0.85..=1.3.
    pub font_scale: f32,
    /// Custom monospace font file path; empty means the built-in / system default.
    pub mono_font_path: String,
    /// Input / search capsule corner radius (dp). Via-style, default 16.
    pub input_corner_radius_dp: f32,
    /// Input and card border stroke width (dp), 0.5..=2.5.
    pub border_stroke_width_dp: f32,
    /// Input background opacity, 0.6..=1.0.
    pub surface_opacity: f32,
    /// Icon main stroke width (dp).
    pub icon_stroke_width_dp: f32,
    /// Whether the Termux extra-keys strip is shown by default.
    pub extra_keys_enabled: bool,
    /// Collapse thinking blocks automatically once the reasoning finishes.
    pub thinking_auto_collapse: bool,
    /// Collapsed bash card line count.
    pub bash_card_collapsed_lines: u32,
    /// Light haptic feedback on presses / pane switches.
    pub haptic_feedback: bool,
    /// Animation time multiplier, 0.0 disables animations.
    pub animation_scale: f32,
    /// File manager defaults to dual-pane on small screens.
    pub default_file_manager_dual_pane: bool,
    /// Keep the screen on while a stream is running.
    pub keep_screen_on_while_streaming: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        UiPrefs {
            theme_mode: crate::theme::ThemeMode::System,
            accent_color: "#0E7C66".to_string(),
            font_scale: 1.0,
            mono_font_path: String::new(),
            input_corner_radius_dp: 16.0,
            border_stroke_width_dp: 1.0,
            surface_opacity: 1.0,
            icon_stroke_width_dp: 1.75,
            extra_keys_enabled: true,
            thinking_auto_collapse: true,
            bash_card_collapsed_lines: 6,
            haptic_feedback: true,
            animation_scale: 1.0,
            default_file_manager_dual_pane: false,
            keep_screen_on_while_streaming: false,
        }
    }
}

impl UiPrefs {
    /// Apply the configured range clamping to every numeric field.
    pub fn sanitize(&mut self) {
        self.font_scale = self.font_scale.clamp(0.85, 1.3);
        self.surface_opacity = self.surface_opacity.clamp(0.6, 1.0);
        self.border_stroke_width_dp = self.border_stroke_width_dp.clamp(0.5, 2.5);
        self.icon_stroke_width_dp = self.icon_stroke_width_dp.clamp(1.0, 2.5);
        self.animation_scale = self.animation_scale.clamp(0.0, 1.0);
        if self.bash_card_collapsed_lines < 1 {
            self.bash_card_collapsed_lines = 6;
        }
    }

    /// Deserialize from JSON, tolerating missing fields (they default) and
    /// applying value clamping. Unknown fields are ignored.
    pub fn from_json(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let mut prefs: UiPrefs = serde_json::from_slice(bytes)?;
        prefs.sanitize();
        Ok(prefs)
    }

    /// Serialize to pretty JSON.
    pub fn to_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec_pretty(self)
    }

    /// Load from `path`. On any read / parse failure the corrupt file is backed
    /// up to `<path>.bak` and the default preferences are returned (unless the
    /// backup itself is readable, in which case the backup is used).
    pub fn load(path: &Path) -> Result<Self, io::Error> {
        match fs::read(path) {
            Ok(bytes) => match Self::from_json(&bytes) {
                Ok(prefs) => Ok(prefs),
                Err(e) => {
                    tracing::warn!("ui-prefs corrupt, backing up and falling back: {e}");
                    Self::backup_corrupt(path)?;
                    Ok(Self::load_backup_or_default(path))
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn load_backup_or_default(path: &Path) -> Self {
        let bak = backup_path(path);
        match fs::read(&bak) {
            Ok(bytes) => Self::from_json(&bytes).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    fn backup_corrupt(path: &Path) -> Result<(), io::Error> {
        let bak = backup_path(path);
        fs::copy(path, bak)?;
        Ok(())
    }

    /// Write atomically: serialize to a `.tmp` sibling, then rename over
    /// `path`. Parent directories are created if missing.
    pub fn save(&self, path: &Path) -> Result<(), io::Error> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                fs::create_dir_all(dir)?;
            }
        }
        let tmp = tmp_path(path);
        let bytes = self
            .to_json()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(&tmp, &bytes)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".bak");
    PathBuf::from(s)
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".tmp");
    PathBuf::from(s)
}

/// Errors surfaced by the preferences store.
#[derive(Error, Debug)]
pub enum UiPrefsError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let p = UiPrefs::default();
        assert_eq!(p.theme_mode, crate::theme::ThemeMode::System);
        assert_eq!(p.accent_color, "#0E7C66");
        assert!((p.font_scale - 1.0).abs() < f32::EPSILON);
        assert_eq!(p.mono_font_path, "");
        assert!((p.input_corner_radius_dp - 16.0).abs() < f32::EPSILON);
        assert!((p.border_stroke_width_dp - 1.0).abs() < f32::EPSILON);
        assert!((p.surface_opacity - 1.0).abs() < f32::EPSILON);
        assert!((p.icon_stroke_width_dp - 1.75).abs() < f32::EPSILON);
        assert!(p.extra_keys_enabled);
        assert!(p.thinking_auto_collapse);
        assert_eq!(p.bash_card_collapsed_lines, 6);
        assert!(p.haptic_feedback);
        assert!((p.animation_scale - 1.0).abs() < f32::EPSILON);
        assert!(!p.default_file_manager_dual_pane);
        assert!(!p.keep_screen_on_while_streaming);
    }

    #[test]
    fn missing_fields_default_and_unknown_ignored() {
        let json = r##"{ "accentColor": "#2563A6", "futureField": 42 }"##;
        let p = UiPrefs::from_json(json.as_bytes()).unwrap();
        assert_eq!(p.accent_color, "#2563A6");
        assert_eq!(
            p,
            UiPrefs {
                accent_color: "#2563A6".to_string(),
                ..UiPrefs::default()
            }
        );
    }

    #[test]
    fn values_are_clamped() {
        let json = r#"{ "fontScale": 5.0, "surfaceOpacity": 0.1, "borderStrokeWidthDp": 9.0, "animationScale": 2.0 }"#;
        let p = UiPrefs::from_json(json.as_bytes()).unwrap();
        assert!((p.font_scale - 1.3).abs() < f32::EPSILON);
        assert!((p.surface_opacity - 0.6).abs() < f32::EPSILON);
        assert!((p.border_stroke_width_dp - 2.5).abs() < f32::EPSILON);
        assert!((p.animation_scale - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn save_load_roundtrip_and_atomic_tmp_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-prefs.json");
        let p = UiPrefs {
            accent_color: "#6C59C7".to_string(),
            bash_card_collapsed_lines: 12,
            ..UiPrefs::default()
        };
        p.save(&path).unwrap();
        let loaded = UiPrefs::load(&path).unwrap();
        assert_eq!(loaded, p);
        assert!(!tmp_path(&path).exists());
    }

    #[test]
    fn corrupt_file_backs_up_and_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-prefs.json");
        fs::write(&path, "{ not valid json ").unwrap();
        let p = UiPrefs::load(&path).unwrap();
        assert_eq!(p, UiPrefs::default());
        assert!(backup_path(&path).exists());
        // The .tmp file must not linger.
        assert!(!tmp_path(&path).exists());
    }
}

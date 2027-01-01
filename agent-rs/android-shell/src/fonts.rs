//! Font discovery and injection into the UI font store.

use std::path::Path;

use ui_pages::UiApp;

const FONT_EXTENSIONS: [&str; 3] = ["ttf", "ttc", "otf"];

/// Scan platform font directories and register every usable font face.
///
/// Returns how many font files were loaded. Missing directories and unreadable
/// files are skipped; the shell never panics on a bare font set.
pub fn inject_fonts(app: &mut UiApp) -> usize {
    let mut loaded = 0;

    #[cfg(target_os = "android")]
    let preferred: Vec<std::path::PathBuf> = [
        "RobotoMono-Regular.ttf",
        "DroidSansMono.ttf",
        "CutiveMono.ttf",
        "NotoSansCJK-Regular.ttc",
        "NotoSansCJKsc-Regular.otf",
        "NotoSansSC-Regular.otf",
        "DroidSansFallbackFull.ttf",
        "NotoColorEmoji.ttf",
    ]
    .iter()
    .map(|name| std::path::PathBuf::from("/system/fonts").join(name))
    .collect();

    #[cfg(not(target_os = "android"))]
    let preferred: Vec<std::path::PathBuf> = Vec::new();

    for path in preferred {
        if path.is_file() && app.fonts_mut().add_font_file(&path) {
            loaded += 1;
        }
    }

    let dirs = font_dirs();
    for dir in dirs {
        if let Ok(read_dir) = std::fs::read_dir(&dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if is_font_file(&path) && app.fonts_mut().add_font_file(&path) {
                    loaded += 1;
                }
            }
        }
    }
    loaded
}

fn font_dirs() -> Vec<std::path::PathBuf> {
    #[cfg(target_os = "android")]
    {
        vec![
            std::path::PathBuf::from("/system/fonts"),
            std::path::PathBuf::from("/product/fonts"),
            std::path::PathBuf::from("/system/fonts/zenui"),
        ]
    }
    #[cfg(not(target_os = "android"))]
    {
        vec![
            std::path::PathBuf::from("/usr/share/fonts"),
            std::path::PathBuf::from("/usr/local/share/fonts"),
        ]
    }
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| FONT_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
        .unwrap_or(false)
}

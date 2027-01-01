//! Installed-application model and split-APK extraction.
//!
//! The Android layer supplies the installed package list and on-disk APK
//! paths; this module owns the data model and the engine-side copy of split
//! APKs.

use std::fs;
use std::path::Path;

use crate::error::{FileEngineError, FileEngineResult};

/// An installed application, as reported by the Android integration layer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstalledAppInfo {
    pub package: String,
    pub version_name: Option<String>,
    pub version_code: Option<u64>,
    /// Full paths to base + split APKs on disk.
    pub apk_paths: Vec<String>,
    /// Whether the package uses split APKs.
    pub split: bool,
}

/// Copy one or more split APKs (base.apk + split_config.*.apk) into a
/// destination directory. Returns the list of copied files.
pub fn copy_apk_splits(paths: &[String], dest: &str) -> FileEngineResult<Vec<String>> {
    if paths.is_empty() {
        return Err(FileEngineError::InvalidArgument(
            "没有可复制的 APK 路径".to_string(),
        ));
    }
    let dest_dir = Path::new(dest);
    fs::create_dir_all(dest_dir).map_err(|e| FileEngineError::from_io_path(e, dest))?;

    let mut copied = Vec::new();
    for path in paths {
        let src = Path::new(path);
        let name = src
            .file_name()
            .ok_or_else(|| FileEngineError::InvalidArgument(format!("非法 APK 路径: {path}")))?;
        let target = dest_dir.join(name);
        fs::copy(src, &target).map_err(|e| FileEngineError::from_io_path(e, path))?;
        copied.push(target.display().to_string());
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_splits() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base.apk");
        let split = dir.path().join("split_config.apk");
        fs::write(&base, b"base").unwrap();
        fs::write(&split, b"split").unwrap();

        let out = dir.path().join("out");
        let copied = copy_apk_splits(
            &[base.display().to_string(), split.display().to_string()],
            out.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(copied.len(), 2);
        assert!(copied[0].ends_with("base.apk"));
    }

    #[test]
    fn empty_paths_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(copy_apk_splits(&[], dir.path().to_str().unwrap()).is_err());
    }
}

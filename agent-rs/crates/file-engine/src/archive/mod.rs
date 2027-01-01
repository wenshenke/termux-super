//! Archive engine: browse archives as virtual folders, read single entries,
//! extract selected entries, and create ZIP / tar.gz.
//!
//! Pure Rust backends: ZIP, 7z, tar, tar.gz. RAR, encrypted/solid/split 7z,
//! tar.bz2 / tar.xz / tar.zst go through an injected [`CliRunner`].

pub mod cli_backend;
pub mod create;
pub mod detect;
pub mod entry;
pub mod sevenz_backend;
pub mod tar_backend;
pub mod zip_backend;

use std::collections::HashSet;
use std::sync::Arc;

use crate::error::{FileEngineError, FileEngineResult};
pub use cli_backend::{CliArchive, CliRunner};
pub use create::{create_tar_gz, create_zip, ArchiveCreateOpts, CompressionLevel};
use detect::detect_format;
use entry::{ArchiveEntry, ArchiveFormat};
use sevenz_backend::SevenZBackend;
use tar_backend::TarBackend;
use zip_backend::ZipBackend;

/// Concrete backend holding the opened archive.
enum Backend {
    Zip(ZipBackend),
    SevenZ(SevenZBackend),
    Tar(TarBackend),
    Cli(CliArchive),
}

/// Opened archive handle.
pub struct ArchiveReader {
    backend: Backend,
    format: ArchiveFormat,
    path: String,
}

impl ArchiveReader {
    /// Open an archive with pure Rust backends only.
    ///
    /// Formats that require a CLI (RAR, encrypted/solid 7z, compressed tar
    /// variants) return [`FileEngineError::Unsupported`]; use
    /// [`Self::open_with_runner`] when a command runner is available.
    pub fn open(path: &str) -> FileEngineResult<Self> {
        Self::open_inner(path, None)
    }

    /// Open an archive, using the CLI runner when the pure Rust path does not
    /// cover the format.
    pub fn open_with_runner(path: &str, runner: Arc<dyn CliRunner>) -> FileEngineResult<Self> {
        Self::open_inner(path, Some(runner))
    }

    fn open_inner(path: &str, runner: Option<Arc<dyn CliRunner>>) -> FileEngineResult<Self> {
        let format = detect_format(path);
        let backend = match format {
            ArchiveFormat::Zip => Backend::Zip(ZipBackend::open(path)?),
            ArchiveFormat::SevenZ => Backend::SevenZ(SevenZBackend::open(path)?),
            ArchiveFormat::Tar | ArchiveFormat::TarGz => {
                Backend::Tar(TarBackend::open(path, format)?)
            }
            ArchiveFormat::Rar
            | ArchiveFormat::TarBz2
            | ArchiveFormat::TarXz
            | ArchiveFormat::TarZst => {
                let Some(runner) = runner else {
                    return Err(FileEngineError::Unsupported(format!(
                        "{} 格式需要外部 CLI 解压",
                        format.label()
                    )));
                };
                Backend::Cli(CliArchive::open(path, format, runner)?)
            }
            ArchiveFormat::Unknown => {
                return Err(FileEngineError::Unsupported(format!(
                    "无法识别的压缩包: {path}"
                )));
            }
        };
        Ok(Self {
            backend,
            format,
            path: path.to_string(),
        })
    }

    /// Detected format.
    pub fn format(&self) -> ArchiveFormat {
        self.format
    }

    /// Original archive path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// All entries in the archive.
    pub async fn entries(&self) -> FileEngineResult<Vec<ArchiveEntry>> {
        match &self.backend {
            Backend::Zip(b) => Ok(b.entries().to_vec()),
            Backend::SevenZ(b) => Ok(b.entries().to_vec()),
            Backend::Tar(b) => Ok(b.entries().to_vec()),
            Backend::Cli(b) => b.entries().await,
        }
    }

    /// Virtual directory listing at `inner_path` (POSIX, trailing `/` optional).
    pub async fn list_dir(&self, inner_path: &str) -> FileEngineResult<Vec<ArchiveEntry>> {
        let entries = self.entries().await?;
        Ok(list_virtual(&entries, inner_path))
    }

    /// Read one inner entry fully into memory.
    pub async fn read_entry(&self, inner_path: &str) -> FileEngineResult<Vec<u8>> {
        match &self.backend {
            Backend::Zip(b) => b.read_entry(inner_path),
            Backend::SevenZ(b) => b.read_entry(inner_path),
            Backend::Tar(b) => b.read_entry(inner_path),
            Backend::Cli(_) => Err(FileEngineError::Unsupported(
                "CLI 压缩包请使用解压选中项，不支持随机读取单文件".to_string(),
            )),
        }
    }

    /// Extract the selected inner entries to `dest`.
    pub async fn extract_entries(&self, paths: &[String], dest: &str) -> FileEngineResult<()> {
        match &self.backend {
            Backend::Zip(b) => b.extract_entries(paths, dest),
            Backend::SevenZ(b) => b.extract_entries(paths, dest),
            Backend::Tar(b) => b.extract_entries(paths, dest),
            Backend::Cli(b) => b.extract_entries(paths, dest).await,
        }
    }
}

/// Compute the virtual children of `inner_path` from a flat entry list,
/// including synthetic intermediate directories.
pub fn list_virtual(entries: &[ArchiveEntry], inner_path: &str) -> Vec<ArchiveEntry> {
    let prefix = inner_path.trim_matches('/');
    let prefix = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}/")
    };

    let mut children: Vec<ArchiveEntry> = Vec::new();
    let mut seen_dirs: std::collections::HashSet<String> = HashSet::new();

    for entry in entries {
        let Some(rest) = entry.path.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        if let Some(slash) = rest.find('/') {
            let dir_name = &rest[..slash];
            let dir_path = format!("{prefix}{dir_name}");
            if seen_dirs.insert(dir_path.clone()) {
                children.push(ArchiveEntry {
                    path: dir_path,
                    is_dir: true,
                    size: 0,
                    compressed_size: None,
                    mtime: None,
                    symlink: None,
                });
            }
        } else if entry.is_dir {
            let dir_path = format!("{prefix}{rest}");
            if seen_dirs.insert(dir_path.clone()) {
                children.push(ArchiveEntry {
                    path: dir_path,
                    is_dir: true,
                    size: 0,
                    compressed_size: None,
                    mtime: None,
                    symlink: None,
                });
            }
        } else {
            children.push(entry.clone());
        }
    }

    children.sort_by(|a, b| a.path.cmp(&b.path));
    children
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_sources(dir: &std::path::Path) -> Vec<String> {
        let a = dir.join("a.txt");
        let b = dir.join("b.bin");
        fs::write(&a, "alpha-content").unwrap();
        fs::write(&b, vec![0u8, 1, 2, 3, 255]).unwrap();
        vec![
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        ]
    }

    #[test]
    fn list_virtual_top_level() {
        let entries = vec![
            ArchiveEntry {
                path: "a/b/c.txt".into(),
                is_dir: false,
                size: 1,
                compressed_size: None,
                mtime: None,
                symlink: None,
            },
            ArchiveEntry {
                path: "a/b".into(),
                is_dir: true,
                size: 0,
                compressed_size: None,
                mtime: None,
                symlink: None,
            },
            ArchiveEntry {
                path: "x.txt".into(),
                is_dir: false,
                size: 2,
                compressed_size: None,
                mtime: None,
                symlink: None,
            },
        ];
        let top = list_virtual(&entries, "");
        let names: Vec<&str> = top.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(names, vec!["a", "x.txt"]);

        let inside = list_virtual(&entries, "a");
        let names: Vec<&str> = inside.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(names, vec!["a/b"]);
    }

    #[tokio::test]
    async fn zip_round_trip_browse_read_extract() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = make_sources(tmp.path());
        let zip_path = tmp.path().join("bundle.zip");
        create_zip(
            &sources,
            zip_path.to_str().unwrap(),
            &ArchiveCreateOpts::default(),
        )
        .unwrap();

        let reader = ArchiveReader::open(zip_path.to_str().unwrap()).unwrap();
        assert_eq!(reader.format(), ArchiveFormat::Zip);
        let entries = reader.entries().await.unwrap();
        assert_eq!(entries.len(), 2);

        let listed = reader.list_dir("").await.unwrap();
        assert_eq!(listed.len(), 2);

        let data = reader.read_entry("a.txt").await.unwrap();
        assert_eq!(String::from_utf8_lossy(&data), "alpha-content");

        let out = tmp.path().join("out");
        reader
            .extract_entries(&["a.txt".to_string()], out.to_str().unwrap())
            .await
            .unwrap();
        assert!(out.join("a.txt").exists());
        assert!(!out.join("b.bin").exists());
    }

    #[tokio::test]
    async fn tar_gz_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = make_sources(tmp.path());
        let tar_path = tmp.path().join("bundle.tar.gz");
        create_tar_gz(
            &sources,
            tar_path.to_str().unwrap(),
            CompressionLevel::Balanced,
        )
        .unwrap();

        let reader = ArchiveReader::open(tar_path.to_str().unwrap()).unwrap();
        assert_eq!(reader.format(), ArchiveFormat::TarGz);
        let entries = reader.entries().await.unwrap();
        assert_eq!(entries.len(), 2);
        let data = reader.read_entry("b.bin").await.unwrap();
        assert_eq!(data, vec![0u8, 1, 2, 3, 255]);
    }

    #[test]
    fn detect_unknown() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("weird.bin");
        fs::write(&f, b"not an archive at all").unwrap();
        assert_eq!(detect_format(f.to_str().unwrap()), ArchiveFormat::Unknown);
    }
}

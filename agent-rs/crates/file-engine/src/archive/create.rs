//! Archive creation: ZIP (pure Rust) and tar.gz (pure Rust).
//!
//! 7z / RAR / split volumes / encrypted solid archives are created through the
//! toolchain CLI on the device; this module implements the pure Rust path.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use flate2::write::GzEncoder;
use flate2::Compression;
use tar::{Builder, Header};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{FileEngineError, FileEngineResult};

/// Compression level selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum CompressionLevel {
    /// Store uncompressed.
    Store,
    /// Fast compression.
    Fast,
    /// Balanced (default).
    #[default]
    Balanced,
    /// Best / maximum compression.
    Best,
}

/// Options shared by archive creation.
#[derive(Debug, Clone, Default)]
pub struct ArchiveCreateOpts {
    pub level: CompressionLevel,
    /// ZIP password (AES-256). `None` means unencrypted.
    pub password: Option<String>,
}

fn zip_method(level: CompressionLevel) -> CompressionMethod {
    match level {
        CompressionLevel::Store => CompressionMethod::Stored,
        _ => CompressionMethod::Deflated,
    }
}

/// Recursively collect (source absolute path, archive-relative name) pairs.
fn collect_files(src: &str) -> FileEngineResult<Vec<(String, String)>> {
    let src_path = Path::new(src);
    let base = src_path
        .canonicalize()
        .unwrap_or_else(|_| src_path.to_path_buf());
    let mut out = Vec::new();
    for entry in WalkDir::new(src_path).follow_links(false) {
        let entry = entry.map_err(|e| FileEngineError::Archive(e.to_string()))?;
        let mut rel = entry
            .path()
            .strip_prefix(&base)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| entry.file_name().to_string_lossy().into_owned());
        if rel.is_empty() {
            rel = entry.file_name().to_string_lossy().into_owned();
        }
        if !entry.file_type().is_dir() {
            out.push((entry.path().to_string_lossy().into_owned(), rel));
        }
    }
    Ok(out)
}

/// Create a ZIP archive containing `srcs` (files or directories) at `dest`.
pub fn create_zip(srcs: &[String], dest: &str, opts: &ArchiveCreateOpts) -> FileEngineResult<()> {
    let dest_path = Path::new(dest);
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
    }
    let file = File::create(dest_path).map_err(|e| FileEngineError::from_io_path(e, dest))?;
    let mut writer = ZipWriter::new(file);

    let method = zip_method(opts.level);
    let options = SimpleFileOptions::default().compression_method(method);

    for src in srcs {
        let src_path = Path::new(src);
        if !src_path.exists() {
            return Err(FileEngineError::not_found(src));
        }
        if src_path.is_dir() {
            let _ = writer.add_directory(
                src_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                options,
            );
        }
        for (full, rel) in collect_files(src)? {
            let file_bytes =
                fs::read(&full).map_err(|e| FileEngineError::from_io_path(e, &full))?;
            let mut file_options = options;
            if let Some(password) = &opts.password {
                file_options = file_options.with_aes_encryption(zip::AesMode::Aes256, password);
            }
            writer
                .start_file(&rel, file_options)
                .map_err(|e| FileEngineError::Archive(e.to_string()))?;
            writer
                .write_all(&file_bytes)
                .map_err(|e| FileEngineError::Archive(e.to_string()))?;
        }
    }

    writer
        .finish()
        .map_err(|e| FileEngineError::Archive(e.to_string()))?;
    Ok(())
}

/// Create a tar.gz archive containing `srcs` at `dest`.
pub fn create_tar_gz(srcs: &[String], dest: &str, level: CompressionLevel) -> FileEngineResult<()> {
    let dest_path = Path::new(dest);
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
    }
    let file = File::create(dest_path).map_err(|e| FileEngineError::from_io_path(e, dest))?;
    let level = match level {
        CompressionLevel::Store => Compression::none(),
        CompressionLevel::Fast => Compression::fast(),
        CompressionLevel::Balanced => Compression::default(),
        CompressionLevel::Best => Compression::best(),
    };
    let encoder = GzEncoder::new(file, level);
    let mut builder: Builder<GzEncoder<File>> = Builder::new(encoder);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    for src in srcs {
        for (full, rel) in collect_files(src)? {
            let mut input =
                File::open(&full).map_err(|e| FileEngineError::from_io_path(e, &full))?;
            let size = input.metadata().map(|m| m.len()).unwrap_or(0);
            let mut header = Header::new_gnu();
            header.set_size(size);
            header.set_mtime(now);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = fs::metadata(&full) {
                    header.set_mode(meta.permissions().mode());
                }
            }
            builder
                .append_data(&mut header, &rel, &mut input)
                .map_err(|e| FileEngineError::Archive(e.to_string()))?;
        }
    }

    builder
        .finish()
        .map_err(|e| FileEngineError::Archive(e.to_string()))?;
    let encoder = builder
        .into_inner()
        .map_err(|e| FileEngineError::Archive(e.to_string()))?;
    encoder
        .finish()
        .map_err(|e| FileEngineError::Archive(e.to_string()))?;
    Ok(())
}

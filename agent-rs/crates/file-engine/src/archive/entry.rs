//! Shared archive entry metadata.

/// Archive container format, detected from file extension and magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    Rar,
    /// Unknown / unrecognized container.
    Unknown,
}

impl ArchiveFormat {
    /// Human readable label for the UI.
    pub fn label(&self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "ZIP",
            ArchiveFormat::SevenZ => "7z",
            ArchiveFormat::Tar => "tar",
            ArchiveFormat::TarGz => "tar.gz",
            ArchiveFormat::TarBz2 => "tar.bz2",
            ArchiveFormat::TarXz => "tar.xz",
            ArchiveFormat::TarZst => "tar.zst",
            ArchiveFormat::Rar => "RAR",
            ArchiveFormat::Unknown => "未知",
        }
    }
}

/// One entry inside an archive.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArchiveEntry {
    /// Inner path within the archive (POSIX separators).
    pub path: String,
    /// Directory entry.
    pub is_dir: bool,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// Compressed size in bytes (when the format reports it).
    pub compressed_size: Option<u64>,
    /// Modification time, unix epoch seconds.
    pub mtime: Option<u64>,
    /// Symlink target, when the entry is a symlink.
    pub symlink: Option<String>,
}

impl ArchiveEntry {
    /// Base (file) name of this inner path.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

//! Detect archive format from file extension and magic bytes.

use std::fs::File;
use std::path::Path;

use super::entry::ArchiveFormat;

fn ext_lower(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase()
}

fn two_part_ext(path: &str) -> Option<String> {
    let name = Path::new(path)
        .file_name()?
        .to_string_lossy()
        .to_lowercase();
    for suffix in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz"] {
        if name.ends_with(suffix) {
            return Some(suffix.to_string());
        }
    }
    None
}

/// Detect the archive format of `path`.
///
/// Extension takes precedence (to distinguish `tar.gz` from a raw gzip);
/// magic bytes are the fallback for extension-less or mislabeled files.
pub fn detect_format(path: &str) -> ArchiveFormat {
    if let Some(two) = two_part_ext(path) {
        return match two.as_str() {
            ".tar.gz" | ".tgz" => ArchiveFormat::TarGz,
            ".tar.bz2" => ArchiveFormat::TarBz2,
            ".tar.xz" => ArchiveFormat::TarXz,
            ".tar.zst" => ArchiveFormat::TarZst,
            _ => ArchiveFormat::Unknown,
        };
    }

    match ext_lower(path).as_str() {
        "zip" => return ArchiveFormat::Zip,
        "7z" => return ArchiveFormat::SevenZ,
        "rar" => return ArchiveFormat::Rar,
        "tar" => return ArchiveFormat::Tar,
        "gz" => return ArchiveFormat::TarGz,
        "bz2" => return ArchiveFormat::TarBz2,
        "xz" => return ArchiveFormat::TarXz,
        "zst" => return ArchiveFormat::TarZst,
        _ => {}
    }

    // Magic-byte fallback.
    let mut magic = [0u8; 512];
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return ArchiveFormat::Unknown,
    };
    let read = std::io::Read::read(&mut file, &mut magic).unwrap_or(0);
    let magic = &magic[..read];

    if magic.starts_with(b"PK\x03\x04")
        || magic.starts_with(b"PK\x05\x06")
        || magic.starts_with(b"PK\x07\x08")
    {
        return ArchiveFormat::Zip;
    }
    if magic.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return ArchiveFormat::SevenZ;
    }
    if magic.starts_with(b"Rar!\x1A\x07") {
        return ArchiveFormat::Rar;
    }
    if magic.starts_with(b"\x1f\x8b") {
        return ArchiveFormat::TarGz;
    }
    if magic.starts_with(b"BZh") {
        return ArchiveFormat::TarBz2;
    }
    if magic.starts_with(b"\xFB\x37\x7A\x58\x5A\x00") {
        return ArchiveFormat::TarXz;
    }
    if magic.starts_with(b"\x28\xB5\x2F\xFD") {
        return ArchiveFormat::TarZst;
    }
    if magic.len() >= 262 && &magic[257..262] == b"ustar" {
        return ArchiveFormat::Tar;
    }
    ArchiveFormat::Unknown
}

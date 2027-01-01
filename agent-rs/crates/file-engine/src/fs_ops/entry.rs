//! Metadata snapshot for one filesystem entry, returned by directory listing
//! and `stat` operations.

use std::cmp::Reverse;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::error::FileEngineError;

/// Kind of filesystem entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EntryKind {
    /// Directory.
    Dir,
    /// Regular file.
    File,
    /// Symbolic link (the link itself, not its target).
    Symlink,
    /// Other special entry (device, pipe, socket, ...).
    Other,
}

impl EntryKind {
    /// Short display label used by the UI / logs.
    pub fn as_str(&self) -> &'static str {
        match self {
            EntryKind::Dir => "dir",
            EntryKind::File => "file",
            EntryKind::Symlink => "symlink",
            EntryKind::Other => "other",
        }
    }
}

/// Sort order for directory listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SortOrder {
    /// Name A–Z (case-insensitive).
    #[default]
    NameAsc,
    /// Name Z–A (case-insensitive).
    NameDesc,
    /// Smallest first.
    SizeAsc,
    /// Largest first.
    SizeDesc,
    /// Oldest modification time first.
    TimeAsc,
    /// Newest modification time first.
    TimeDesc,
}

/// Snapshot of one file / directory / link.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileEntry {
    /// Entry name (file name component, not the full path).
    pub name: String,
    /// Absolute or resolved full path as given by the caller.
    pub path: String,
    /// Kind of entry.
    pub kind: EntryKind,
    /// Size in bytes (symlink target length for links).
    pub size: u64,
    /// Last modification time, unix epoch seconds.
    pub modified: Option<u64>,
    /// Last access time, unix epoch seconds.
    pub accessed: Option<u64>,
    /// Creation (inode change) time, unix epoch seconds.
    pub created: Option<u64>,
    /// Unix permission bits (lower 12 bits of `st_mode`).
    pub mode: u32,
    /// Readable bit from mode (`owner`/`group`/`other` aggregated).
    pub readable: bool,
    /// Writable bit from mode.
    pub writable: bool,
    /// Executable bit from mode.
    pub executable: bool,
    /// Symbolic link target, when [`EntryKind::Symlink`].
    pub symlink_target: Option<String>,
    /// Hidden entry (name starts with `.` on POSIX).
    pub is_hidden: bool,
}

fn system_time_to_unix(t: Option<std::time::SystemTime>) -> Option<u64> {
    t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}

fn unix_mode_str(mode: u32) -> String {
    let perm = |bit: u32, r: char, w: char, x: char| -> [char; 3] {
        [
            if mode & (bit << 2) != 0 { r } else { '-' },
            if mode & (bit << 1) != 0 { w } else { '-' },
            if mode & bit != 0 { x } else { '-' },
        ]
    };
    let owner = perm(0o100, 'r', 'w', 'x');
    let group = perm(0o010, 'r', 'w', 'x');
    let other = perm(0o001, 'r', 'w', 'x');
    let mut s = String::with_capacity(9);
    for c in [owner, group, other].iter().flatten() {
        s.push(*c);
    }
    s
}

impl FileEntry {
    /// Build an entry from a directory entry name already joined to `parent`.
    ///
    /// Uses `symlink_metadata`, so symlinks are reported as links rather than
    /// being followed. Returns [`FileEngineError::NotFound`] when the entry is
    /// gone between listing and stat.
    pub fn from_path<P: AsRef<Path>>(path: P) -> crate::error::FileEngineResult<Self> {
        let path = path.as_ref();
        let meta = fs::symlink_metadata(path)
            .map_err(|e| FileEngineError::from_io_path(e, &path.to_string_lossy()))?;

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let is_hidden = name.starts_with('.');

        let kind = if meta.file_type().is_symlink() {
            EntryKind::Symlink
        } else if meta.is_dir() {
            EntryKind::Dir
        } else if meta.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };

        let symlink_target = if kind == EntryKind::Symlink {
            match fs::read_link(path) {
                Ok(target) => Some(target.to_string_lossy().into_owned()),
                Err(_) => None,
            }
        } else {
            None
        };

        let mode = meta.mode() & 0o7777;
        let readable = mode & 0o444 != 0;
        let writable = mode & 0o222 != 0;
        let executable = mode & 0o111 != 0;

        Ok(Self {
            name,
            path: path.to_string_lossy().into_owned(),
            kind,
            size: meta.len(),
            modified: system_time_to_unix(meta.modified().ok()),
            accessed: system_time_to_unix(meta.accessed().ok()),
            created: system_time_to_unix(meta.created().ok()),
            mode,
            readable,
            writable,
            executable,
            symlink_target,
            is_hidden,
        })
    }

    /// Human readable permission string (`rwxr-xr-x`), 9 characters.
    pub fn mode_str(&self) -> String {
        unix_mode_str(self.mode)
    }

    /// Octal permission representation, e.g. `755`.
    pub fn mode_octal(&self) -> String {
        format!("{:o}", self.mode)
    }
}

/// Sort a slice of entries in place according to `order`.
pub fn sort_entries(entries: &mut [FileEntry], order: SortOrder) {
    let name_lower = |e: &FileEntry| e.name.to_lowercase();
    match order {
        SortOrder::NameAsc => entries.sort_by_key(|a| name_lower(a)),
        SortOrder::NameDesc => entries.sort_by_key(|a| Reverse(name_lower(a))),
        SortOrder::SizeAsc => entries.sort_by_key(|a| a.size),
        SortOrder::SizeDesc => entries.sort_by_key(|a| Reverse(a.size)),
        SortOrder::TimeAsc => entries.sort_by(|a, b| {
            a.modified
                .cmp(&b.modified)
                .then(name_lower(a).cmp(&name_lower(b)))
        }),
        SortOrder::TimeDesc => entries.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then(name_lower(a).cmp(&name_lower(b)))
        }),
    }
}

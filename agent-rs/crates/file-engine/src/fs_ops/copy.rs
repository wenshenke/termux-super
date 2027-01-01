//! Copy / move filesystem trees with conflict policies, progress reporting and
//! filesystem capability warnings.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::error::{FileEngineError, FileEngineResult};
use crate::fs_ops::task::{Progress, SpeedTracker, TaskHandle};

/// Block size used when streaming file contents. Inside the 64 KiB–1 MiB
/// range called for in the design; 256 KiB balances memory and syscall overhead.
const BUFFER_SIZE: usize = 256 * 1024;

/// What to do when a destination entry already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ConflictPolicy {
    /// Skip the conflicting entry entirely.
    Skip,
    /// Overwrite the destination entry.
    Overwrite,
    /// Keep both: auto-rename the destination with a ` (1)` suffix.
    #[default]
    KeepBoth,
    /// Ask the caller (UI) per conflict; the callback returns a decision.
    Ask,
}

/// Per-conflict decision returned by the `Ask` callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictDecision {
    Skip,
    Overwrite,
    KeepBoth,
    Cancel,
}

/// Information about a destination conflict, shown in the UI conflict panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictInfo {
    pub src: String,
    pub dest: String,
    pub src_size: u64,
    pub dest_size: u64,
}

/// Result of a copy / move run.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CopyReport {
    /// Bytes written to the destination.
    pub bytes_copied: u64,
    /// Files written.
    pub files_copied: u64,
    /// Directories created.
    pub dirs_created: u64,
    /// Entries skipped because of conflicts.
    pub skipped: u64,
    /// Non-fatal warnings, e.g. target FS does not preserve permissions/links.
    pub warnings: Vec<String>,
}

/// Capability probe for the filesystem that hosts `path`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FsCapabilities {
    /// Target filesystem preserves Unix permission bits (false on FAT/exFAT).
    pub supports_unix_mode: bool,
    /// Target filesystem supports symbolic links.
    pub supports_symlinks: bool,
}

impl FsCapabilities {
    /// Probe the filesystem hosting `dir` by trying a temporary symlink and a
    /// `chmod` round-trip. Failures are treated as "unsupported" rather than
    /// fatal errors.
    pub fn probe(dir: &Path) -> Self {
        let mut caps = Self {
            supports_unix_mode: true,
            supports_symlinks: true,
        };

        // Probe symlink support.
        let link_probe = dir.join(".fm-engine-symlink-probe");
        let target_probe = dir.join(".fm-engine-symlink-target");
        let _ = fs::write(&target_probe, b"x");
        if std::os::unix::fs::symlink(&target_probe, &link_probe).is_err() {
            caps.supports_symlinks = false;
        }
        let _ = fs::remove_file(&link_probe);
        let _ = fs::remove_file(&target_probe);

        // Probe permission preservation.
        let mode_probe = dir.join(".fm-engine-mode-probe");
        if fs::write(&mode_probe, b"x").is_ok() {
            if let Ok(meta_before) = fs::metadata(&mode_probe) {
                let before = meta_before.permissions().mode();
                let mut perm = meta_before.permissions();
                perm.set_readonly(true);
                let _ = fs::set_permissions(&mode_probe, perm);
                if let Ok(meta_after) = fs::metadata(&mode_probe) {
                    if meta_after.permissions().mode() == before {
                        caps.supports_unix_mode = false;
                    }
                }
            }
            let _ = fs::remove_file(&mode_probe);
        }

        caps
    }
}

/// Split a file name into (stem, extension) where extension is everything
/// after the first `.` that starts after the first character.
fn split_name(name: &str) -> (&str, Option<&str>) {
    match name.rfind('.') {
        Some(idx) if idx > 0 => (&name[..idx], Some(&name[idx + 1..])),
        _ => (name, None),
    }
}

/// Produce a destination name that does not collide with existing entries in
/// `dir`: `photo.jpg` → `photo (1).jpg`, `photo (1).jpg` → `photo (2).jpg`.
pub fn unique_dest_name(dir: &Path, name: &str) -> String {
    let (stem, ext) = split_name(name);
    let mut candidate = name.to_string();
    let mut n = 1;
    while dir.join(&candidate).exists() {
        candidate = match ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        n += 1;
    }
    candidate
}

fn resolve_conflict(
    info: &ConflictInfo,
    policy: ConflictPolicy,
    on_conflict: &mut dyn FnMut(&ConflictInfo) -> FileEngineResult<ConflictDecision>,
) -> FileEngineResult<ConflictDecision> {
    Ok(match policy {
        ConflictPolicy::Skip => ConflictDecision::Skip,
        ConflictPolicy::Overwrite => ConflictDecision::Overwrite,
        ConflictPolicy::KeepBoth => ConflictDecision::KeepBoth,
        ConflictPolicy::Ask => on_conflict(info)?,
    })
}

/// Copy a single file, streaming in [`BUFFER_SIZE`] chunks with progress.
fn copy_one_file(
    src: &Path,
    dest: &Path,
    handle: &TaskHandle,
    on_progress: &mut dyn FnMut(Progress),
) -> FileEngineResult<u64> {
    let mut input =
        File::open(src).map_err(|e| FileEngineError::from_io_path(e, &src.to_string_lossy()))?;
    let total = input.metadata().map(|m| m.len()).unwrap_or(0);
    let mut output = File::create(dest)
        .map_err(|e| FileEngineError::from_io_path(e, &dest.to_string_lossy()))?;

    let mut buf = vec![0u8; BUFFER_SIZE];
    let mut bytes_done: u64 = 0;
    let mut speed = SpeedTracker::new();
    let started = Instant::now();

    loop {
        if handle.is_cancelled() {
            let _ = fs::remove_file(dest);
            return Err(FileEngineError::Cancelled);
        }
        if !handle.wait_if_paused() {
            let _ = fs::remove_file(dest);
            return Err(FileEngineError::Cancelled);
        }
        let read = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(FileEngineError::from_io_path(e, &src.to_string_lossy())),
        };
        output
            .write_all(&buf[..read])
            .map_err(|e| FileEngineError::from_io_path(e, &dest.to_string_lossy()))?;
        bytes_done += read as u64;
        let speed_bps = speed.update(bytes_done);
        on_progress(Progress {
            bytes_done,
            total,
            current_file: src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_default(),
            speed_bps,
        });
    }
    output
        .flush()
        .map_err(|e| FileEngineError::from_io_path(e, &dest.to_string_lossy()))?;
    let _ = started;
    Ok(bytes_done)
}

trait UnwrapDefault {
    fn unwrap_default(self) -> String;
}
impl UnwrapDefault for Option<String> {
    fn unwrap_default(self) -> String {
        self.unwrap_or_default()
    }
}

/// Copy `src` (file or directory) to `dest`.
///
/// `dest` semantics match a file manager: if `dest` exists and is a directory,
/// `src` is copied *into* `dest`; otherwise `dest` is the target path.
#[allow(clippy::too_many_arguments)]
pub fn copy_path(
    src: &str,
    dest: &str,
    policy: ConflictPolicy,
    handle: &TaskHandle,
    mut on_progress: impl FnMut(Progress),
    mut on_conflict: impl FnMut(&ConflictInfo) -> FileEngineResult<ConflictDecision>,
) -> FileEngineResult<CopyReport> {
    let src_p = Path::new(src);
    let src_meta =
        fs::symlink_metadata(src_p).map_err(|e| FileEngineError::from_io_path(e, src))?;
    if !src_p.exists() {
        return Err(FileEngineError::not_found(src));
    }

    let dest_p = Path::new(dest);
    let dest_is_dir = dest_p.is_dir();
    let target = if dest_is_dir {
        dest_p.join(src_p.file_name().unwrap_or_default())
    } else {
        dest_p.to_path_buf()
    };

    let mut report = CopyReport::default();
    let caps = FsCapabilities::probe(dest_p.parent().unwrap_or(dest_p));
    if !caps.supports_unix_mode {
        report
            .warnings
            .push("目标文件系统（如 FAT/exFAT）不保留 Unix 权限位，权限信息可能丢失".to_string());
    }
    if !caps.supports_symlinks {
        report
            .warnings
            .push("目标文件系统不支持软链接，符号链接将被复制为普通文件".to_string());
    }

    copy_tree(
        src_p,
        &target,
        src_meta.file_type().is_dir(),
        policy,
        handle,
        &mut on_progress,
        &mut on_conflict,
        &caps,
        &mut report,
    )?;
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn copy_tree(
    src: &Path,
    dest: &Path,
    is_dir: bool,
    policy: ConflictPolicy,
    handle: &TaskHandle,
    on_progress: &mut dyn FnMut(Progress),
    on_conflict: &mut dyn FnMut(&ConflictInfo) -> FileEngineResult<ConflictDecision>,
    caps: &FsCapabilities,
    report: &mut CopyReport,
) -> FileEngineResult<()> {
    if is_dir {
        // Resolve directory-level conflict.
        if dest.exists() {
            let src_size = fs::symlink_metadata(src).map(|m| m.len()).unwrap_or(0);
            let dest_size = fs::symlink_metadata(dest).map(|m| m.len()).unwrap_or(0);
            let info = ConflictInfo {
                src: src.to_string_lossy().into_owned(),
                dest: dest.to_string_lossy().into_owned(),
                src_size,
                dest_size,
            };
            match resolve_conflict(&info, policy, on_conflict)? {
                ConflictDecision::Skip => {
                    report.skipped += 1;
                    return Ok(());
                }
                ConflictDecision::Cancel => return Err(FileEngineError::Cancelled),
                ConflictDecision::KeepBoth => {
                    let unique = unique_dest_name(
                        dest.parent().unwrap_or(dest),
                        &dest.file_name().unwrap_or_default().to_string_lossy(),
                    );
                    return copy_tree(
                        src,
                        &dest.parent().unwrap_or(dest).join(unique),
                        true,
                        policy,
                        handle,
                        on_progress,
                        on_conflict,
                        caps,
                        report,
                    );
                }
                ConflictDecision::Overwrite => {}
            }
        }

        fs::create_dir_all(dest)
            .map_err(|e| FileEngineError::from_io_path(e, &dest.to_string_lossy()))?;
        report.dirs_created += 1;

        for entry in fs::read_dir(src)
            .map_err(|e| FileEngineError::from_io_path(e, &src.to_string_lossy()))?
        {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => return Err(FileEngineError::from_io_path(e, &src.to_string_lossy())),
            };
            let child_src = entry.path();
            let child_dest = dest.join(entry.file_name());
            let child_meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) => {
                    return Err(FileEngineError::from_io_path(
                        e,
                        &child_src.to_string_lossy(),
                    ))
                }
            };
            let child_is_dir = child_meta.is_dir();
            copy_tree(
                &child_src,
                &child_dest,
                child_is_dir,
                policy,
                handle,
                on_progress,
                on_conflict,
                caps,
                report,
            )?;
        }
        Ok(())
    } else {
        // File-level conflict resolution.
        if dest.exists() {
            let src_size = fs::symlink_metadata(src).map(|m| m.len()).unwrap_or(0);
            let dest_size = fs::symlink_metadata(dest).map(|m| m.len()).unwrap_or(0);
            let info = ConflictInfo {
                src: src.to_string_lossy().into_owned(),
                dest: dest.to_string_lossy().into_owned(),
                src_size,
                dest_size,
            };
            match resolve_conflict(&info, policy, on_conflict)? {
                ConflictDecision::Skip => {
                    report.skipped += 1;
                    return Ok(());
                }
                ConflictDecision::Cancel => return Err(FileEngineError::Cancelled),
                ConflictDecision::KeepBoth => {
                    let unique = unique_dest_name(
                        dest.parent().unwrap_or(dest),
                        &dest.file_name().unwrap_or_default().to_string_lossy(),
                    );
                    let unique_dest = dest.parent().unwrap_or(dest).join(unique);
                    let bytes = copy_one_file(src, &unique_dest, handle, on_progress)?;
                    report.bytes_copied += bytes;
                    report.files_copied += 1;
                    preserve_metadata(src, &unique_dest, caps);
                    return Ok(());
                }
                ConflictDecision::Overwrite => {}
            }
        }

        let bytes = copy_one_file(src, dest, handle, on_progress)?;
        report.bytes_copied += bytes;
        report.files_copied += 1;
        preserve_metadata(src, dest, caps);
        Ok(())
    }
}

/// Preserve mode/mtime when the target filesystem supports it.
fn preserve_metadata(src: &Path, dest: &Path, caps: &FsCapabilities) {
    if let Ok(meta) = fs::symlink_metadata(src) {
        if caps.supports_unix_mode {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                fs::set_permissions(dest, fs::Permissions::from_mode(meta.permissions().mode()));
        }
        if let Ok(mtime) = meta.modified() {
            let _ = filetime_set(dest, mtime);
        }
    }
}

fn filetime_set(path: &Path, mtime: std::time::SystemTime) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let fd = File::open(path)?;
    let elapsed = mtime
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    // Cast through the platform field widths: on 32-bit Android targets
    // `time_t` / `c_long` are 32-bit, on 64-bit ones they are 64-bit.
    let times: [libc::timespec; 2] = [
        libc::timespec {
            tv_sec: 0,
            tv_nsec: libc::UTIME_OMIT as _,
        },
        libc::timespec {
            tv_sec: elapsed.as_secs() as _,
            tv_nsec: elapsed.subsec_nanos() as _,
        },
    ];
    // SAFETY: raw fd is owned by `fd`, times array is valid.
    unsafe {
        let ret = libc::futimens(fd.as_raw_fd(), times.as_ptr());
        if ret != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Move `src` to `dest`.
///
/// First tries a fast `rename` (atomic on the same filesystem); falls back to
/// copy + delete source across devices (EXDEV). Conflict policy applies to the
/// destination side, mirroring [`copy_path`].
#[allow(clippy::too_many_arguments)]
pub fn move_path(
    src: &str,
    dest: &str,
    policy: ConflictPolicy,
    handle: &TaskHandle,
    on_progress: impl FnMut(Progress),
    on_conflict: impl FnMut(&ConflictInfo) -> FileEngineResult<ConflictDecision>,
) -> FileEngineResult<CopyReport> {
    let src_p = Path::new(src);
    let dest_p = Path::new(dest);
    let target = if dest_p.is_dir() {
        dest_p.join(src_p.file_name().unwrap_or_default())
    } else {
        dest_p.to_path_buf()
    };

    // Fast path: same-filesystem rename.
    if !target.exists() || policy == ConflictPolicy::Overwrite {
        match fs::rename(src_p, &target) {
            Ok(()) => {
                return Ok(CopyReport {
                    files_copied: 1,
                    ..CopyReport::default()
                });
            }
            Err(e) => {
                let exdev = e.raw_os_error() == Some(libc::EXDEV);
                if !exdev {
                    return Err(FileEngineError::from_io_path(e, &target.to_string_lossy()));
                }
                // EXDEV: fall through to copy + delete below.
            }
        }
    }

    let mut report = copy_path(src, dest, policy, handle, on_progress, on_conflict)?;

    // Remove source after successful copy.
    if handle.is_cancelled() {
        return Err(FileEngineError::Cancelled);
    }
    remove_tree_permanent(src_p)?;
    report.files_copied = report.files_copied.saturating_sub(0);
    Ok(report)
}

/// Permanently remove a file or directory tree (no trash).
pub fn remove_tree_permanent(path: &Path) -> FileEngineResult<()> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| FileEngineError::from_io_path(e, &path.to_string_lossy()))?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path)
            .map_err(|e| FileEngineError::from_io_path(e, &path.to_string_lossy()))?;
    } else {
        fs::remove_file(path)
            .map_err(|e| FileEngineError::from_io_path(e, &path.to_string_lossy()))?;
    }
    Ok(())
}

/// Return the parent directory that lives on the same filesystem as `path`
/// (walk up until the device number changes). Used by trash placement.
pub fn same_fs_root(path: &Path) -> PathBuf {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return PathBuf::from("/"),
    };
    let dev = meta.dev();
    let mut current = path.to_path_buf();
    loop {
        let parent = current.parent();
        match parent {
            Some(p) if p != current => {
                if let Ok(pm) = fs::metadata(p) {
                    if pm.dev() != dev {
                        return current;
                    }
                }
                current = p.to_path_buf();
            }
            _ => return current,
        }
    }
}

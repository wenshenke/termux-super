//! Filesystem operations: listing, stat, recursive size, copy/move, trash,
//! entry creation, batch rename and directory comparison.
//!
//! This module operates on the local filesystem through std / libc. Elevated
//! backends (Root / Shizuku) live in [`crate::privilege`] and implement the
//! same conceptual operations remotely.

pub mod compare;
pub mod copy;
pub mod entry;
pub mod list;
pub mod new;
pub mod rename_batch;
pub mod size;
pub mod task;
pub mod trash;

#[cfg(test)]
mod tests;

pub use compare::{compare_dirs, CompareEntry, CompareResult, CompareStatus};
pub use copy::{
    copy_path, move_path, remove_tree_permanent, unique_dest_name, ConflictDecision, ConflictInfo,
    ConflictPolicy, CopyReport, FsCapabilities,
};
pub use entry::{EntryKind, FileEntry, SortOrder};
pub use list::{exists, list_dir, stat_path};
pub use new::{chmod, chown, new_dir, new_file, new_symlink};
pub use rename_batch::{apply, preview, CaseOp, RenamePreview, RenameReport, RenameRule};
pub use size::{dir_size, SizeReport};
pub use task::{Progress, TaskHandle};
pub use trash::{
    clear_trash, list_trash, permanent_delete, restore, trash_paths, TrashEntry, TrashReport,
};

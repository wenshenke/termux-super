//! Two-panel directory comparison: which entries exist only on one side,
//! differ in size/mtime, or match.

use std::collections::BTreeMap;

use crate::error::FileEngineResult;

use super::entry::FileEntry;
use super::entry::SortOrder;
use super::list::list_dir;

/// Comparison status of one entry name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CompareStatus {
    /// Only present in the left panel.
    OnlyLeft,
    /// Only present in the right panel.
    OnlyRight,
    /// Present on both sides but size or mtime differs.
    Different,
    /// Present on both sides and size + mtime match.
    Identical,
}

/// One compared entry name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompareEntry {
    pub name: String,
    pub status: CompareStatus,
    pub left: Option<FileEntry>,
    pub right: Option<FileEntry>,
}

/// Full comparison result between two directories.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompareResult {
    pub only_left: Vec<CompareEntry>,
    pub only_right: Vec<CompareEntry>,
    pub different: Vec<CompareEntry>,
    pub identical: Vec<CompareEntry>,
}

fn index(entries: Vec<FileEntry>) -> BTreeMap<String, FileEntry> {
    entries.into_iter().map(|e| (e.name.clone(), e)).collect()
}

/// Compare two directories by name.
pub fn compare_dirs(left: &str, right: &str) -> FileEngineResult<CompareResult> {
    let left_entries = index(list_dir(left, SortOrder::NameAsc, true)?);
    let right_entries = index(list_dir(right, SortOrder::NameAsc, true)?);

    let mut result = CompareResult::default();
    let all_names: Vec<String> = left_entries
        .keys()
        .chain(right_entries.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();

    for name in all_names {
        let l = left_entries.get(&name).cloned();
        let r = right_entries.get(&name).cloned();
        let status = match (&l, &r) {
            (Some(_), None) => CompareStatus::OnlyLeft,
            (None, Some(_)) => CompareStatus::OnlyRight,
            (Some(a), Some(b)) => {
                if a.size == b.size && a.modified == b.modified {
                    CompareStatus::Identical
                } else {
                    CompareStatus::Different
                }
            }
            _ => CompareStatus::Identical,
        };
        let entry = CompareEntry {
            name,
            status,
            left: l,
            right: r,
        };
        match status {
            CompareStatus::OnlyLeft => result.only_left.push(entry),
            CompareStatus::OnlyRight => result.only_right.push(entry),
            CompareStatus::Different => result.different.push(entry),
            CompareStatus::Identical => result.identical.push(entry),
        }
    }

    Ok(result)
}

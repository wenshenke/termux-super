//! Batch renaming: find/replace, regex replacement, numbering templates and
//! case conversion. The caller first runs [`preview`] to get an old→new
//! mapping with conflict detection, then commits with [`apply`].

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use regex::Regex;

use crate::error::{FileEngineError, FileEngineResult};

use super::entry::FileEntry;

/// Case conversion operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CaseOp {
    ToUpper,
    ToLower,
}

/// Batch rename rule.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RenameRule {
    /// Literal string replacement.
    Replace {
        from: String,
        to: String,
        case_sensitive: bool,
    },
    /// Regular expression replacement (`$1`, `${1}` group references).
    Regex {
        pattern: String,
        replacement: String,
    },
    /// Numbering template, e.g. `photo_{001}.jpg`; `{001}` gives 3-digit padding.
    Number {
        template: String,
        start: u32,
        pad: usize,
    },
    /// Whole-name case conversion.
    Case(CaseOp),
}

/// One old→new mapping produced by the preview.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RenamePreview {
    pub old_name: String,
    pub new_name: String,
    /// Target collides with another target in this batch or with an existing file.
    pub conflict: bool,
    /// New name is identical to the old one; the entry is left untouched.
    pub unchanged: bool,
}

/// Outcome of committing a batch rename.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RenameReport {
    pub renamed: u64,
    pub skipped: u64,
    pub conflicts: u64,
}

fn apply_replace(name: &str, from: &str, to: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        name.replace(from, to)
    } else {
        let lower = name.to_lowercase();
        let needle = from.to_lowercase();
        let mut result = String::with_capacity(name.len());
        let mut rest = name;
        let mut lower_rest = &lower[..];
        while let Some(idx) = lower_rest.find(&needle) {
            result.push_str(&rest[..idx]);
            result.push_str(to);
            rest = &rest[idx + needle.len()..];
            lower_rest = &lower_rest[idx + needle.len()..];
        }
        result.push_str(rest);
        result
    }
}

fn apply_number(template: &str, number: u32, pad: usize) -> String {
    let re = Regex::new(r"\{0*\d+\}").expect("internal: number placeholder regex");
    let formatted = format!("{:0pad$}", number, pad = pad);
    re.replace(template, &formatted).into_owned()
}

fn compile_rule(rule: &RenameRule) -> FileEngineResult<()> {
    match rule {
        RenameRule::Regex { pattern, .. } => {
            Regex::new(pattern).map_err(|e| FileEngineError::InvalidArgument(e.to_string()))?;
        }
        RenameRule::Number { template, .. }
            if !Regex::new(r"\{0*\d+\}")
                .expect("internal")
                .is_match(template) =>
        {
            return Err(FileEngineError::InvalidArgument(
                "number template must contain a placeholder like {001}".to_string(),
            ));
        }
        _ => {}
    }
    Ok(())
}

/// Compute the candidate new name for one entry under `rule`.
pub fn compute_new_name(
    entry: &FileEntry,
    rule: &RenameRule,
    index: usize,
) -> FileEngineResult<String> {
    let name = &entry.name;
    let out = match rule {
        RenameRule::Replace {
            from,
            to,
            case_sensitive,
        } => apply_replace(name, from, to, *case_sensitive),
        RenameRule::Regex {
            pattern,
            replacement,
        } => {
            let re =
                Regex::new(pattern).map_err(|e| FileEngineError::InvalidArgument(e.to_string()))?;
            re.replace(name, replacement).into_owned()
        }
        RenameRule::Number {
            template,
            start,
            pad,
        } => {
            let n = start.saturating_add(index as u32);
            apply_number(template, n, *pad)
        }
        RenameRule::Case(op) => match op {
            CaseOp::ToUpper => name.to_uppercase(),
            CaseOp::ToLower => name.to_lowercase(),
        },
    };
    Ok(out)
}

/// Preview a batch rename for `items`.
///
/// Conflict flags are computed against:
/// - another target in the same batch,
/// - an entry that already exists in `dir` (passed as `existing_names`).
pub fn preview(
    items: &[FileEntry],
    rule: &RenameRule,
    existing_names: &HashSet<String>,
) -> FileEngineResult<Vec<RenamePreview>> {
    compile_rule(rule)?;

    let mut previews = Vec::with_capacity(items.len());
    let mut taken: HashSet<String> = HashSet::new();

    for (index, item) in items.iter().enumerate() {
        let new_name = compute_new_name(item, rule, index)?;
        if new_name.is_empty() {
            return Err(FileEngineError::InvalidArgument(
                "renamed name must not be empty".to_string(),
            ));
        }
        let unchanged = new_name == item.name;
        let batch_conflict = taken.contains(&new_name);
        let on_disk_conflict = existing_names.contains(&new_name) && new_name != item.name;
        taken.insert(new_name.clone());
        previews.push(RenamePreview {
            old_name: item.name.clone(),
            new_name,
            conflict: batch_conflict || on_disk_conflict,
            unchanged,
        });
    }

    Ok(previews)
}

/// Commit a batch rename. Entries that are unchanged or conflicted are skipped.
pub fn apply(dir: &str, previews: &[RenamePreview]) -> FileEngineResult<RenameReport> {
    let mut report = RenameReport::default();
    let dir_path = Path::new(dir);

    // First pass: detect on-disk collisions once more and stage renames.
    let mut staged: Vec<(String, String)> = Vec::new();
    for p in previews {
        if p.unchanged || p.conflict {
            report.skipped += 1;
            if p.conflict {
                report.conflicts += 1;
            }
            continue;
        }
        let from = dir_path.join(&p.old_name);
        let to = dir_path.join(&p.new_name);
        if to.exists() {
            report.skipped += 1;
            report.conflicts += 1;
            continue;
        }
        staged.push((
            from.to_string_lossy().into_owned(),
            to.to_string_lossy().into_owned(),
        ));
    }

    for (from, to) in staged {
        fs::rename(&from, &to)
            .map_err(|e| FileEngineError::from_io_path(e, &format!("{from} → {to}")))?;
        report.renamed += 1;
    }

    Ok(report)
}

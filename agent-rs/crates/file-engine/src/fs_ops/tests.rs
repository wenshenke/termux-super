//! Inline tests for filesystem operations (tempdir only, offline).

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::*;
use crate::FileEngineError;

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn copy_file_new_destination_reports_progress() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("a.txt");
    write(&src, "hello engine");
    let dest = dir.path().join("b.txt");

    let handle = TaskHandle::new();
    let mut calls = 0u64;
    let report = copy_path(
        src.to_str().unwrap(),
        dest.to_str().unwrap(),
        ConflictPolicy::default(),
        &handle,
        |p| {
            calls += 1;
            assert_eq!(p.total, "hello engine".len() as u64);
        },
        |_| Err(FileEngineError::Cancelled),
    )
    .unwrap();

    assert_eq!(fs::read_to_string(&dest).unwrap(), "hello engine");
    assert_eq!(report.files_copied, 1);
    assert_eq!(report.bytes_copied, "hello engine".len() as u64);
    assert!(calls > 0);
}

#[test]
fn conflict_keep_both_keeps_original_and_adds_suffixed_copy() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.txt");
    write(&src, "source");
    let dest = dir.path().join("dst.txt");
    write(&dest, "original");

    let report = copy_path(
        src.to_str().unwrap(),
        dest.to_str().unwrap(),
        ConflictPolicy::KeepBoth,
        &TaskHandle::new(),
        |_| {},
        |_| Err(FileEngineError::Cancelled),
    )
    .unwrap();

    assert_eq!(fs::read_to_string(&dest).unwrap(), "original");
    let suffixed = dir.path().join("dst (1).txt");
    assert!(suffixed.exists());
    assert_eq!(fs::read_to_string(&suffixed).unwrap(), "source");
    assert_eq!(report.files_copied, 1);
}

#[test]
fn conflict_skip_leaves_destination_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.txt");
    write(&src, "source");
    let dest = dir.path().join("dst.txt");
    write(&dest, "original");

    let report = copy_path(
        src.to_str().unwrap(),
        dest.to_str().unwrap(),
        ConflictPolicy::Skip,
        &TaskHandle::new(),
        |_| {},
        |_| Err(FileEngineError::Cancelled),
    )
    .unwrap();

    assert_eq!(fs::read_to_string(&dest).unwrap(), "original");
    assert_eq!(report.skipped, 1);
}

#[test]
fn conflict_overwrite_replaces_destination() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.txt");
    write(&src, "source");
    let dest = dir.path().join("dst.txt");
    write(&dest, "original");

    let report = copy_path(
        src.to_str().unwrap(),
        dest.to_str().unwrap(),
        ConflictPolicy::Overwrite,
        &TaskHandle::new(),
        |_| {},
        |_| Err(FileEngineError::Cancelled),
    )
    .unwrap();

    assert_eq!(fs::read_to_string(&dest).unwrap(), "source");
    assert_eq!(report.files_copied, 1);
}

#[test]
fn copies_directory_tree() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("tree");
    write(&src.join("a.txt"), "a");
    write(&src.join("sub").join("b.txt"), "b");
    let dest = dir.path().join("tree_copy");

    let report = copy_path(
        src.to_str().unwrap(),
        dest.to_str().unwrap(),
        ConflictPolicy::Overwrite,
        &TaskHandle::new(),
        |_| {},
        |_| Err(FileEngineError::Cancelled),
    )
    .unwrap();

    assert_eq!(report.files_copied, 2);
    assert_eq!(report.dirs_created, 2);
    assert!(dest.join("a.txt").exists());
    assert!(dest.join("sub").join("b.txt").exists());
}

#[test]
fn batch_replace_preview_detects_conflicts_and_applies() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["photo_1.jpg", "photo_2.jpg", "keep.txt"] {
        write(&dir.path().join(name), "x");
    }
    let items: Vec<FileEntry> =
        list_dir(dir.path().to_str().unwrap(), SortOrder::NameAsc, true).unwrap();
    let rule = RenameRule::Replace {
        from: "photo_".to_string(),
        to: "img_".to_string(),
        case_sensitive: true,
    };
    let existing: HashSet<String> = items.iter().map(|e| e.name.clone()).collect();
    let previews = preview(&items, &rule, &existing).unwrap();
    assert!(previews.iter().all(|p| !p.conflict));
    assert_eq!(previews.iter().filter(|p| p.unchanged).count(), 1);

    let report = apply(dir.path().to_str().unwrap(), &previews).unwrap();
    assert_eq!(report.renamed, 2);
    assert!(dir.path().join("img_1.jpg").exists());
    assert!(dir.path().join("img_2.jpg").exists());
    assert!(dir.path().join("keep.txt").exists());
}

#[test]
fn batch_number_template_adds_padded_numbers() {
    let dir = tempfile::tempdir().unwrap();
    for i in 1..=3 {
        write(&dir.path().join(format!("f{i}")), "x");
    }
    let items: Vec<FileEntry> =
        list_dir(dir.path().to_str().unwrap(), SortOrder::NameAsc, true).unwrap();
    let rule = RenameRule::Number {
        template: "doc_{001}.txt".to_string(),
        start: 1,
        pad: 3,
    };
    let previews = preview(&items, &rule, &HashSet::new()).unwrap();
    let names: Vec<&str> = previews.iter().map(|p| p.new_name.as_str()).collect();
    assert_eq!(names, vec!["doc_001.txt", "doc_002.txt", "doc_003.txt"]);
}

#[test]
fn batch_reports_batch_conflict_when_two_targets_collide() {
    let items = vec![fake("alpha"), fake("beta")];
    let rule = RenameRule::Regex {
        pattern: ".*".to_string(),
        replacement: "same".to_string(),
    };
    let previews = preview(&items, &rule, &HashSet::new()).unwrap();
    assert_eq!(previews.iter().filter(|p| p.conflict).count(), 1);
}

fn fake(name: &str) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        path: format!("/nonexistent/{name}"),
        kind: EntryKind::File,
        size: 0,
        modified: None,
        accessed: None,
        created: None,
        mode: 0,
        readable: true,
        writable: true,
        executable: false,
        symlink_target: None,
        is_hidden: false,
    }
}

#[test]
fn compare_dirs_classifies_each_status() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    write(&left.path().join("identical.txt"), "same");
    write(&right.path().join("identical.txt"), "same");
    write(&left.path().join("only_left.txt"), "l");
    write(&right.path().join("only_right.txt"), "r");
    write(&left.path().join("different.txt"), "left-content");
    write(&right.path().join("different.txt"), "right-content");

    let result = compare_dirs(
        left.path().to_str().unwrap(),
        right.path().to_str().unwrap(),
    )
    .unwrap();
    assert_eq!(result.only_left.len(), 1);
    assert_eq!(result.only_right.len(), 1);
    assert_eq!(result.different.len(), 1);
    assert_eq!(result.identical.len(), 1);
    assert_eq!(result.only_left[0].name, "only_left.txt");
    assert_eq!(result.only_right[0].name, "only_right.txt");
    assert_eq!(result.different[0].name, "different.txt");
}

#[test]
fn missing_path_errors_cleanly() {
    let handle = TaskHandle::new();
    let res = copy_path(
        "/nonexistent/path",
        "/nonexistent/dest",
        ConflictPolicy::Overwrite,
        &handle,
        |_| {},
        |_| Err(FileEngineError::Cancelled),
    );
    assert!(res.is_err());
}

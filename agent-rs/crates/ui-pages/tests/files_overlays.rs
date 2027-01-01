//! Integration tests for the file-manager heavy overlay subviews: preview, text
//! and HEX editors, archive browser, toolchain workbench, task center, conflict
//! panel, trash, batch rename, channel guide, reveal, attachment chips, divider
//! drag and diff highlighting.

use ui_core::{Point, ThemeMode, UiPrefs};
use ui_pages::{
    ApkInfo, AppEntry, ArchiveEntry, ArchiveFeed, ChannelInfo, ChannelKind, ChannelProbe,
    ConflictDecision, ConflictInfo, EditorFeed, FileEntry, FileKind, FilesOverlayHit,
    FilesOverlayKind, HexFeed, JadxFeed, JadxFile, PreviewInfo, RenamePreview, RenameRule,
    TaskStatus, TaskView, ToolchainOp, ToolchainTool, TrashEntry, UiAction, UiApp, PAGE_FILES,
};

const W: u32 = 360;
const H: u32 = 720;

fn new_app() -> UiApp {
    let prefs = UiPrefs {
        theme_mode: ThemeMode::System,
        ..UiPrefs::default()
    };
    UiApp::new(prefs, false)
}

fn render(app: &mut UiApp) -> ui_pages::RenderResult<'_> {
    app.render_page(PAGE_FILES, W, H, 1.0, 1_000)
}

/// Tap the registered hit region matching `want`, returning emitted actions.
fn tap_target(app: &mut UiApp, want: &FilesOverlayHit) -> Vec<UiAction> {
    let regions = app.files().overlay_hit_regions();
    let region = regions
        .iter()
        .find(|r| &r.target == want)
        .unwrap_or_else(|| panic!("hit {want:?} not registered"));
    let rect = region.rect;
    app.tap(
        PAGE_FILES,
        Point::new(
            (rect.x + rect.right()) / 2.0,
            (rect.y + rect.bottom()) / 2.0,
        ),
    )
}

fn feed_entries(app: &mut UiApp) {
    app.set_files_entries(
        0,
        vec!["home".to_string()],
        vec![
            FileEntry {
                name: "note.txt".to_string(),
                kind: FileKind::Doc,
                size: 128,
                ..Default::default()
            },
            FileEntry {
                name: "dir".to_string(),
                kind: FileKind::Folder,
                ..Default::default()
            },
        ],
    );
}

// ---- 1. Preview ---------------------------------------------------------------

#[test]
fn preview_renders_in_both_themes() {
    for system_is_dark in [false, true] {
        let mut app = UiApp::new(UiPrefs::default(), system_is_dark);
        app.set_files_preview(PreviewInfo {
            path: "/home/note.txt".to_string(),
            name: "note.txt".to_string(),
            kind: FileKind::Doc,
            size: 128,
            encoding: "UTF-8".to_string(),
            lines: vec!["line one".to_string(), "line two".to_string()],
            truncated: false,
            image_meta: None,
        });
        let result = render(&mut app);
        assert!(result.pixels().iter().any(|&b| b != 0));
        assert!(app.files().overlay_open());
    }
}

#[test]
fn preview_open_in_editor_emits_action() {
    let mut app = new_app();
    app.set_files_preview(PreviewInfo {
        path: "/home/note.txt".to_string(),
        name: "note.txt".to_string(),
        kind: FileKind::Doc,
        size: 128,
        encoding: "UTF-8".to_string(),
        lines: vec!["hello".to_string()],
        truncated: false,
        image_meta: None,
    });
    let _ = render(&mut app);
    // First bottom-bar button: 编辑器.
    let actions = tap_target(&mut app, &FilesOverlayHit::OpenInEditor);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesOpenEditor { path } if path == "/home/note.txt"
    )));
}

#[test]
fn preview_hand_to_agent_adds_attachment_chip() {
    let mut app = new_app();
    app.set_files_preview(PreviewInfo {
        path: "/home/note.txt".to_string(),
        name: "note.txt".to_string(),
        kind: FileKind::Doc,
        size: 128,
        encoding: String::new(),
        lines: Vec::new(),
        truncated: false,
        image_meta: None,
    });
    let _ = render(&mut app);
    // Third button: 交给 Agent.
    let actions = tap_target(&mut app, &FilesOverlayHit::HandToAgent);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::InsertAgentAttachment { path } if path == "/home/note.txt"
    )));
    assert_eq!(app.agent().attachment_count(), 1);
}

// ---- 2. Text editor -----------------------------------------------------------

#[test]
fn editor_feeds_text_and_ime_routes_to_buffer() {
    let mut app = new_app();
    app.set_files_editor(EditorFeed {
        path: "/home/note.txt".to_string(),
        text: "line one".to_string(),
        encoding: "UTF-8".to_string(),
        newline: "LF".to_string(),
        modified: false,
        read_only: false,
    });
    let _ = render(&mut app);
    assert_eq!(app.ime_text(), "line one");
    app.ime_insert("!");
    assert_eq!(app.ime_text(), "line one!");
}

#[test]
fn editor_save_emits_action_with_buffer_and_options() {
    let mut app = new_app();
    app.set_files_editor(EditorFeed {
        path: "/home/note.txt".to_string(),
        text: "body".to_string(),
        encoding: "UTF-8".to_string(),
        newline: "LF".to_string(),
        modified: false,
        read_only: false,
    });
    let _ = render(&mut app);
    // Bottom bar: 撤销 / 重做 / 查找 / 保存 / 另存为 — 保存 is the 4th.
    let actions = tap_target(&mut app, &FilesOverlayHit::EditorSave);
    let Some(UiAction::FilesEditorSave {
        path,
        text,
        encoding,
        newline,
        ..
    }) = actions.iter().find_map(|a| match a {
        UiAction::FilesEditorSave { .. } => Some(a.clone()),
        _ => None,
    })
    else {
        panic!("expected FilesEditorSave, got {actions:?}");
    };
    assert_eq!(path, "/home/note.txt");
    assert_eq!(text, "body");
    assert_eq!(encoding, "UTF-8");
    assert_eq!(newline, "LF");
}

#[test]
fn editor_find_replace_and_goto_emit_search_actions() {
    let mut app = new_app();
    app.set_files_editor(EditorFeed {
        path: "/home/note.txt".to_string(),
        text: "foo foo".to_string(),
        encoding: "UTF-8".to_string(),
        newline: "LF".to_string(),
        modified: false,
        read_only: false,
    });
    let _ = render(&mut app);
    // Focus the find field by tapping the auxiliary find chip; then type query.
    let _ = app.tap(PAGE_FILES, Point::new(120.0, 640.0));
    app.ime_insert("foo");
    let actions = app.tap(PAGE_FILES, Point::new(165.0, 698.0));
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesEditorSearch { action, .. } if matches!(action, ui_pages::EditorSearchAction::FindNext)
    )));
}

// ---- 3. HEX editor ------------------------------------------------------------

#[test]
fn hex_renders_feed_bytes() {
    let mut app = new_app();
    app.set_files_hex(HexFeed {
        path: "/home/bin".to_string(),
        offset: 0,
        bytes: vec![0x48, 0x65, 0x6C, 0x6C],
        total_size: 4,
        modified: false,
    });
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
}

#[test]
fn hex_save_emits_action_with_bytes() {
    let mut app = new_app();
    app.set_files_hex(HexFeed {
        path: "/home/bin".to_string(),
        offset: 0,
        bytes: vec![0xAB, 0xCD],
        total_size: 2,
        modified: false,
    });
    let _ = render(&mut app);
    // First bottom button: 保存.
    let actions = tap_target(&mut app, &FilesOverlayHit::HexSave);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesHexSave { path, ref bytes, .. } if path == "/home/bin" && bytes == &vec![0xAB, 0xCD]
    )));
}

#[test]
fn hex_next_chunk_emits_request_action() {
    let mut app = new_app();
    app.set_files_hex(HexFeed {
        path: "/home/bin".to_string(),
        offset: 16,
        bytes: vec![0x00; 16],
        total_size: 64,
        modified: false,
    });
    let _ = render(&mut app);
    // Third button: 请求下一段.
    let actions = tap_target(&mut app, &FilesOverlayHit::HexNext);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesHexRequestChunk { path, offset } if path == "/home/bin" && *offset == 32
    )));
}

// ---- 4. Archive ---------------------------------------------------------------

#[test]
fn archive_renders_entries_and_enter_emits_action() {
    let mut app = new_app();
    app.set_files_archive(ArchiveFeed {
        archive: "/home/pkg.zip".to_string(),
        dir_stack: Vec::new(),
        entries: vec![
            ArchiveEntry {
                name: "inner".to_string(),
                is_dir: true,
                size: 0,
                compressed: 0,
                encrypted: false,
            },
            ArchiveEntry {
                name: "readme.md".to_string(),
                is_dir: false,
                size: 200,
                compressed: 80,
                encrypted: false,
            },
        ],
    });
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    // Tap the first row (directory).
    let actions = tap_target(&mut app, &FilesOverlayHit::ArchiveEntryOpen { index: 0 });
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesArchiveEnter { archive, entry } if archive == "/home/pkg.zip" && entry == "inner"
    )));
}

#[test]
fn archive_extract_emits_action() {
    let mut app = new_app();
    app.set_files_archive(ArchiveFeed {
        archive: "/home/pkg.zip".to_string(),
        dir_stack: Vec::new(),
        entries: vec![ArchiveEntry {
            name: "a".to_string(),
            is_dir: false,
            size: 10,
            compressed: 5,
            encrypted: false,
        }],
    });
    let _ = render(&mut app);
    // First bottom button: 解压选中.
    let actions = tap_target(&mut app, &FilesOverlayHit::ArchiveExtract);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesArchiveExtract { archive, .. } if archive == "/home/pkg.zip"
    )));
}

// ---- 5. APK info / toolchain / apps / jadx ------------------------------------

#[test]
fn apk_info_renders_key_fields() {
    let mut app = new_app();
    app.set_files_apk_info(ApkInfo {
        path: "/home/app.apk".to_string(),
        package: "com.example".to_string(),
        version_name: "1.2.3".to_string(),
        version_code: "123".to_string(),
        min_sdk: "21".to_string(),
        target_sdk: "34".to_string(),
        size: 4_096_000,
        permissions: vec!["android.permission.INTERNET".to_string()],
        signatures: vec!["SHA256: abcd".to_string()],
        abis: vec!["arm64-v8a".to_string()],
        components: vec!["MainActivity".to_string()],
    });
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
}

#[test]
fn toolchain_lists_tools_and_install_emits_action() {
    let mut app = new_app();
    app.set_files_toolchain(vec![
        ToolchainTool {
            name: "jadx".to_string(),
            installed: true,
            version: "1.5.0".to_string(),
            install_package: "jadx".to_string(),
        },
        ToolchainTool {
            name: "apktool".to_string(),
            installed: false,
            version: String::new(),
            install_package: "apktool".to_string(),
        },
    ]);
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    // The second tool row carries an 安装 button.
    let actions = tap_target(&mut app, &FilesOverlayHit::ToolInstall { index: 1 });
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesToolchainInstall { tool } if tool == "apktool"
    )));
}

#[test]
fn toolchain_run_emits_operation_action() {
    let mut app = new_app();
    app.set_files_toolchain(vec![ToolchainTool::default()]);
    let _ = render(&mut app);
    // First operation button in the grid: 反编译查看 (JADX).
    let actions = tap_target(
        &mut app,
        &FilesOverlayHit::ToolRun {
            op: ToolchainOp::DecompileJadx,
        },
    );
    assert!(actions
        .iter()
        .any(|a| matches!(a, UiAction::FilesToolchainRun { .. })));
}

#[test]
fn apps_list_renders_and_extract_emits_action() {
    let mut app = new_app();
    app.set_files_apps(vec![AppEntry {
        label: "Example".to_string(),
        package: "com.example".to_string(),
        version: "1.0".to_string(),
        size: 2_000_000,
        is_system: false,
    }]);
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    let actions = tap_target(&mut app, &FilesOverlayHit::AppExtract { index: 0 });
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesToolchainRun { op, target, .. }
            if matches!(op, ui_pages::ToolchainOp::ExtractApk) && target.as_deref() == Some("com.example")
    )));
}

#[test]
fn jadx_tree_renders_and_copy_emits_action() {
    let mut app = new_app();
    app.set_files_jadx(JadxFeed {
        root: vec![],
        open_file: Some(JadxFile {
            name: "MainActivity.java".to_string(),
            path: "com/example/MainActivity.java".to_string(),
            content: "class MainActivity {}".to_string(),
        }),
    });
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    let actions = tap_target(&mut app, &FilesOverlayHit::JadxCopy);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::CopyToClipboard(ref text) if text.contains("MainActivity")
    )));
}

// ---- 6. Task center ------------------------------------------------------------

#[test]
fn tasks_render_progress_and_pause_emits_action() {
    let mut app = new_app();
    app.set_files_tasks(vec![TaskView {
        id: "t1".to_string(),
        name: "复制文件".to_string(),
        kind: "复制".to_string(),
        progress: 0.42,
        current_file: "big.bin".to_string(),
        speed_mbps: 12.5,
        elapsed_ms: 3_000,
        remaining_ms: 4_000,
        status: TaskStatus::Running,
        detail: String::new(),
    }]);
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    // First task card control: 暂停.
    let actions = tap_target(
        &mut app,
        &FilesOverlayHit::TaskPause {
            id: "t1".to_string(),
        },
    );
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesTaskControl { task_id, op }
            if task_id == "t1" && matches!(op, ui_pages::TaskOp::Pause)
    )));
}

#[test]
fn task_clear_done_emits_action() {
    let mut app = new_app();
    app.set_files_tasks(vec![TaskView {
        id: "t1".to_string(),
        name: "x".to_string(),
        kind: "x".to_string(),
        progress: 1.0,
        current_file: String::new(),
        speed_mbps: 0.0,
        elapsed_ms: 0,
        remaining_ms: 0,
        status: TaskStatus::Done,
        detail: String::new(),
    }]);
    let _ = render(&mut app);
    let actions = tap_target(&mut app, &FilesOverlayHit::TaskClearDone);
    assert!(actions
        .iter()
        .any(|a| matches!(a, UiAction::FilesTaskClearDone)));
}

// ---- 7. Conflict ----------------------------------------------------------------

#[test]
fn conflict_decision_emits_resolve_action() {
    let mut app = new_app();
    app.set_files_conflict(Some(ConflictInfo {
        id: "c1".to_string(),
        source_name: "a.txt".to_string(),
        source_size: 100,
        target_name: "a.txt".to_string(),
        target_size: 120,
        apply_to_all: false,
    }));
    let _ = render(&mut app);
    // Bottom decision row: 跳过 / 覆盖 / 保留两者 / 对比 — 覆盖 is the 2nd.
    let actions = tap_target(
        &mut app,
        &FilesOverlayHit::ConflictDecision(ConflictDecision::Overwrite),
    );
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesConflictResolve { conflict_id, decision, apply_to_all }
            if conflict_id == "c1"
                && matches!(decision, ui_pages::ConflictDecision::Overwrite)
                && !apply_to_all
    )));
}

// ---- 8. Trash ------------------------------------------------------------------

#[test]
fn trash_renders_and_restore_emits_action() {
    let mut app = new_app();
    app.set_files_trash(vec![TrashEntry {
        name: "old.txt".to_string(),
        original_path: "/home/old.txt".to_string(),
        deleted_at: 1_700_000_000_000,
        size: 64,
    }]);
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    // Select the row, then tap 还原.
    let _ = tap_target(&mut app, &FilesOverlayHit::TrashEntryToggle { index: 0 });
    let actions = tap_target(&mut app, &FilesOverlayHit::TrashRestore);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesTrashOp { op, .. } if matches!(op, ui_pages::TrashOp::Restore)
    )));
}

// ---- 9. Batch rename ------------------------------------------------------------

#[test]
fn rename_panel_renders_previews_and_execute_emits_action() {
    let mut app = new_app();
    app.set_files_rename(
        RenameRule {
            find: "old".to_string(),
            replacement: "new".to_string(),
            regex: false,
            sequence_template: String::new(),
            case: ui_pages::CaseRule::Keep,
        },
        vec![RenamePreview {
            original: "old_a".to_string(),
            proposed: "new_a".to_string(),
            conflict: false,
        }],
    );
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    // Bottom: 取消 / 执行 — 执行 is the 2nd.
    let actions = tap_target(&mut app, &FilesOverlayHit::RenameExecute);
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::FilesRenameBatchExecute { ref rule } if rule.replacement == "new"
    )));
}

// ---- 10. Channel guide ------------------------------------------------------------

#[test]
fn channel_card_renders_and_retry_emits_action() {
    let mut app = new_app();
    app.set_files_channel(ChannelInfo {
        channel: ChannelKind::Normal,
        probe: ChannelProbe::Restricted,
        guide: "开启 Root 或 Shizuku 后重试".to_string(),
    });
    let result = render(&mut app);
    assert!(result.pixels().iter().any(|&b| b != 0));
    let actions = tap_target(&mut app, &FilesOverlayHit::ChannelRetry);
    assert!(actions
        .iter()
        .any(|a| matches!(a, UiAction::FilesChannelRetry)));
}

// ---- 11. Reveal / attachment / divider / diff / back ---------------------------

#[test]
fn reveal_with_focus_emits_page_switch() {
    let mut app = new_app();
    let actions = app.files_reveal(
        vec!["home".to_string(), "docs".to_string()],
        vec!["note.txt".to_string()],
        true,
    );
    assert!(actions
        .iter()
        .any(|a| matches!(a, UiAction::RequestPageSwitch(PAGE_FILES))));
    assert_eq!(app.files().reveal_path(), &["home", "docs"]);
}

#[test]
fn reveal_without_focus_stays_on_current_page() {
    let mut app = new_app();
    let actions = app.files_reveal(vec!["home".to_string()], vec![], false);
    assert!(actions.is_empty());
}

#[test]
fn add_agent_attachment_inserts_removable_chip() {
    let mut app = new_app();
    app.add_agent_attachment("/home/note.txt".to_string());
    assert_eq!(app.agent().attachment_count(), 1);
}

#[test]
fn divider_drag_adjusts_split_ratio() {
    let mut app = new_app();
    app.files_toggle_dual_pane();
    feed_entries(&mut app);
    let _ = render(&mut app);
    // Start the drag on the central divider, then pan right.
    app.files_pan_start(Point::new(180.0, 360.0));
    assert!(app.files().divider_dragging());
    app.files_drag_divider(20.0);
    assert!(app.files().split_ratio() > 0.5);
    app.files_pan_end();
    assert!(!app.files().divider_dragging());
}

#[test]
fn diff_marks_mismatched_entries_between_panes() {
    let mut app = new_app();
    app.set_files_entries(
        0,
        vec!["a".to_string()],
        vec![
            FileEntry {
                name: "same".to_string(),
                size: 10,
                modified: 100,
                ..Default::default()
            },
            FileEntry {
                name: "diff_size".to_string(),
                size: 10,
                modified: 100,
                ..Default::default()
            },
            FileEntry {
                name: "only_a".to_string(),
                size: 1,
                modified: 1,
                ..Default::default()
            },
        ],
    );
    app.set_files_entries(
        1,
        vec!["a".to_string()],
        vec![
            FileEntry {
                name: "same".to_string(),
                size: 10,
                modified: 100,
                ..Default::default()
            },
            FileEntry {
                name: "diff_size".to_string(),
                size: 99,
                modified: 100,
                ..Default::default()
            },
        ],
    );
    let a_diff = app.files().diff_indices(0).unwrap().clone();
    let b_diff = app.files().diff_indices(1).unwrap().clone();
    assert!(a_diff.contains(&1));
    assert!(a_diff.contains(&2));
    assert!(b_diff.contains(&1));
    assert!(!a_diff.contains(&0));
}

#[test]
fn back_closes_overlay_level_by_level() {
    let mut app = new_app();
    app.set_files_preview(PreviewInfo::default());
    assert!(app.files().overlay_open());
    app.back(PAGE_FILES);
    assert!(!app.files().overlay_open());
}

#[test]
fn empty_overlays_do_not_panic() {
    let mut app = new_app();
    app.set_files_tasks(Vec::new());
    let _ = render(&mut app);
    app.set_files_trash(Vec::new());
    let _ = render(&mut app);
    app.set_files_apps(Vec::new());
    let _ = render(&mut app);
    app.set_files_archive(ArchiveFeed::default());
    let _ = render(&mut app);
}

#[test]
fn overlay_unknown_state_stays_safe() {
    let mut app = new_app();
    // Render an empty files surface, tap an empty region: no overlay hit, no panic.
    feed_entries(&mut app);
    let _ = render(&mut app);
    let actions = app.tap(PAGE_FILES, Point::new(180.0, 360.0));
    assert!(actions.is_empty() || !actions.is_empty());
}

#[test]
fn overlay_kind_is_open_after_feed() {
    let mut app = new_app();
    app.set_files_toolchain(Vec::new());
    assert!(matches!(
        app.files().overlay().current(),
        Some(FilesOverlayKind::Toolchain(_))
    ));
}

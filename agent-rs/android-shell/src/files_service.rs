//! Heavy file-manager handlers: read/preview/edit text and binary files,
//! browse / extract archives, drive the APK toolchain, track background
//! tasks, resolve conflicts, operate the trash, batch-rename and move
//! selections across panes.
//!
//! The handlers are spawned off the UI thread: engine IO runs outside any
//! state lock, and the [`UiApp`] setters are called under a short mutex guard
//! before the page is invalidated.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread;

use file_engine::archive::ArchiveReader;
use file_engine::fs_ops::trash::{clear_trash, permanent_delete_trash};
use file_engine::fs_ops::{copy_path, list_dir, move_path, restore, ConflictPolicy, TaskHandle};
use file_engine::hex::HexFile;
use file_engine::privilege::detect_local;
use file_engine::text::{decode, encode, TextEncoding};
use file_engine::toolchain::{
    build_jadx_command, clone_package, parse_apk, parse_jadx_progress, work_dir, ApktoolPipeline,
    JadxOpts, ToolchainRunner,
};
use ui_pages::{
    ArchiveEntry, ArchiveFeed, ConflictInfo, EditorFeed, FileKind, FilesOverlayKind, HexFeed,
    JadxFeed, JadxFile, JadxNode, PreviewInfo, RenameRule, TaskOp, ToolchainOp, ToolchainTool,
    TransferOp, TrashEntry, TrashOp,
};

use crate::dispatch;
use crate::files_controller;
use crate::files_logic::{
    encoding_label, engine_rule, line_ending_label, map_archive_entry, map_channel,
    map_rename_preview, map_trash_entry, parse_line_ending, split_preview_lines, HEX_CHUNK,
    TEXT_BYTE_CAP,
};
use crate::state::ShellState;

const PAGE_FILES: i32 = 3;

/// Notify the Java side that the files page should be redrawn.
fn notify_files() {
    dispatch::notify_page(PAGE_FILES);
}

/// Run a fallible background body and post a notice on failure.
fn run_background<F>(body: F)
where
    F: FnOnce(&ShellState) -> Result<(), String> + Send + 'static,
{
    thread::spawn(move || {
        let state = crate::state::lock();
        let Some(state) = state.as_ref() else { return };
        if let Err(message) = body(state) {
            files_controller::post_notice(&message);
        }
    });
}

// ---------------------------------------------------------------------------
// Preview / editor / HEX
// ---------------------------------------------------------------------------

/// Load a file for the standalone preview overlay.
pub fn open_preview(path: String) {
    run_background(move |state| {
        let info = build_preview(&path)?;
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_preview(info);
        drop(guard);
        notify_files();
        Ok(())
    });
}

/// Read a file and assemble the preview DTO (text lines or image metadata).
fn build_preview(path: &str) -> Result<PreviewInfo, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    let size = meta.len();
    let bytes = read_capped(path, size)?;
    let kind = kind_for_path(path, &bytes);

    let decoded = decode(&bytes).map_err(|e| e.to_string())?;
    let (lines, truncated) = split_preview_lines(&decoded.text);
    Ok(PreviewInfo {
        path: path.to_owned(),
        name,
        kind,
        size,
        encoding: encoding_label(decoded.encoding),
        lines,
        truncated,
        image_meta: None,
    })
}

/// Open the text editor for `path`, feeding the decoded buffer back.
pub fn open_editor(path: String) {
    run_background(move |state| {
        let entry = file_engine::fs_ops::stat_path(&path).map_err(|e| e.to_string())?;
        let bytes = read_capped(&path, entry.size)?;
        let decoded = decode(&bytes).map_err(|e| e.to_string())?;
        let feed = EditorFeed {
            path: path.clone(),
            text: decoded.text,
            encoding: encoding_label(decoded.encoding),
            newline: line_ending_label(decoded.line_ending),
            modified: false,
            read_only: !entry.writable,
        };
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_editor(feed);
        drop(guard);
        notify_files();
        Ok(())
    });
}

/// Persist the editor buffer. `target_path` empty overwrites the open path.
pub fn save_editor(
    path: String,
    target_path: String,
    text: String,
    encoding: String,
    newline: String,
) {
    run_background(move |_state| {
        let enc = TextEncoding::from_label(&encoding).unwrap_or(TextEncoding::Utf8);
        let ending = parse_line_ending(&newline);
        let bytes = encode(&text, enc, ending, false).map_err(|e| e.to_string())?;
        let target = if target_path.is_empty() {
            path
        } else {
            target_path
        };
        std::fs::write(&target, bytes).map_err(|e| format!("保存失败：{e}"))?;
        Ok(())
    });
}

/// Open the HEX editor and read the first chunk.
pub fn open_hex(path: String) {
    run_background(move |state| {
        let hex = HexFile::open(&path).map_err(|e| e.to_string())?;
        let page = hex.read_page(0, HEX_CHUNK).map_err(|e| e.to_string())?;
        let feed = HexFeed {
            path: path.clone(),
            offset: page.offset,
            bytes: page.bytes,
            total_size: hex.size(),
            modified: false,
        };
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_hex(feed);
        drop(guard);
        notify_files();
        Ok(())
    });
}

/// Persist the HEX working buffer; `target_path` empty overwrites the file.
pub fn save_hex(path: String, target_path: String, bytes: Vec<u8>) {
    run_background(move |_state| {
        let target = if target_path.is_empty() {
            path
        } else {
            target_path
        };
        std::fs::write(&target, bytes).map_err(|e| format!("HEX 保存失败：{e}"))?;
        Ok(())
    });
}

/// Load another HEX chunk at the absolute byte offset.
pub fn request_hex_chunk(path: String, offset: u64) {
    run_background(move |state| {
        let hex = HexFile::open(&path).map_err(|e| e.to_string())?;
        let page = hex
            .read_page(offset, HEX_CHUNK)
            .map_err(|e| e.to_string())?;
        let feed = HexFeed {
            path: path.clone(),
            offset: page.offset,
            bytes: page.bytes,
            total_size: hex.size(),
            modified: false,
        };
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_hex(feed);
        drop(guard);
        notify_files();
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Archive
// ---------------------------------------------------------------------------

/// Enter a virtual archive directory entry.
pub fn archive_enter(archive: String, entry: String) {
    run_background(move |state| {
        let mut stack = state.files.archive_stack();
        stack.push(entry);
        let reader = ArchiveReader::open(&archive).map_err(|e| e.to_string())?;
        let inner = stack.join("/");
        let entries =
            futures::executor::block_on(reader.list_dir(&inner)).map_err(|e| e.to_string())?;
        let ui_entries: Vec<ArchiveEntry> = entries.iter().map(map_archive_entry).collect();
        state.files.set_archive_stack(stack.clone());
        let feed = ArchiveFeed {
            archive,
            dir_stack: stack,
            entries: ui_entries,
        };
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_archive(feed);
        drop(guard);
        notify_files();
        Ok(())
    });
}

/// Extract the selected archive entries to a directory.
pub fn archive_extract(
    archive: String,
    indices: Vec<usize>,
    target_dir: String,
    keep_structure: bool,
) {
    run_background(move |state| {
        let current = current_pane_dir(state, 0);
        let dest = if target_dir.is_empty() {
            current.clone()
        } else {
            target_dir
        };

        let entries = current_archive_entries(state);
        let selected: Vec<String> = if indices.is_empty() {
            entries.iter().map(|e| e.name.clone()).collect()
        } else {
            indices
                .iter()
                .filter_map(|i| entries.get(*i).map(|e| e.name.clone()))
                .collect()
        };
        if selected.is_empty() {
            return Err("未选择要解压的条目".to_owned());
        }

        let reader = ArchiveReader::open(&archive).map_err(|e| e.to_string())?;
        futures::executor::block_on(reader.extract_entries(&selected, &dest))
            .map_err(|e| e.to_string())?;
        let _ = keep_structure;
        files_controller::list_and_feed(state, 0, &current);
        Ok(())
    });
}

/// Preview a single text entry stored inside an archive.
pub fn archive_preview(archive: String, entry: String) {
    run_background(move |state| {
        let stack = state.files.archive_stack();
        let inner = if stack.is_empty() {
            entry.clone()
        } else {
            format!("{}/{}", stack.join("/"), entry)
        };
        let reader = ArchiveReader::open(&archive).map_err(|e| e.to_string())?;
        let bytes =
            futures::executor::block_on(reader.read_entry(&inner)).map_err(|e| e.to_string())?;
        let decoded = decode(&bytes).map_err(|e| e.to_string())?;
        let (lines, truncated) = split_preview_lines(&decoded.text);
        let info = PreviewInfo {
            path: inner.clone(),
            name: entry,
            kind: FileKind::Doc,
            size: bytes.len() as u64,
            encoding: encoding_label(decoded.encoding),
            lines,
            truncated,
            image_meta: None,
        };
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_preview(info);
        drop(guard);
        notify_files();
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Toolchain
// ---------------------------------------------------------------------------

/// Run one APK / development toolchain operation.
pub fn toolchain_run(
    op: ToolchainOp,
    target: Option<String>,
    clone_label: Option<String>,
    clone_suffix: Option<String>,
) {
    run_background(move |state| {
        let shell = match state.files.shell() {
            Some(shell) => shell,
            None => return Err("Shell 运行器不可用，无法执行工具链命令".to_owned()),
        };

        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        let runner = ToolchainRunner::new(shell.clone());
        let pipeline = ApktoolPipeline::new(runner.clone());

        // Refresh the tool availability list whenever the workbench is driven.
        if let Ok(statuses) = runtime.block_on(runner.detect_environment()) {
            let tools = statuses.into_iter().map(map_tool_status).collect();
            let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
            guard.set_files_toolchain(tools);
            drop(guard);
        }

        match op {
            ToolchainOp::DecompileJadx => {
                let apk = target.ok_or_else(|| "缺少 APK 路径".to_owned())?;
                let out_dir = work_dir(&apk, None);
                let opts = JadxOpts::default();
                let args = build_jadx_command(&apk, &out_dir, &opts);
                let outcome = runtime
                    .block_on(runner.run("jadx", &args, None, Some(300)))
                    .map_err(|e| e.to_string())?;
                let progress = parse_jadx_progress(&outcome.raw_log);
                if !outcome.success {
                    return Err(format!("JADX 反编译失败：{}", outcome.raw_log));
                }
                let feed = JadxFeed {
                    root: walk_tree(&out_dir),
                    open_file: None,
                };
                let _ = progress;
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_files_jadx(feed);
                drop(guard);
                notify_files();
                Ok(())
            }
            ToolchainOp::ApktoolUnpack => {
                let apk = target.ok_or_else(|| "缺少 APK 路径".to_owned())?;
                let out_dir = work_dir(&apk, None);
                let outcome = runtime
                    .block_on(pipeline.decode(&apk, &out_dir))
                    .map_err(|e| e.to_string())?;
                if !outcome.success {
                    return Err(format!("apktool 解包失败：{}", outcome.raw_log));
                }
                let feed = JadxFeed {
                    root: walk_tree(&out_dir),
                    open_file: None,
                };
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_files_jadx(feed);
                drop(guard);
                notify_files();
                Ok(())
            }
            ToolchainOp::Rebuild => {
                let project = target.ok_or_else(|| "缺少工程目录".to_owned())?;
                let out_apk = Path::new(&project)
                    .join("dist")
                    .join("rebuilt.apk")
                    .to_string_lossy()
                    .into_owned();
                let outcome = runtime
                    .block_on(pipeline.build(&project, &out_apk))
                    .map_err(|e| e.to_string())?;
                if !outcome.success {
                    return Err(format!("回编译失败：{}", outcome.raw_log));
                }
                Ok(())
            }
            ToolchainOp::Sign => {
                Err("签名缺少可用的密钥库配置，请先在工程中准备 keystore".to_owned())
            }
            ToolchainOp::CloneApp => {
                let project = target.ok_or_else(|| "缺少工程目录".to_owned())?;
                let new_package = clone_suffix
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "com.cloned.app".to_owned());
                clone_package(&project, &new_package).map_err(|e| e.to_string())?;
                let _ = clone_label;
                Ok(())
            }
            ToolchainOp::ExtractApk => {
                Err("提取已安装应用 APK 需要系统包管理器桥接，当前宿主未提供该接口".to_owned())
            }
            ToolchainOp::ViewTree => {
                let file_path = target.ok_or_else(|| "缺少源码文件路径".to_owned())?;
                let parent = Path::new(&file_path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file_path.clone());
                let content = std::fs::read_to_string(&file_path).unwrap_or_default();
                let name = Path::new(&file_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file_path.clone());
                let open_file = Some(JadxFile {
                    name,
                    path: file_path.clone(),
                    content,
                });
                let feed = JadxFeed {
                    root: walk_tree(&parent),
                    open_file,
                };
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_files_jadx(feed);
                drop(guard);
                notify_files();
                Ok(())
            }
            ToolchainOp::InspectApp => {
                let apk = target.ok_or_else(|| "缺少 APK 路径".to_owned())?;
                let info = parse_apk(&apk).map_err(|e| e.to_string())?;
                let mapped = map_apk_info(&apk, &info);
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_files_apk_info(mapped);
                drop(guard);
                notify_files();
                Ok(())
            }
        }
    });
}

/// One-click install a missing Termux package, then refresh the tool list.
pub fn toolchain_install(tool: String) {
    run_background(move |state| {
        let shell = match state.files.shell() {
            Some(shell) => shell,
            None => return Err("Shell 运行器不可用".to_owned()),
        };
        if tool.is_empty() {
            return Err("缺少要安装的包名".to_owned());
        }
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        let runner = ToolchainRunner::new(shell.clone());
        let install_cmd = format!("pkg install -y {tool}");
        let outcome = runtime
            .block_on(runner.run_raw(&install_cmd, None, Some(600)))
            .map_err(|e| e.to_string())?;
        if !outcome.success {
            return Err(format!("安装 {tool} 失败：{}", outcome.raw_log));
        }
        if let Ok(statuses) = runtime.block_on(runner.detect_environment()) {
            let tools = statuses.into_iter().map(map_tool_status).collect();
            let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
            guard.set_files_toolchain(tools);
            drop(guard);
            notify_files();
        }
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Task center
// ---------------------------------------------------------------------------

/// Pause / resume / cancel a background task.
pub fn task_control(task_id: String, op: TaskOp) {
    run_background(move |state| {
        let Some(task) = state.files.task(&task_id) else {
            return Err("任务不存在或已完成".to_owned());
        };
        match op {
            TaskOp::Pause => task.handle.pause(),
            TaskOp::Resume => task.handle.resume(),
            TaskOp::Cancel => task.handle.cancel(),
        }
        let views = state.files.task_views();
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_tasks(views);
        drop(guard);
        notify_files();
        Ok(())
    });
}

/// Refresh the detail view for a task (detail line lives on the task snapshot).
pub fn task_details(task_id: String) {
    run_background(move |state| {
        let views = state.files.task_views();
        let _ = task_id;
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_tasks(views);
        drop(guard);
        notify_files();
        Ok(())
    });
}

/// Remove every finished task from the task center.
pub fn task_clear_done() {
    run_background(move |state| {
        state.files.clear_done();
        let views = state.files.task_views();
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_tasks(views);
        drop(guard);
        notify_files();
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Conflicts
// ---------------------------------------------------------------------------

/// Record the user's conflict decision and release the parked worker.
pub fn conflict_resolve(
    conflict_id: String,
    decision: ui_pages::ConflictDecision,
    apply_to_all: bool,
) {
    let engine = crate::files_logic::engine_decision(decision);
    run_background(move |state| {
        state.files.resolve_conflict(&conflict_id, engine);
        let _ = apply_to_all;
        state.files.drop_conflict(&conflict_id);
        let views = state.files.task_views();
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_tasks(views);
        guard.set_files_conflict(None);
        drop(guard);
        notify_files();
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Trash
// ---------------------------------------------------------------------------

/// Restore / permanently delete trash entries, or empty the trash store.
pub fn trash_op(op: TrashOp, indices: Vec<usize>) {
    run_background(move |state| {
        match op {
            TrashOp::Empty => {
                clear_trash().map_err(|e| e.to_string())?;
            }
            TrashOp::Restore | TrashOp::PermanentDelete => {
                let ui_entries = current_trash_entries(state);
                let engine_entries =
                    file_engine::fs_ops::list_trash().map_err(|e| e.to_string())?;
                let ids: Vec<String> = indices
                    .iter()
                    .filter_map(|i| ui_entries.get(*i))
                    .filter_map(|ui| {
                        engine_entries
                            .iter()
                            .find(|e| e.original_path == ui.original_path && e.name == ui.name)
                    })
                    .map(|e| e.id.clone())
                    .collect();
                if ids.is_empty() {
                    return Err("回收站条目不存在".to_owned());
                }
                match op {
                    TrashOp::Restore => {
                        for id in &ids {
                            restore(id).map_err(|e| e.to_string())?;
                        }
                    }
                    TrashOp::PermanentDelete => {
                        permanent_delete_trash(&ids).map_err(|e| e.to_string())?;
                    }
                    TrashOp::Empty => {}
                }
            }
        }
        refresh_trash(state);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Batch rename
// ---------------------------------------------------------------------------

/// Preview and commit the batch rename rule against the active pane directory.
pub fn rename_execute(rule: RenameRule) {
    run_background(move |state| {
        let dir = current_pane_dir(state, 0);
        let entries = list_dir(&dir, Default::default(), true).map_err(|e| e.to_string())?;
        let engine_rule = engine_rule(&rule);
        let existing: std::collections::HashSet<String> =
            entries.iter().map(|e| e.name.clone()).collect();
        let previews = file_engine::fs_ops::preview(&entries, &engine_rule, &existing)
            .map_err(|e| e.to_string())?;
        let report = file_engine::fs_ops::apply(&dir, &previews).map_err(|e| e.to_string())?;
        let ui_previews: Vec<ui_pages::RenamePreview> =
            previews.iter().map(map_rename_preview).collect();
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_rename(rule, ui_previews);
        drop(guard);
        files_controller::list_and_feed(state, 0, &dir);
        tracing::debug!(target: "android_shell", renamed = report.renamed, skipped = report.skipped);
        Ok(())
    });
}

/// Cancel the rename panel; nothing is committed.
pub fn rename_cancel() {
    // The overlay already closes on the UI side; no registry state to reset.
}

// ---------------------------------------------------------------------------
// Cross-pane transfer
// ---------------------------------------------------------------------------

/// Copy / move the source pane selection into the opposite pane.
pub fn transfer_across_panes(pane: usize, indices: Vec<usize>, op: TransferOp) {
    run_background(move |state| {
        let selected = files_controller::selected_paths(state, pane, &indices);
        if selected.is_empty() {
            return Ok(());
        }
        let target_dir = files_controller::pane_dir(state, 1 - pane);
        let handle = TaskHandle::new();
        let task_id = state.files.register_task(
            match op {
                TransferOp::Copy => "跨栏复制".to_owned(),
                TransferOp::Move => "跨栏移动".to_owned(),
            },
            match op {
                TransferOp::Copy => "复制".to_owned(),
                TransferOp::Move => "移动".to_owned(),
            },
            handle.clone(),
        );

        let shared = state.files.clone();
        let target_dir_clone = target_dir.clone();
        let result = (|| -> Result<(), String> {
            for src in &selected {
                let progress = |p: file_engine::fs_ops::Progress| {
                    shared.update_task(&task_id, p.total as f32, &p.current_file, p.speed_bps);
                };
                let on_conflict = |info: &file_engine::fs_ops::ConflictInfo| {
                    let conflict_id = shared.register_conflict();
                    publish_conflict(state, &conflict_id, info);
                    Ok(shared.wait_conflict(&conflict_id))
                };
                let outcome = match op {
                    TransferOp::Copy => copy_path(
                        src,
                        &target_dir_clone,
                        ConflictPolicy::Ask,
                        &handle,
                        progress,
                        on_conflict,
                    ),
                    TransferOp::Move => move_path(
                        src,
                        &target_dir_clone,
                        ConflictPolicy::Ask,
                        &handle,
                        progress,
                        on_conflict,
                    ),
                };
                outcome.map_err(|e| e.to_string())?;
            }
            Ok(())
        })();

        match result {
            Ok(()) => {
                state
                    .files
                    .finish_task(&task_id, ui_pages::TaskStatus::Done, "完成".to_owned());
            }
            Err(message) => {
                state
                    .files
                    .finish_task(&task_id, ui_pages::TaskStatus::Failed, message.clone());
                return Err(message);
            }
        }
        files_controller::list_and_feed(state, pane, &files_controller::pane_dir(state, pane));
        files_controller::list_and_feed(state, 1 - pane, &target_dir);
        let views = state.files.task_views();
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_tasks(views);
        drop(guard);
        notify_files();
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Agent attachment / channel
// ---------------------------------------------------------------------------

/// Insert a path as an attachment chip into the agent input bar.
pub fn insert_attachment(path: String) {
    run_background(move |state| {
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.add_agent_attachment(path);
        drop(guard);
        Ok(())
    });
}

/// Re-probe the Root / Shizuku channel and feed the status card.
pub fn channel_reprobe() {
    run_background(move |state| {
        let detection = detect_local();
        let info = map_channel(&detection);
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_files_channel(info);
        drop(guard);
        notify_files();
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Read at most [`TEXT_BYTE_CAP`] bytes from a file.
fn read_capped(path: &str, size: u64) -> Result<Vec<u8>, String> {
    let limit = size.min(TEXT_BYTE_CAP);
    let mut file = std::fs::File::open(path).map_err(|e| format!("无法打开文件：{e}"))?;
    let mut buf = Vec::with_capacity(limit as usize);
    std::io::Read::take(&mut file, limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取失败：{e}"))?;
    Ok(buf)
}

/// Classify a file by extension and content sniffing.
fn kind_for_path(path: &str, bytes: &[u8]) -> FileKind {
    let kind = files_controller::kind_for_path(path);
    if kind == FileKind::Other && bytes.starts_with(b"PK") {
        FileKind::Archive
    } else {
        kind
    }
}

fn current_pane_dir(state: &ShellState, pane: usize) -> String {
    files_controller::pane_dir(state, pane)
}

fn current_archive_entries(state: &ShellState) -> Vec<ArchiveEntry> {
    let guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    match guard.files().overlay().current() {
        Some(FilesOverlayKind::Archive(feed)) => feed.entries.clone(),
        _ => Vec::new(),
    }
}

fn current_trash_entries(state: &ShellState) -> Vec<TrashEntry> {
    let guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    match guard.files().overlay().current() {
        Some(FilesOverlayKind::Trash(entries)) => entries.clone(),
        _ => Vec::new(),
    }
}

fn publish_conflict(
    state: &ShellState,
    conflict_id: &str,
    info: &file_engine::fs_ops::ConflictInfo,
) {
    let ui = ConflictInfo {
        id: conflict_id.to_owned(),
        source_name: Path::new(&info.src)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| info.src.clone()),
        source_size: info.src_size,
        target_name: Path::new(&info.dest)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| info.dest.clone()),
        target_size: info.dest_size,
        apply_to_all: false,
    };
    let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    guard.set_files_conflict(Some(ui));
    drop(guard);
    notify_files();
}

/// Feed the trash overlay from the engine trash store.
fn refresh_trash(state: &ShellState) {
    let entries = file_engine::fs_ops::list_trash().unwrap_or_default();
    let ui_entries: Vec<TrashEntry> = entries.iter().map(map_trash_entry).collect();
    let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    guard.set_files_trash(ui_entries);
    drop(guard);
    notify_files();
}

/// Map a toolchain status onto the overlay tool DTO.
fn map_tool_status(status: file_engine::toolchain::ToolStatus) -> ToolchainTool {
    ToolchainTool {
        name: status.kind.label().to_owned(),
        installed: status.available,
        version: status.version.unwrap_or_default(),
        install_package: status.hint.package,
    }
}

/// Map the engine APK summary onto the overlay DTO.
fn map_apk_info(path: &str, info: &file_engine::toolchain::ApkInfo) -> ui_pages::ApkInfo {
    let signatures: Vec<String> = info
        .sign_v1
        .as_ref()
        .map(|s| {
            vec![
                format!("SHA1: {}", s.sha1),
                format!("SHA256: {}", s.sha256),
                s.issuer.clone().unwrap_or_default(),
            ]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect()
        })
        .unwrap_or_default();
    let mut components: Vec<String> = Vec::new();
    components.extend(info.activities.iter().map(|a| format!("activity: {a}")));
    components.extend(info.services.iter().map(|s| format!("service: {s}")));
    components.extend(info.receivers.iter().map(|r| format!("receiver: {r}")));
    components.extend(info.providers.iter().map(|p| format!("provider: {p}")));
    ui_pages::ApkInfo {
        path: path.to_owned(),
        package: info.package.clone().unwrap_or_default(),
        version_name: info.version_name.clone().unwrap_or_default(),
        version_code: info.version_code.map(|c| c.to_string()).unwrap_or_default(),
        min_sdk: info.min_sdk.map(|s| s.to_string()).unwrap_or_default(),
        target_sdk: info.target_sdk.map(|s| s.to_string()).unwrap_or_default(),
        size: 0,
        permissions: info.permissions.clone(),
        signatures,
        abis: info.abi_dependencies.clone(),
        components,
    }
}

/// Walk a directory into a JADX source tree, skipping hidden entries.
fn walk_tree(dir: &str) -> Vec<JadxNode> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nodes: Vec<(String, PathBuf, bool, Option<String>)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let is_dir = path.is_dir();
            let file_path = if is_dir {
                None
            } else {
                Some(path.to_string_lossy().into_owned())
            };
            (name, path, is_dir, file_path)
        })
        .collect();
    nodes.sort_by(|a, b| a.0.cmp(&b.0));
    nodes
        .into_iter()
        .map(|(name, path, is_dir, file_path)| {
            let children = if is_dir {
                walk_tree(path.to_str().unwrap_or_default())
            } else {
                Vec::new()
            };
            JadxNode {
                name,
                is_dir,
                children,
                file_path,
            }
        })
        .collect()
}

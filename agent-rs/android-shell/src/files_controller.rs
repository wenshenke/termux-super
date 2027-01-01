//! File-manager (screen 3) controller: directory listing, navigation and the
//! first cut of batch operations. All filesystem IO happens on the caller's
//! background thread; the [`UiApp`] is only touched under its mutex for the
//! state update.

use std::path::{Path, PathBuf};

use agent_protocol::{AgentCommand, AgentEvent, AgentEventPayload, NoticeLevel};
use bridge_api::terminal::TerminalSessionInfo;
use file_engine::fs_ops::entry::{EntryKind as EngineKind, FileEntry as EngineEntry};
use file_engine::fs_ops::{
    copy_path, list_dir, move_path, new_dir, new_file, trash_paths, unique_dest_name,
    ConflictPolicy, TaskHandle,
};
use ui_pages::{FileEntry, FileKind, FilesOp, QuickLink};

use crate::dispatch;
use crate::state::{self, ShellPaths, ShellState};

const PAGE_FILES: i32 = 3;

/// One background files action to run off the UI thread.
pub enum FilesTask {
    Navigate {
        pane: usize,
        path: String,
    },
    Operation {
        pane: usize,
        op: FilesOp,
        indices: Vec<usize>,
    },
}

/// Run a files task: filesystem IO first, then a guarded UiApp update.
pub fn run_task(state: &ShellState, task: FilesTask) {
    match task {
        FilesTask::Navigate { pane, path } => navigate(state, pane, &path),
        FilesTask::Operation { pane, op, indices } => operate(state, pane, op, &indices),
    }
}

/// Resolve an (possibly relative) path against the home directory.
pub fn resolve_path(input: &str, home: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return home.to_owned();
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        trimmed.to_owned()
    } else {
        Path::new(home).join(trimmed).to_string_lossy().into_owned()
    }
}

/// Split an absolute path into breadcrumb segments.
pub fn breadcrumb(path: &str) -> Vec<String> {
    let p = Path::new(path);
    let mut segments = Vec::new();
    for component in p.components() {
        use std::path::Component::*;
        match component {
            RootDir => segments.push("/".to_owned()),
            Normal(part) => segments.push(part.to_string_lossy().into_owned()),
            Prefix(part) => segments.push(part.as_os_str().to_string_lossy().into_owned()),
            CurDir | ParentDir => continue,
        }
    }
    if segments.is_empty() {
        segments.push("/".to_owned());
    }
    segments
}

/// Convert a file-engine entry into the UI entry model.
pub fn engine_to_ui(entry: &EngineEntry) -> FileEntry {
    let kind = match entry.kind {
        EngineKind::Dir => FileKind::Folder,
        EngineKind::Symlink => FileKind::Link,
        EngineKind::Other => FileKind::Other,
        EngineKind::File => kind_for_path(&entry.name),
    };
    FileEntry {
        name: entry.name.clone(),
        kind,
        size: entry.size,
        modified: entry.modified.unwrap_or(0) as i64 * 1000,
        perms: entry.mode_str(),
        is_link: entry.kind == EngineKind::Symlink,
        link_target: entry.symlink_target.clone(),
    }
}

/// Classify a file name into the UI file kind.
pub(crate) fn kind_for_path(name: &str) -> FileKind {
    let lower = name.to_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    match ext {
        "apk" => FileKind::Apk,
        "zip" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "rar" => FileKind::Archive,
        "rs" | "rsi" | "ts" | "js" | "tsx" | "jsx" | "java" | "kotlin" | "c" | "h" | "cpp"
        | "cc" | "py" | "sh" | "toml" | "json" | "xml" | "html" | "css" | "yml" | "yaml" => {
            FileKind::Code
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => FileKind::Image,
        "mp3" | "wav" | "ogg" | "flac" | "m4a" => FileKind::Audio,
        "mp4" | "webm" | "mkv" | "avi" => FileKind::Video,
        "db" | "sqlite" | "sqlite3" => FileKind::Database,
        "pdf" | "doc" | "docx" | "md" | "txt" | "ppt" | "pptx" | "xls" | "xlsx" => FileKind::Doc,
        "so" | "elf" | "exe" => FileKind::Executable,
        _ => FileKind::Other,
    }
}

/// List `path` and feed the result into the given pane.
pub fn list_and_feed(state: &ShellState, pane: usize, abs_path: &str) {
    let entries = match list_dir(abs_path, Default::default(), true) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::warn!(target: "android_shell", path = abs_path, "list dir failed: {err}");
            post_notice(&format!("无法读取目录：{abs_path}"));
            Vec::new()
        }
    };
    let ui_entries: Vec<FileEntry> = entries.iter().map(engine_to_ui).collect();
    let segments = breadcrumb(abs_path);
    let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    guard.files_clear_selection(pane);
    guard.set_files_entries(pane, segments, ui_entries);
    drop(guard);
    dispatch::notify_page(PAGE_FILES);
}

/// Navigate a pane to the given path (absolute or relative to home).
pub fn navigate(state: &ShellState, pane: usize, path: &str) {
    let abs = resolve_path(path, &state.paths.home_dir.to_string_lossy());
    list_and_feed(state, pane, &abs);
}

/// Compute the current absolute path of a pane.
pub(crate) fn pane_dir(state: &ShellState, pane: usize) -> String {
    pane_path(state, pane)
}

fn pane_path(state: &ShellState, pane: usize) -> String {
    let guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    let segments = guard
        .files()
        .pane(pane)
        .map(|p| p.path.clone())
        .unwrap_or_default();
    if segments.is_empty() {
        return state.paths.home_dir.to_string_lossy().into_owned();
    }
    reconstruct_path(&segments)
}

fn reconstruct_path(segments: &[String]) -> String {
    if segments.first().map(|s| s.as_str()) == Some("/") {
        let rest: PathBuf = segments[1..].iter().collect::<PathBuf>();
        Path::new("/").join(rest).to_string_lossy().into_owned()
    } else {
        segments
            .iter()
            .collect::<PathBuf>()
            .to_string_lossy()
            .into_owned()
    }
}

fn operate(state: &ShellState, pane: usize, op: FilesOp, indices: &[usize]) {
    let current_dir = pane_path(state, pane);
    let selected = selected_paths(state, pane, indices);
    match op {
        FilesOp::Open => {
            if let Some(first) = selected.first() {
                let meta = std::fs::symlink_metadata(first);
                match meta {
                    Ok(meta) if meta.is_dir() => navigate(state, pane, first),
                    Ok(_) => crate::files_service::open_preview(first.clone()),
                    Err(_) => post_notice("条目已不存在"),
                }
            }
        }
        FilesOp::Delete => {
            if selected.is_empty() {
                return;
            }
            let handle = TaskHandle::new();
            match trash_paths(&selected, &handle) {
                Ok(report) => {
                    tracing::debug!(target: "android_shell", trashed = report.trashed, missing = report.missing);
                    list_and_feed(state, pane, &current_dir);
                }
                Err(err) => post_notice(&format!("删除失败：{err}")),
            }
        }
        FilesOp::NewFolder => create_entry(state, pane, &current_dir, true),
        FilesOp::NewFile => create_entry(state, pane, &current_dir, false),
        FilesOp::Copy | FilesOp::Move => {
            if selected.is_empty() {
                return;
            }
            let target_dir = other_pane_dir(state, pane);
            let result = if op == FilesOp::Copy {
                copy_all(&selected, &target_dir)
            } else {
                move_all(&selected, &target_dir)
            };
            match result {
                Ok(()) => {
                    list_and_feed(state, pane, &current_dir);
                    list_and_feed(state, other_pane(state, pane), &target_dir);
                }
                Err(err) => post_notice(&format!("操作失败：{err}")),
            }
        }
        FilesOp::HandToAgent => {
            if let Some(handle) = state.handle.clone() {
                let text = if selected.is_empty() {
                    String::new()
                } else {
                    format!("请查看以下文件：{}", selected.join(", "))
                };
                if !text.is_empty() {
                    handle.send_command_blocking(AgentCommand::Prompt {
                        text,
                        images: Vec::new(),
                        cwd: None,
                    });
                }
            }
        }
        FilesOp::SelectAll => {
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .files_select_all(pane);
            dispatch::notify_page(PAGE_FILES);
        }
        FilesOp::InvertSelection => {
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .files_invert_selection(pane);
            dispatch::notify_page(PAGE_FILES);
        }
        FilesOp::Properties => {
            if let Some(first) = selected.first() {
                let kind = kind_for_path(first);
                if kind == FileKind::Apk {
                    crate::files_service::toolchain_run(
                        ui_pages::ToolchainOp::InspectApp,
                        Some(first.clone()),
                        None,
                        None,
                    );
                } else {
                    post_notice("该条目暂无可展示的属性信息");
                }
            }
        }
        FilesOp::Rename | FilesOp::Compress | FilesOp::Share | FilesOp::NewLink => {
            post_notice("该操作需要后续 UI 交互，暂未提供")
        }
    }
}

pub(crate) fn selected_paths(state: &ShellState, pane: usize, indices: &[usize]) -> Vec<String> {
    let guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = guard.files().pane(pane) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &index in indices {
        let Some(entry) = p.entries.get(index) else {
            continue;
        };
        let path = PathBuf::from(reconstruct_path(&p.path)).join(&entry.name);
        out.push(path.to_string_lossy().into_owned());
    }
    out
}

fn create_entry(state: &ShellState, pane: usize, current_dir: &str, is_dir: bool) {
    let name = unique_dest_name(
        Path::new(current_dir),
        if is_dir {
            "新建文件夹"
        } else {
            "新文件"
        },
    );
    let target = Path::new(current_dir).join(&name);
    let result = if is_dir {
        new_dir(&target.to_string_lossy())
    } else {
        new_file(&target.to_string_lossy())
    };
    match result {
        Ok(_) => list_and_feed(state, pane, current_dir),
        Err(err) => post_notice(&format!("创建失败：{err}")),
    }
}

fn other_pane(_state: &ShellState, pane: usize) -> usize {
    1 - pane
}

fn other_pane_dir(state: &ShellState, pane: usize) -> String {
    pane_path(state, other_pane(state, pane))
}

fn copy_all(srcs: &[String], target_dir: &str) -> Result<(), String> {
    let handle = TaskHandle::new();
    for src in srcs {
        copy_path(
            src,
            target_dir,
            ConflictPolicy::Skip,
            &handle,
            |_| {},
            |_| Err(file_engine::error::FileEngineError::Cancelled),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn move_all(srcs: &[String], target_dir: &str) -> Result<(), String> {
    let handle = TaskHandle::new();
    for src in srcs {
        move_path(
            src,
            target_dir,
            ConflictPolicy::Skip,
            &handle,
            |_| {},
            |_| Err(file_engine::error::FileEngineError::Cancelled),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Push a lightweight notice onto the Agent page timeline.
pub fn post_notice(text: &str) {
    let state = state::lock();
    let Some(state) = state.as_ref() else { return };
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let event = AgentEvent {
        seq: u64::MAX,
        session_id: "shell".to_owned(),
        timestamp,
        payload: AgentEventPayload::ExtensionUiNotice {
            source: "shell".to_owned(),
            text: text.to_owned(),
            level: NoticeLevel::Info,
        },
    };
    let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    let _ = guard.apply_event(event);
    drop(guard);
    dispatch::notify_page(1);
}

/// Build the initial quick-link list from the host directories.
pub fn quick_links(paths: &ShellPaths) -> Vec<QuickLink> {
    let mut links = Vec::new();
    let candidates = [
        ("Termux Home", paths.home_dir.to_string_lossy().into_owned()),
        (
            "Termux usr",
            paths.prefix_dir.to_string_lossy().into_owned(),
        ),
        ("内部存储", "/sdcard".to_owned()),
        ("根目录", "/".to_owned()),
        (
            "Agent 工作区",
            paths
                .home_dir
                .join(".pi-agent")
                .to_string_lossy()
                .into_owned(),
        ),
    ];
    for (label, path) in candidates {
        if Path::new(&path).exists() {
            links.push(QuickLink {
                label: label.to_owned(),
                path,
            });
        }
    }
    links
}

/// Re-exported for the terminal cache refresh (avoids a second import in dispatch).
pub fn cache_terminal(state: &ShellState, sessions: Vec<TerminalSessionInfo>) {
    *state
        .terminal_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = sessions;
}

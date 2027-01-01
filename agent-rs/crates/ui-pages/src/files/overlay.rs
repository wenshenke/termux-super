//! File-manager overlay state machine.
//!
//! A [`FilesOverlay`] stacks the full-screen subviews opened on top of the main
//! dual-pane surface: preview, editors, archive browser, toolchain workbench,
//! task center, conflict panel, trash and batch rename. The stack gives level
//! by level back navigation: each system back press pops the topmost overlay.

use ui_core::TextEditorState;

use super::editor::EditorState;
use super::hex::HexState;
use super::models::*;
use crate::action::{ConflictDecision, ToolchainOp};

/// One open overlay subview and its host-fed data / local state.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, PartialEq, Debug)]
pub enum FilesOverlayKind {
    Preview(PreviewInfo),
    Editor(EditorState),
    Hex(HexState),
    Archive(ArchiveFeed),
    ApkInfo(ApkInfo),
    Toolchain(Vec<ToolchainTool>),
    Apps(Vec<AppEntry>),
    Jadx(JadxFeed),
    Tasks(Vec<TaskView>),
    Conflict(ConflictInfo),
    Trash(Vec<TrashEntry>),
    Rename(RenameState),
    Channel(ChannelInfo),
}

/// Stack of open overlay subviews.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FilesOverlay {
    stack: Vec<FilesOverlayKind>,
}

impl FilesOverlay {
    /// Open a subview, pushing it on top of the current stack.
    pub fn open(&mut self, kind: FilesOverlayKind) {
        self.stack.push(kind);
    }

    /// Replace the topmost subview when it is the same variant, otherwise push.
    /// Used by host feeds that refresh the currently open subview.
    pub fn set_or_open(&mut self, kind: FilesOverlayKind) {
        if let Some(top) = self.stack.last_mut() {
            if variant_matches(top, &kind) {
                *top = kind;
                return;
            }
        }
        self.stack.push(kind);
    }

    /// Pop the topmost subview. Returns `false` when the stack was empty.
    pub fn pop(&mut self) -> bool {
        self.stack.pop().is_some()
    }

    /// Drop every open subview.
    pub fn clear(&mut self) {
        self.stack.clear();
    }

    /// Whether no overlay subview is open.
    pub fn is_none(&self) -> bool {
        self.stack.is_empty()
    }

    /// Topmost subview, if any.
    pub fn current(&self) -> Option<&FilesOverlayKind> {
        self.stack.last()
    }

    /// Mutable access to the topmost subview.
    pub fn current_mut(&mut self) -> Option<&mut FilesOverlayKind> {
        self.stack.last_mut()
    }

    /// Depth of the open overlay stack.
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Human-readable top bar title for the current subview.
    pub fn title(&self) -> String {
        match self.current() {
            Some(FilesOverlayKind::Preview(p)) => p.name.clone(),
            Some(FilesOverlayKind::Editor(e)) => e.feed.path.clone(),
            Some(FilesOverlayKind::Hex(h)) => h.feed.path.clone(),
            Some(FilesOverlayKind::Archive(a)) => a.archive.clone(),
            Some(FilesOverlayKind::ApkInfo(_)) => "APK 信息".to_string(),
            Some(FilesOverlayKind::Toolchain(_)) => "工具箱".to_string(),
            Some(FilesOverlayKind::Apps(_)) => "已安装应用".to_string(),
            Some(FilesOverlayKind::Jadx(_)) => "源码浏览".to_string(),
            Some(FilesOverlayKind::Tasks(_)) => "任务中心".to_string(),
            Some(FilesOverlayKind::Conflict(_)) => "冲突处理".to_string(),
            Some(FilesOverlayKind::Trash(_)) => "回收站".to_string(),
            Some(FilesOverlayKind::Rename(_)) => "批量重命名".to_string(),
            Some(FilesOverlayKind::Channel(_)) => "权限通道".to_string(),
            None => String::new(),
        }
    }
}

/// Focusable text fields inside the batch-rename panel.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct RenameState {
    pub rule: RenameRule,
    pub previews: Vec<RenamePreview>,
    pub focus: RenameField,
    pub find: TextEditorState,
    pub replacement: TextEditorState,
    pub sequence: TextEditorState,
}

impl RenameState {
    /// Build the rename panel from the host rule and before/after previews.
    pub fn from_feed(rule: RenameRule, previews: Vec<RenamePreview>) -> Self {
        let mut find = TextEditorState::new();
        let mut replacement = TextEditorState::new();
        let mut sequence = TextEditorState::new();
        find.set_text(rule.find.clone(), 0);
        replacement.set_text(rule.replacement.clone(), 0);
        sequence.set_text(rule.sequence_template.clone(), 0);
        RenameState {
            rule,
            previews,
            focus: RenameField::Find,
            find,
            replacement,
            sequence,
        }
    }

    /// Borrow the focused field editor.
    pub fn active_editor(&mut self) -> Option<&mut TextEditorState> {
        Some(match self.focus {
            RenameField::Find => &mut self.find,
            RenameField::Replacement => &mut self.replacement,
            RenameField::Sequence => &mut self.sequence,
        })
    }

    /// Read-only view of the focused field editor.
    pub fn active_editor_text(&self) -> Option<&TextEditorState> {
        Some(match self.focus {
            RenameField::Find => &self.find,
            RenameField::Replacement => &self.replacement,
            RenameField::Sequence => &self.sequence,
        })
    }

    /// Sync the typed field texts back into the rule (for the execute action).
    pub fn rule(&self) -> RenameRule {
        RenameRule {
            find: self.find.text().trim().to_string(),
            replacement: self.replacement.text().to_string(),
            regex: self.rule.regex,
            sequence_template: self.sequence.text().trim().to_string(),
            case: self.rule.case,
        }
    }
}

/// Tap target registered by an overlay subview during drawing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FilesOverlayHit {
    /// Close the current overlay (system back / close button).
    Back,

    // ---- File preview -------------------------------------------------------
    OpenInEditor,
    OpenInHex,
    HandToAgent,
    Share,

    // ---- Text editor --------------------------------------------------------
    EditorUndo,
    EditorRedo,
    EditorFind,
    EditorReplace,
    EditorReplaceAll,
    EditorGoto,
    EditorSave,
    EditorSaveAs,
    /// Insert one of the auxiliary symbols into the main buffer.
    EditorInsertSymbol(String),
    EditorTab,
    EditorLeft,
    EditorRight,
    EditorHome,
    EditorEnd,
    EditorFocusField(EditorFocusProxy),

    // ---- HEX editor ---------------------------------------------------------
    HexSave,
    HexSaveAs,
    HexJump,
    HexSearch,
    HexNext,
    /// Select the byte at working-buffer index.
    HexCell {
        index: usize,
    },

    // ---- Archive browser -----------------------------------------------------
    ArchiveEntryOpen {
        index: usize,
    },
    ArchiveBack,
    ArchiveExtract,
    ArchiveExtractHere,
    ArchivePreviewEntry {
        index: usize,
    },

    // ---- Toolchain workbench -------------------------------------------------
    ToolRun {
        op: ToolchainOp,
    },
    ToolInstall {
        index: usize,
    },

    // ---- Installed apps -------------------------------------------------------
    AppOpen {
        index: usize,
    },
    AppExtract {
        index: usize,
    },

    // ---- JADX source tree ----------------------------------------------------
    JadxToggle {
        index: usize,
    },
    JadxFileOpen {
        index: usize,
    },
    JadxCopy,

    // ---- Task center ----------------------------------------------------------
    TaskPause {
        id: String,
    },
    TaskResume {
        id: String,
    },
    TaskCancel {
        id: String,
    },
    TaskDetails {
        id: String,
    },
    TaskClearDone,

    // ---- Conflict panel -------------------------------------------------------
    ConflictDecision(ConflictDecision),
    ConflictApplyAll,

    // ---- Trash ----------------------------------------------------------------
    TrashEntryToggle {
        index: usize,
    },
    TrashRestore,
    TrashPermanent,
    TrashEmpty,

    // ---- Batch rename ---------------------------------------------------------
    RenameFocus(RenameField),
    RenameToggleRegex,
    RenameCase(CaseRule),
    RenameExecute,
    RenameCancel,

    // ---- Channel guide --------------------------------------------------------
    ChannelRetry,
}

/// Proxy for the editor focus field, kept separate so the hit enum stays
/// `Eq` (the real [`super::editor::EditorFocus`] is already `Eq`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorFocusProxy {
    Main,
    Find,
    Replace,
    Goto,
}

impl From<EditorFocusProxy> for super::editor::EditorFocus {
    fn from(proxy: EditorFocusProxy) -> Self {
        match proxy {
            EditorFocusProxy::Main => super::editor::EditorFocus::Main,
            EditorFocusProxy::Find => super::editor::EditorFocus::Find,
            EditorFocusProxy::Replace => super::editor::EditorFocus::Replace,
            EditorFocusProxy::Goto => super::editor::EditorFocus::Goto,
        }
    }
}

/// Whether two overlay kinds are the same variant (data ignored).
fn variant_matches(a: &FilesOverlayKind, b: &FilesOverlayKind) -> bool {
    matches!(
        (a, b),
        (FilesOverlayKind::Preview(_), FilesOverlayKind::Preview(_))
            | (FilesOverlayKind::Editor(_), FilesOverlayKind::Editor(_))
            | (FilesOverlayKind::Hex(_), FilesOverlayKind::Hex(_))
            | (FilesOverlayKind::Archive(_), FilesOverlayKind::Archive(_))
            | (FilesOverlayKind::ApkInfo(_), FilesOverlayKind::ApkInfo(_))
            | (
                FilesOverlayKind::Toolchain(_),
                FilesOverlayKind::Toolchain(_)
            )
            | (FilesOverlayKind::Apps(_), FilesOverlayKind::Apps(_))
            | (FilesOverlayKind::Jadx(_), FilesOverlayKind::Jadx(_))
            | (FilesOverlayKind::Tasks(_), FilesOverlayKind::Tasks(_))
            | (FilesOverlayKind::Conflict(_), FilesOverlayKind::Conflict(_))
            | (FilesOverlayKind::Trash(_), FilesOverlayKind::Trash(_))
            | (FilesOverlayKind::Rename(_), FilesOverlayKind::Rename(_))
            | (FilesOverlayKind::Channel(_), FilesOverlayKind::Channel(_))
    )
}

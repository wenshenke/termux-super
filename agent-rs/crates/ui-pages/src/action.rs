//! Actions emitted by the page layer in response to taps, IME commands,
//! lifecycle events or reducer outcomes.
//!
//! The shell (`android-shell`) translates these into JNI / runtime calls:
//! [`UiAction::SendCommand`] is forwarded to the agent session as an
//! [`AgentCommand`](agent_protocol::AgentCommand); the rest map to host-side
//! navigation, haptics, clipboard, native surfaces and bridge calls. The page
//! layer never touches the kernel, bridges or Android directly.

use agent_protocol::AgentCommand;
use serde_json::Value;

/// Strength of the haptic pulse requested by a control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HapticKind {
    /// Light tap on a plain control.
    Light,
    /// Toggle / switch flip.
    Toggle,
    /// Four-screen pane switch.
    Pane,
    /// Confirmation / destructive press.
    Medium,
}

/// File-manager batch / single entry operation.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FilesOp {
    /// Open the entry (folder: navigate; file: preview).
    Open,
    Copy,
    Move,
    Delete,
    Rename,
    Compress,
    Properties,
    Share,
    HandToAgent,
    SelectAll,
    InvertSelection,
    NewFile,
    NewFolder,
    NewLink,
}

/// Chrome-level action requested from the fullscreen browser bars.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BrowserChromeAction {
    Back,
    Forward,
    Reload,
    Bookmarks,
    Menu,
    OpenTabs,
    CloseTab,
}

/// Text-editor find / replace action requested from the auxiliary bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorSearchAction {
    /// Move to the next match of the query.
    FindNext,
    /// Replace the current match.
    Replace,
    /// Replace every match in the buffer.
    ReplaceAll,
}

/// Toolchain operation invoked from the APK / development workbench.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolchainOp {
    /// Decompile with JADX and open the source tree browser.
    DecompileJadx,
    /// Unpack an APK with apktool into an engineering directory.
    ApktoolUnpack,
    /// Rebuild the unpacked project into an APK.
    Rebuild,
    /// Sign the target APK with the selected / default keystore.
    Sign,
    /// Clone an app: rewrite the package name and suffix the application label.
    CloneApp,
    /// Extract the base / split APKs of an installed app.
    ExtractApk,
    /// Open the already-decompiled source tree browser.
    ViewTree,
    /// Inspect an installed app's manifest and signing summary.
    InspectApp,
}

/// Control a background file / APK task in the task center.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskOp {
    Pause,
    Resume,
    Cancel,
}

/// User decision on a name collision during a copy / move / extract.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConflictDecision {
    /// Skip this entry, keep the target.
    Skip,
    /// Overwrite the target with the source.
    Overwrite,
    /// Keep both: auto-rename the incoming copy with a numeric suffix.
    KeepBoth,
    /// Pause and let the user compare the two entries before deciding.
    Compare,
}

/// Permanent / restore operation on a trash entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrashOp {
    /// Restore the entry to its original path.
    Restore,
    /// Permanently delete the selected entry (bypasses the trash).
    PermanentDelete,
    /// Empty the whole trash store.
    Empty,
}

/// Copy / move a selection from one pane to the opposite pane.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferOp {
    Copy,
    Move,
}

/// Outcome of a page interaction or reducer step.
#[derive(Clone, PartialEq, Debug)]
pub enum UiAction {
    /// Forward an agent command to the runtime session.
    SendCommand(AgentCommand),
    /// Switch the outer pager to the given page id.
    RequestPageSwitch(i32),
    /// Open a browser tab; `background` loads it without raising the activity.
    OpenBrowserTab {
        url: Option<String>,
        background: bool,
    },
    /// Bring an existing tab into the foreground of the fullscreen browser.
    ShowBrowserTab(String),
    /// Close the given browser tab.
    CloseBrowserTab(String),
    /// Play a haptic pulse.
    Haptic(HapticKind),
    /// Mark the current surface dirty; the shell should schedule a redraw.
    Invalidate,
    /// Copy text to the system clipboard.
    CopyToClipboard(String),
    /// Open a local file preview through the host viewer.
    OpenFilePreview(String),
    /// Answer an extension-raised prompt (see `UiPromptRequest`).
    RespondUiPrompt {
        prompt_id: String,
        value: Option<Value>,
    },
    /// File-manager operation on the given pane and entry indices.
    FilesOperation {
        pane: usize,
        op: FilesOp,
        indices: Vec<usize>,
    },
    /// Navigate a files pane to a path.
    FilesNavigate { pane: usize, path: String },
    /// Switch the terminal chrome to the session at the given index.
    TerminalSwitch(usize),
    /// Create a new terminal session.
    TerminalNew,
    /// Send an extra-key / combination key to the native terminal.
    TerminalKey(String),
    /// Browser fullscreen chrome action.
    BrowserChrome(BrowserChromeAction),
    /// Ask the runtime to re-send the snapshot (used after reconnect / resume).
    RequestSnapshot,
    /// Persist a first-run / settings provider setup. The host writes the
    /// provider credentials and default model to its config store, then reloads
    /// the model list.
    SaveProviderSetup {
        /// Provider identifier, e.g. `"openai"`, `"anthropic"` or `"custom"`.
        name: String,
        /// Protocol: `"openai-chat"`, `"openai-responses"` or `"anthropic"`.
        api: String,
        /// Provider base URL (already defaulted when the field was left blank).
        base_url: String,
        /// API key as typed; an empty value means the host keeps the stored key.
        api_key: String,
        /// Default model id.
        model_id: String,
    },
    /// Close the setup card / settings panel / skills panel (host-side no-op
    /// beyond a UI state refresh).
    ClosePanel,
    /// Request the host to load a skill's full text; the host answers through
    /// [`UiApp::set_skill_content`](crate::UiApp).
    RequestSkillContent { name: String },

    // ---- Files heavy subviews (overlay state machine) ------------------------
    /// Open the self-drawn text editor for `path`. The host loads the file and
    /// feeds it back through [`UiApp::set_files_editor`](crate::UiApp).
    FilesOpenEditor { path: String },
    /// Open the self-drawn HEX editor for `path`. The host loads the first
    /// chunk and feeds it back through [`UiApp::set_files_hex`](crate::UiApp).
    FilesOpenHex { path: String },
    /// Save the editor buffer. `target_path` empty means overwrite the open
    /// path; otherwise this is a save-as carrying the chosen encoding and
    /// newline convention.
    FilesEditorSave {
        path: String,
        target_path: String,
        text: String,
        encoding: String,
        newline: String,
    },
    /// Run a find / replace over the local editor buffer. The buffer lives in
    /// the page layer; the host only receives the request for logging.
    FilesEditorSearch {
        action: EditorSearchAction,
        query: String,
        replacement: String,
        replace_all: bool,
    },
    /// Move the editor caret to the given 1-based line number.
    FilesEditorGotoLine { line: usize },
    /// Save the HEX working buffer. `target_path` empty means overwrite the
    /// open file; otherwise this is a save-as.
    FilesHexSave {
        path: String,
        target_path: String,
        bytes: Vec<u8>,
    },
    /// Request the host to load another chunk of the binary file (paged load).
    /// `offset` is the absolute byte offset the host should start from.
    FilesHexRequestChunk { path: String, offset: u64 },
    /// Enter an archive virtual directory entry.
    FilesArchiveEnter { archive: String, entry: String },
    /// Extract the selected archive entries. `target_dir` empty means the
    /// current host directory; `keep_structure` preserves the archive tree.
    FilesArchiveExtract {
        archive: String,
        indices: Vec<usize>,
        target_dir: String,
        keep_structure: bool,
    },
    /// Preview a text entry stored inside an archive.
    FilesArchivePreview { archive: String, entry: String },
    /// Run a toolchain operation on an APK / target path.
    FilesToolchainRun {
        op: ToolchainOp,
        target: Option<String>,
        clone_label: Option<String>,
        clone_suffix: Option<String>,
    },
    /// One-click install a missing toolchain tool (`pkg install -y <package>`).
    FilesToolchainInstall { tool: String },
    /// Pause / resume / cancel a background task.
    FilesTaskControl { task_id: String, op: TaskOp },
    /// Open the conflict / error detail view for a task.
    FilesTaskDetails { task_id: String },
    /// Clear every finished task from the task center.
    FilesTaskClearDone,
    /// Resolve a pending name collision.
    FilesConflictResolve {
        conflict_id: String,
        decision: ConflictDecision,
        apply_to_all: bool,
    },
    /// Restore / permanently delete trash entries, or empty the trash store.
    FilesTrashOp { op: TrashOp, indices: Vec<usize> },
    /// Confirm the batch-rename rule and preview against the selected paths.
    FilesRenameBatchExecute { rule: crate::files::RenameRule },
    /// Cancel the batch-rename panel without executing anything.
    FilesRenameBatchCancel,
    /// Copy / move the given pane selection to the opposite pane.
    FilesTransferAcrossPanes {
        pane: usize,
        indices: Vec<usize>,
        op: TransferOp,
    },
    /// Insert a file path as an attachment chip into the agent input bar.
    InsertAgentAttachment { path: String },
    /// Retry the Root / Shizuku channel probe after the permission guide card.
    FilesChannelRetry,
}

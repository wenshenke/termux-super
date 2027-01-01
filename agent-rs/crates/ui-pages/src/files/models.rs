//! Read-only data models fed by the host into the file-manager overlay
//! subviews.
//!
//! The page layer renders these models and collects user input / selection,
//! then translates interactions into [`crate::UiAction`]s. It never opens a
//! file, runs a tool or touches the kernel itself.

use super::FileKind;

/// Dimensions / format metadata for a previewed image entry.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ImageMeta {
    pub width: u32,
    pub height: u32,
    pub mime: String,
}

/// Read-only snapshot handed to the standalone file preview overlay.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PreviewInfo {
    /// Absolute path of the open file.
    pub path: String,
    /// File name (last path segment).
    pub name: String,
    pub kind: FileKind,
    /// Byte size.
    pub size: u64,
    /// Detected encoding (text previews); empty when unknown.
    pub encoding: String,
    /// Visible text lines (large files already truncated by the host).
    pub lines: Vec<String>,
    /// True when the body was truncated to fit the visible window.
    pub truncated: bool,
    /// Image metadata, when the entry is an image.
    pub image_meta: Option<ImageMeta>,
}

/// Read-only snapshot handed to the text editor overlay.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct EditorFeed {
    pub path: String,
    /// Whole editor text; chunked lazy loading is the host's concern.
    pub text: String,
    /// Original encoding, e.g. `UTF-8`, `GB18030`, `UTF-16LE`.
    pub encoding: String,
    /// Original newline convention, e.g. `LF`, `CRLF`.
    pub newline: String,
    /// True when the host reports unsaved changes already.
    pub modified: bool,
    /// Read-only entries (e.g. locked / owned by another process).
    pub read_only: bool,
}

/// One chunk of bytes handed to the HEX editor overlay.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct HexFeed {
    pub path: String,
    /// Absolute byte offset of the first byte in `bytes`.
    pub offset: u64,
    /// Chunk bytes the host chose to hand over.
    pub bytes: Vec<u8>,
    /// Total file size in bytes; 0 when unknown.
    pub total_size: u64,
    /// True when the host reports unsaved changes already.
    pub modified: bool,
}

/// One entry inside an archive, displayed like a directory row.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ArchiveEntry {
    pub name: String,
    pub is_dir: bool,
    /// Uncompressed size.
    pub size: u64,
    /// Compressed size.
    pub compressed: u64,
    /// Encrypted entries cannot be previewed without a password.
    pub encrypted: bool,
}

/// Archive virtual directory feed.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ArchiveFeed {
    /// Absolute path of the open archive.
    pub archive: String,
    /// Current virtual directory segments (root first).
    pub dir_stack: Vec<String>,
    pub entries: Vec<ArchiveEntry>,
}

/// Structured APK manifest / signing summary fed to the APK info overlay.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ApkInfo {
    pub path: String,
    pub package: String,
    pub version_name: String,
    pub version_code: String,
    pub min_sdk: String,
    pub target_sdk: String,
    pub size: u64,
    pub permissions: Vec<String>,
    pub signatures: Vec<String>,
    pub abis: Vec<String>,
    pub components: Vec<String>,
}

/// One toolchain tool on the workbench home page.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ToolchainTool {
    /// Tool identifier shown to the user, e.g. `jadx`, `apktool`, `openjdk-21`.
    pub name: String,
    /// Installed and available on PATH.
    pub installed: bool,
    /// Detected version string; empty when unknown.
    pub version: String,
    /// Termux package installed by the one-click install button.
    pub install_package: String,
}

/// One installed application on the device.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct AppEntry {
    pub label: String,
    pub package: String,
    pub version: String,
    pub size: u64,
    pub is_system: bool,
}

/// One node in the JADX decompiled source tree.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct JadxNode {
    pub name: String,
    pub is_dir: bool,
    pub children: Vec<JadxNode>,
    /// Source file path when this node is a leaf file.
    pub file_path: Option<String>,
}

/// Opened source file inside the JADX tree browser.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct JadxFile {
    pub name: String,
    pub path: String,
    pub content: String,
}

/// JADX source-tree feed.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct JadxFeed {
    pub root: Vec<JadxNode>,
    pub open_file: Option<JadxFile>,
}

/// Lifecycle state of a background file / APK task.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TaskStatus {
    #[default]
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

/// One background task listed in the task center.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TaskView {
    pub id: String,
    pub name: String,
    /// Short kind label, e.g. `复制`, `反编译`, `签名`.
    pub kind: String,
    /// Progress 0..=1.
    pub progress: f32,
    pub current_file: String,
    /// Transfer speed in MB/s; 0 when not transferring.
    pub speed_mbps: f32,
    pub elapsed_ms: u64,
    pub remaining_ms: u64,
    pub status: TaskStatus,
    /// Detail / error log line shown in the detail view.
    pub detail: String,
}

/// Pending name collision surfaced to the conflict decision overlay.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ConflictInfo {
    pub id: String,
    pub source_name: String,
    pub source_size: u64,
    pub target_name: String,
    pub target_size: u64,
    /// Whether the "apply to the remaining all" checkbox is checked.
    pub apply_to_all: bool,
}

/// One deleted item listed in the trash view.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TrashEntry {
    pub name: String,
    pub original_path: String,
    /// Deletion time, ms epoch.
    pub deleted_at: i64,
    pub size: u64,
}

/// Batch-rename case conversion rule.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CaseRule {
    #[default]
    Keep,
    Lower,
    Upper,
    Capitalize,
}

/// Collected batch-rename rule edited in the rename panel.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct RenameRule {
    pub find: String,
    pub replacement: String,
    pub regex: bool,
    /// Sequence template, e.g. `{001}`; empty disables numbering.
    pub sequence_template: String,
    pub case: CaseRule,
}

/// One before/after row in the batch-rename preview.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct RenamePreview {
    pub original: String,
    pub proposed: String,
    /// Target name collides with another entry in the target directory.
    pub conflict: bool,
}

/// Current privilege channel the file manager runs on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ChannelKind {
    /// Plain unprivileged shell.
    #[default]
    Normal,
    /// Root `su` persistent channel.
    Root,
    /// Shizuku `rish` channel.
    Shizuku,
}

/// Probe availability state of the active channel.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ChannelProbe {
    #[default]
    Unknown,
    Available,
    Unavailable,
    Restricted,
}

/// Permission / channel status card feed.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ChannelInfo {
    pub channel: ChannelKind,
    pub probe: ChannelProbe,
    /// Human-readable guidance shown when the channel cannot access a path.
    pub guide: String,
}

/// Focusable text field inside the batch-rename panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RenameField {
    #[default]
    Find,
    Replacement,
    Sequence,
}

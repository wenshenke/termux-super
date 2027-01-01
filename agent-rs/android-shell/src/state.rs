//! Process-wide shell state: the assembled runtime, the page app and the
//! per-process configuration. A single global holds the optional state; every
//! JNI entry and background pump goes through [`lock`].

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use agent_runtime::{AgentRuntime, AgentSessionHandle};
use bridge_api::terminal::TerminalSessionInfo;
use session_store::skills::SkillRegistry;
use ui_core::prefs::UiPrefs;
use ui_pages::ModelOption;
use ui_pages::UiApp;

use crate::files_shared::FilesShared;

/// Resolved host directories handed over by `AgentRuntimeHolder`.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ShellPaths {
    /// App internal files directory (`getFilesDir()`).
    pub files_dir: PathBuf,
    /// App cache directory (`getCacheDir()`).
    pub cache_dir: PathBuf,
    /// Termux `$HOME`.
    pub home_dir: PathBuf,
    /// Termux `$PREFIX`.
    pub prefix_dir: PathBuf,
    /// Native library directory.
    pub native_lib_dir: String,
    /// Application version name.
    pub version_name: String,
}

/// Everything held by one initialized shell instance.
#[allow(dead_code)]
pub struct ShellState {
    /// 0 = main process full runtime, 1 = `:browser` UI render layer only.
    pub mode: i32,
    /// Resolved host directories.
    pub paths: ShellPaths,
    /// Pure UI state (theme, fonts, pages, caches).
    pub app: Mutex<UiApp>,
    /// Active UI preferences (mirrored so theme can be re-derived on system dark-mode change).
    pub prefs: UiPrefs,
    /// Assembled kernel runtime; `None` in degraded / browser-only mode.
    pub runtime: Option<Arc<AgentRuntime>>,
    /// Clone-able session handle; `None` when no runtime is attached.
    pub handle: Option<AgentSessionHandle>,
    /// Browser chrome actions queued for `nativePollBrowserUiAction` (mode 1).
    pub browser_queue: Mutex<VecDeque<String>>,
    /// Last known terminal sessions, refreshed from the terminal bridge.
    pub terminal_cache: Mutex<Vec<TerminalSessionInfo>>,
    /// Bundled skill directory (unpacked from app assets).
    pub skills_dir: Option<PathBuf>,
    /// Preloaded model options for the Agent page model picker.
    pub model_options: Vec<ModelOption>,
    /// Discovered skill registry; cloned per on-demand skill-content read.
    pub skills: SkillRegistry,
    /// `true` when the runtime could not be assembled (e.g. no model config)
    /// but the UI layer still runs in degraded mode.
    pub degraded: bool,
    /// In-progress touch gesture state.
    pub gesture: Mutex<Gesture>,
    /// Last reported display density (dp ↔ px), refreshed on every render.
    pub density: Mutex<f32>,
    /// File-manager shared registries (tasks, conflicts, archive stack).
    pub files: Arc<FilesShared>,
}

/// Lightweight touch gesture state held by the UI-thread JNI entry.
#[derive(Default)]
pub struct Gesture {
    /// Touch-down point in dp.
    pub down: Option<(f32, f32)>,
    /// Last reported point in dp.
    pub last: (f32, f32),
    /// Whether the touch moved beyond the tap slop.
    pub moved: bool,
}

static GLOBAL: OnceLock<Mutex<Option<ShellState>>> = OnceLock::new();

/// Last system dark-mode flag forwarded from Java (`nativeSetSystemDarkMode`).
static SYSTEM_DARK: AtomicBool = AtomicBool::new(true);

/// Current system dark-mode flag (defaults to dark until Java reports).
pub fn system_dark() -> bool {
    SYSTEM_DARK.load(Ordering::Relaxed)
}

/// Update the system dark-mode flag and return the new value.
pub fn set_system_dark(dark: bool) -> bool {
    SYSTEM_DARK.store(dark, Ordering::Relaxed);
    dark
}

fn global() -> &'static Mutex<Option<ShellState>> {
    GLOBAL.get_or_init(|| Mutex::new(None))
}

/// Lock the global state. Poisoned locks are recovered by taking the inner
/// value so a poisoned mutex can never abort the host process.
pub fn lock() -> MutexGuard<'static, Option<ShellState>> {
    global()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Replace the global state with `None` (used by shutdown).
pub fn take() -> Option<ShellState> {
    lock().take()
}

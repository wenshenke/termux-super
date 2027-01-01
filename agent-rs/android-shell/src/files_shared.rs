//! Shared mutable shell state for the file manager (screen 3): the background
//! task registry, pending name-collision decisions and the single open archive
//! navigation stack.
//!
//! Everything here is deliberately small and lock-friendly: the registries are
//! keyed by generated ids, and the only blocking wait is a worker thread parked
//! on a conflict decision until the UI thread resolves it.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use bridge_api::ShellRunner;
use file_engine::fs_ops::{ConflictDecision, TaskHandle};
use ui_pages::TaskView;

/// One in-flight background file / APK task tracked by the task center.
pub struct ActiveTask {
    /// Cooperative pause / cancel handle shared with the engine operation.
    pub handle: TaskHandle,
    /// Latest progress snapshot mirrored to the task center feed.
    pub snapshot: Mutex<TaskView>,
}

/// A destination name collision waiting on the user's UI decision.
pub struct PendingConflict {
    /// Resolved decision; `None` until the UI thread answers.
    pub decision: Mutex<Option<ConflictDecision>>,
    /// Wakes the parked worker when the decision lands.
    pub signal: Condvar,
}

/// Registries shared between the JNI / dispatch thread and the background
/// workers.
pub struct FilesShared {
    next_id: AtomicU64,
    tasks: Mutex<BTreeMap<String, Arc<ActiveTask>>>,
    conflicts: Mutex<BTreeMap<String, Arc<PendingConflict>>>,
    archive_stack: Mutex<Vec<String>>,
    shell: Mutex<Option<Arc<dyn ShellRunner>>>,
}

impl Default for FilesShared {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesShared {
    /// Empty registries.
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            tasks: Mutex::new(BTreeMap::new()),
            conflicts: Mutex::new(BTreeMap::new()),
            archive_stack: Mutex::new(Vec::new()),
            shell: Mutex::new(None),
        }
    }

    /// Install the shell runner used by the toolchain commands.
    pub fn set_shell(&self, shell: Arc<dyn ShellRunner>) {
        *self.shell.lock().unwrap_or_else(|e| e.into_inner()) = Some(shell);
    }

    /// Cloned shell runner, if the runtime assembled one.
    pub fn shell(&self) -> Option<Arc<dyn ShellRunner>> {
        self.shell.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn next_id(&self, prefix: &str) -> String {
        let n = self.next_id.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}-{n}")
    }

    /// Register a new running task and return its id plus the shared task.
    pub fn register_task(&self, name: String, kind: String, handle: TaskHandle) -> String {
        let id = self.next_id("task");
        let view = TaskView {
            id: id.clone(),
            name,
            kind,
            progress: 0.0,
            current_file: String::new(),
            speed_mbps: 0.0,
            elapsed_ms: 0,
            remaining_ms: 0,
            status: ui_pages::TaskStatus::Running,
            detail: String::new(),
        };
        let task = Arc::new(ActiveTask {
            handle,
            snapshot: Mutex::new(view),
        });
        self.tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), task);
        id
    }

    /// Look up a registered task.
    pub fn task(&self, id: &str) -> Option<Arc<ActiveTask>> {
        self.tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// Update a task's progress snapshot under a short lock.
    pub fn update_task(&self, id: &str, progress: f32, current_file: &str, speed_bps: u64) {
        let Some(task) = self.task(id) else { return };
        let mut snapshot = task.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snapshot.progress = progress.clamp(0.0, 1.0);
        snapshot.current_file = current_file.to_owned();
        snapshot.speed_mbps = (speed_bps as f64 / 1_048_576.0) as f32;
    }

    /// Mark a task finished with a detail message.
    pub fn finish_task(&self, id: &str, status: ui_pages::TaskStatus, detail: String) {
        let Some(task) = self.task(id) else { return };
        let mut snapshot = task.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snapshot.status = status;
        snapshot.detail = detail;
        if matches!(status, ui_pages::TaskStatus::Done) {
            snapshot.progress = 1.0;
        }
    }

    /// Remove every finished / failed / cancelled task from the registry.
    pub fn clear_done(&self) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        tasks.retain(|_, task| {
            let status = task
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .status;
            !matches!(
                status,
                ui_pages::TaskStatus::Done
                    | ui_pages::TaskStatus::Failed
                    | ui_pages::TaskStatus::Cancelled
            )
        });
    }

    /// Snapshot every registered task for the task center feed.
    pub fn task_views(&self) -> Vec<TaskView> {
        let tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        tasks
            .values()
            .map(|task| {
                task.snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            })
            .collect()
    }

    /// Register a pending collision and return its conflict id.
    pub fn register_conflict(&self) -> String {
        let id = self.next_id("conflict");
        let pending = Arc::new(PendingConflict {
            decision: Mutex::new(None),
            signal: Condvar::new(),
        });
        self.conflicts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), pending);
        id
    }

    /// Record the user's decision and wake any parked worker.
    pub fn resolve_conflict(&self, id: &str, decision: ConflictDecision) {
        let pending = self
            .conflicts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned();
        if let Some(pending) = pending {
            *pending.decision.lock().unwrap_or_else(|e| e.into_inner()) = Some(decision);
            pending.signal.notify_all();
        }
    }

    /// Park the worker until a decision lands for `id`, then return it.
    pub fn wait_conflict(&self, id: &str) -> ConflictDecision {
        let pending = self
            .conflicts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned();
        let Some(pending) = pending else {
            return ConflictDecision::Cancel;
        };
        let mut guard = pending.decision.lock().unwrap_or_else(|e| e.into_inner());
        while guard.is_none() {
            guard = pending
                .signal
                .wait(guard)
                .unwrap_or_else(|e| e.into_inner());
        }
        guard.unwrap_or(ConflictDecision::Cancel)
    }

    /// Drop a resolved conflict from the registry.
    pub fn drop_conflict(&self, id: &str) {
        self.conflicts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    /// Current archive virtual directory stack (root first).
    pub fn archive_stack(&self) -> Vec<String> {
        self.archive_stack
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replace the archive navigation stack.
    pub fn set_archive_stack(&self, stack: Vec<String>) {
        *self.archive_stack.lock().unwrap_or_else(|e| e.into_inner()) = stack;
    }
}

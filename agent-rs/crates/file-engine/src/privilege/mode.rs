//! Permission mode detection: Root (`su`) and Shizuku (`rish`) availability.

use std::env;
use std::path::Path;

/// Active privilege mode of the file manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PermissionMode {
    /// Regular unprivileged execution.
    Normal,
    /// Shizuku (`rish`) channel available.
    Shizuku,
    /// Root (`su`) channel available.
    Root,
}

impl PermissionMode {
    /// Short UI label.
    pub fn label(&self) -> &'static str {
        match self {
            PermissionMode::Normal => "普通",
            PermissionMode::Shizuku => "Shizuku",
            PermissionMode::Root => "Root",
        }
    }
}

/// Detection outcome for available privilege channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionDetection {
    /// `su` binary exists on `PATH` (actual root grant is requested lazily).
    pub su_available: bool,
    /// Shizuku `rish` script exists on `PATH`.
    pub rish_available: bool,
    /// Best available active mode.
    pub active_mode: PermissionMode,
    /// Guidance shown when neither channel is available.
    pub guidance: String,
}

/// Search `PATH` for an executable named `name`.
pub fn which(name: &str) -> Option<String> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if !path.is_file() {
        return false;
    }
    match std::fs::metadata(path) {
        Ok(m) => m.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

/// Detect Root / Shizuku availability purely from `PATH`.
///
/// Note: presence of `su` does not guarantee the user granted Root; the
/// channel is actually granted when the first privileged command runs.
pub fn detect_local() -> PermissionDetection {
    let su_available = which("su").is_some();
    let rish_available = which("rish").is_some();
    let active_mode = if su_available {
        PermissionMode::Root
    } else if rish_available {
        PermissionMode::Shizuku
    } else {
        PermissionMode::Normal
    };
    let guidance = if su_available || rish_available {
        String::new()
    } else {
        "未检测到 Root（su）或 Shizuku（rish）；受限目录将无法访问。可在 Magisk 授予 Root，或通过 Shizuku 启动后重试。"
            .to_string()
    };
    PermissionDetection {
        su_available,
        rish_available,
        active_mode,
        guidance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_local_does_not_panic() {
        let d = detect_local();
        assert!(matches!(
            d.active_mode,
            PermissionMode::Normal | PermissionMode::Shizuku | PermissionMode::Root
        ));
    }
}

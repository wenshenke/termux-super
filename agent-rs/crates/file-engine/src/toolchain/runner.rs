//! Unified external CLI runner for the APK / development toolchain.
//!
//! All commands go through the bridge `ShellRunner` (same process framework as
//! the Agent bash tool): Termux environment, timeout, process-group kill and
//! streaming output. This layer parses availability/version and keeps the raw
//! log so the UI can show "view raw command and output".

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bridge_api::{OutputCallback, ShellRequest, ShellRunner};
use tokio_util::sync::CancellationToken;

use crate::error::{FileEngineError, FileEngineResult};

/// External tool the toolchain can call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ToolKind {
    Jadx,
    Apktool,
    Aapt2,
    Apksigner,
    SevenZip,
    Unrar,
    Java,
    Pkg,
    ApksigJar,
}

impl ToolKind {
    /// Human readable label.
    pub fn label(&self) -> &'static str {
        match self {
            ToolKind::Jadx => "JADX 反编译",
            ToolKind::Apktool => "Apktool",
            ToolKind::Aapt2 => "aapt2",
            ToolKind::Apksigner => "apksigner",
            ToolKind::SevenZip => "7z",
            ToolKind::Unrar => "unrar",
            ToolKind::Java => "Java",
            ToolKind::Pkg => "pkg 包管理器",
            ToolKind::ApksigJar => "apksig jar",
        }
    }

    /// Candidate command names probed in order on `PATH`.
    fn commands(&self) -> &'static [&'static str] {
        match self {
            ToolKind::Jadx => &["jadx"],
            ToolKind::Apktool => &["apktool"],
            ToolKind::Aapt2 => &["aapt2"],
            ToolKind::Apksigner => &["apksigner"],
            ToolKind::SevenZip => &["7zz", "7z", "7za"],
            ToolKind::Unrar => &["unrar", "unrar-free"],
            ToolKind::Java => &["java"],
            ToolKind::Pkg => &["pkg"],
            ToolKind::ApksigJar => &["java"],
        }
    }

    /// All known tool kinds, in display order.
    pub fn all() -> &'static [ToolKind] {
        &[
            ToolKind::Jadx,
            ToolKind::Apktool,
            ToolKind::Aapt2,
            ToolKind::Apksigner,
            ToolKind::SevenZip,
            ToolKind::Unrar,
            ToolKind::Java,
            ToolKind::Pkg,
        ]
    }
}

/// Installation guidance for a missing tool (R10: package names are probed at
/// runtime; this table is the default mapping, verified on the device).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstallHint {
    /// Termux package name.
    pub package: String,
    /// Ready-to-run install command.
    pub install_command: String,
    /// Optional note about the source / caveat.
    pub note: Option<String>,
}

/// Probed availability of one tool.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolStatus {
    pub kind: ToolKind,
    pub available: bool,
    pub command: Option<String>,
    pub version: Option<String>,
    pub hint: InstallHint,
}

/// Result of one toolchain invocation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RunOutcome {
    pub success: bool,
    pub exit_code: i32,
    /// Combined output captured while streaming.
    pub stdout: String,
    /// Full raw log (identical to stdout for one-shot runs).
    pub raw_log: String,
    pub timed_out: bool,
}

/// Build the install hint for a tool.
pub fn install_hint(kind: ToolKind) -> InstallHint {
    let (package, note) = match kind {
        ToolKind::Jadx => ("jadx", None),
        ToolKind::Apktool => ("apktool", Some("依赖 openjdk-21 与 aapt2".to_string())),
        ToolKind::Aapt2 => ("aapt2", None),
        ToolKind::Apksigner => (
            "apksigner",
            Some("若 Termux 源无该包，可改用 openjdk-21 运行 apksig jar".to_string()),
        ),
        ToolKind::SevenZip => ("7zip", None),
        ToolKind::Unrar => ("unrar", None),
        ToolKind::Java => ("openjdk-21", None),
        ToolKind::Pkg => ("", None),
        ToolKind::ApksigJar => ("openjdk-21", None),
    };
    InstallHint {
        package: package.to_string(),
        install_command: if package.is_empty() {
            String::new()
        } else {
            format!("pkg install -y {package}")
        },
        note,
    }
}

/// Toolchain runner over the bridge shell.
#[derive(Clone)]
pub struct ToolchainRunner {
    shell: Arc<dyn ShellRunner>,
}

impl ToolchainRunner {
    /// Construct with the injected shell runner.
    pub fn new(shell: Arc<dyn ShellRunner>) -> Self {
        Self { shell }
    }

    /// Resolve the first available command for `kind` on `PATH`.
    pub async fn resolve_command(&self, kind: ToolKind) -> FileEngineResult<Option<String>> {
        for bin in kind.commands() {
            let cmd = format!("command -v {bin}");
            let outcome = self.run_raw(&cmd, None, Some(5)).await?;
            let path = outcome
                .stdout
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_string();
            if !path.is_empty() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Probe availability and version for every known tool.
    pub async fn detect_environment(&self) -> FileEngineResult<Vec<ToolStatus>> {
        let mut statuses = Vec::new();
        for &kind in ToolKind::all() {
            let command = self.resolve_command(kind).await?;
            let version = match &command {
                Some(cmd) => self.probe_version(cmd).await,
                None => None,
            };
            statuses.push(ToolStatus {
                kind,
                available: command.is_some(),
                command,
                version,
                hint: install_hint(kind),
            });
        }
        Ok(statuses)
    }

    async fn probe_version(&self, command: &str) -> Option<String> {
        for flag in ["--version", "-version", "-v"] {
            let cmd = format!("{command} {flag}");
            if let Ok(outcome) = self.run_raw(&cmd, None, Some(5)).await {
                if outcome.success || !outcome.stdout.is_empty() {
                    let version = outcome
                        .stdout
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    if !version.is_empty() {
                        return Some(version);
                    }
                }
            }
        }
        None
    }

    /// Run a command directly, capturing streaming output.
    pub async fn run_raw(
        &self,
        command: &str,
        workdir: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> FileEngineResult<RunOutcome> {
        let captured = Arc::new(Mutex::new(String::new()));
        let cb: OutputCallback = {
            let captured = captured.clone();
            Arc::new(move |text| {
                if let Ok(mut s) = captured.lock() {
                    s.push_str(text);
                }
            })
        };

        let request = ShellRequest {
            command: command.to_string(),
            workdir: workdir.map(|s| s.to_string()),
            timeout_secs,
            env: BTreeMap::new(),
            shell_path: None,
            cancel: CancellationToken::new(),
        };

        let output = self
            .shell
            .run(request, cb)
            .await
            .map_err(|e| FileEngineError::Toolchain(e.message))?;

        let stdout = captured.lock().map(|s| s.clone()).unwrap_or_default();
        Ok(RunOutcome {
            success: output.success,
            exit_code: output.exit_code,
            stdout: stdout.clone(),
            raw_log: stdout,
            timed_out: output.timed_out,
        })
    }

    /// Run a resolved tool with arguments, formatted as a shell command.
    pub async fn run(
        &self,
        command: &str,
        args: &[String],
        workdir: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> FileEngineResult<RunOutcome> {
        let cmd = format!(
            "{} {}",
            shell_quote(command),
            args.iter()
                .map(|a| shell_quote(a))
                .collect::<Vec<_>>()
                .join(" ")
        );
        self.run_raw(&cmd, workdir, timeout_secs).await
    }
}

fn shell_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        match ch {
            '\'' => out.push_str("'\\''"),
            _ => out.push(ch),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_hint_non_empty() {
        for &kind in ToolKind::all() {
            let hint = install_hint(kind);
            if !hint.package.is_empty() {
                assert!(hint.install_command.starts_with("pkg install"));
            }
        }
    }
}

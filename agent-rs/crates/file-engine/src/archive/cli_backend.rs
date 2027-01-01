//! CLI-backed archive backend for formats the pure Rust path does not cover:
//! RAR, encrypted / split / solid 7z, tar.bz2 / tar.xz / tar.zst.
//!
//! The actual process execution goes through an injected [`CliRunner`] so this
//! module stays free of process / Android concerns.

use std::sync::Arc;

use super::entry::{ArchiveEntry, ArchiveFormat};
use crate::error::{FileEngineError, FileEngineResult};
use crate::privilege::which;

/// Minimal command runner abstraction (mirrors the bridge `ShellRunner`).
#[async_trait::async_trait]
pub trait CliRunner: Send + Sync {
    /// Run a shell command and return exit code + combined output.
    async fn exec(&self, command: &str, timeout_secs: Option<u64>) -> Result<CliOutput, String>;
}

/// Output of a CLI invocation.
#[derive(Debug, Clone)]
pub struct CliOutput {
    pub exit_code: i32,
    pub stdout: String,
}

/// Detect an available 7z family executable on `PATH`.
pub fn find_7z() -> Option<String> {
    for bin in ["7zz", "7z", "7za"] {
        if let Some(p) = which(bin) {
            return Some(p);
        }
    }
    None
}

/// Detect an available unrar executable on `PATH`.
pub fn find_unrar() -> Option<String> {
    for bin in ["unrar", "unrar-free"] {
        if let Some(p) = which(bin) {
            return Some(p);
        }
    }
    None
}

/// CLI-backed archive.
pub struct CliArchive {
    pub program: String,
    pub archive: String,
    pub format: ArchiveFormat,
    runner: Arc<dyn CliRunner>,
}

impl CliArchive {
    /// Open an archive through a CLI. Picks 7z for 7z/tar-family, unrar for RAR.
    pub fn open(
        path: &str,
        format: ArchiveFormat,
        runner: Arc<dyn CliRunner>,
    ) -> FileEngineResult<Self> {
        let program = match format {
            ArchiveFormat::Rar => find_unrar().or_else(find_7z),
            _ => find_7z(),
        };
        let program = program.ok_or_else(|| {
            FileEngineError::tool_unavailable(
                "7z/unrar",
                "未检测到 7z 或 unrar；可在 Termux 执行 `pkg install -y 7zip unrar` 后重试",
            )
        })?;
        Ok(Self {
            program,
            archive: path.to_string(),
            format,
            runner,
        })
    }

    /// Parse `7zz l -slt` listing output into entries.
    pub fn parse_slt(output: &str) -> Vec<ArchiveEntry> {
        let mut out = Vec::new();
        let mut current: Option<ArchiveEntry> = None;
        for line in output.lines() {
            let line = line.trim();
            if line.is_empty() {
                if let Some(entry) = current.take() {
                    out.push(entry);
                }
                continue;
            }
            let Some((key, value)) = line.split_once(" = ") else {
                continue;
            };
            let entry = current.get_or_insert_with(|| ArchiveEntry {
                path: String::new(),
                is_dir: false,
                size: 0,
                compressed_size: None,
                mtime: None,
                symlink: None,
            });
            match key.trim() {
                "Path" => entry.path = value.trim().replace('\\', "/"),
                "Size" => entry.size = value.trim().parse().unwrap_or(0),
                "Packed Size" => entry.compressed_size = value.trim().parse().ok(),
                "Attributes" => entry.is_dir = value.contains("D"),
                "Modified" => {
                    // Date string is left unparsed; mtime stays None.
                }
                _ => {}
            }
        }
        if let Some(entry) = current.take() {
            out.push(entry);
        }
        out
    }

    /// List entries through the CLI.
    pub async fn entries(&self) -> FileEngineResult<Vec<ArchiveEntry>> {
        let cmd = format!(
            "{} l -slt -- {}",
            shell_quote(&self.program),
            shell_quote(&self.archive)
        );
        let out = self
            .runner
            .exec(&cmd, Some(30))
            .await
            .map_err(FileEngineError::Toolchain)?;
        if out.exit_code != 0 {
            return Err(FileEngineError::Archive(format!(
                "CLI 列出压缩包失败: {}",
                out.stdout.trim()
            )));
        }
        Ok(Self::parse_slt(&out.stdout))
    }

    /// Extract the selected entries to `dest`.
    pub async fn extract_entries(&self, paths: &[String], dest: &str) -> FileEngineResult<()> {
        let targets: Vec<String> = paths.iter().map(|p| shell_quote(p)).collect();
        let cmd = if self.format == ArchiveFormat::Rar {
            format!(
                "{} x -y {} {} {}",
                shell_quote(&self.program),
                shell_quote(&self.archive),
                shell_quote(dest),
                targets.join(" ")
            )
        } else {
            format!(
                "{} x -y -o{} {} {}",
                shell_quote(&self.program),
                shell_quote(dest),
                shell_quote(&self.archive),
                targets.join(" ")
            )
        };
        let out = self
            .runner
            .exec(&cmd, Some(300))
            .await
            .map_err(FileEngineError::Toolchain)?;
        if out.exit_code != 0 {
            return Err(FileEngineError::Archive(format!(
                "CLI 解压失败: {}",
                out.stdout.trim()
            )));
        }
        Ok(())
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

/// Whether the given format is handled by the pure Rust path.
pub fn is_pure_rust(format: ArchiveFormat) -> bool {
    matches!(
        format,
        ArchiveFormat::Zip | ArchiveFormat::SevenZ | ArchiveFormat::Tar | ArchiveFormat::TarGz
    )
}

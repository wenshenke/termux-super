//! JADX decompilation command construction and log parsing.

use std::path::Path;

use sha1::{Digest, Sha1};

/// JADX decompilation options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JadxOpts {
    /// Include decoded resources (`--show-res`).
    pub show_res: bool,
    /// Keep smali output (`--show-sml`).
    pub show_smali: bool,
    /// Skip source code, resources only.
    pub resources_only: bool,
    /// Extra free-form arguments appended last.
    pub extra_args: Vec<String>,
}

/// Work directory under `$PREFIX/tmp/apk-work/<hash>/` (configurable prefix).
pub fn work_dir(apk_path: &str, prefix: Option<&str>) -> String {
    let hash = Sha1::digest(apk_path.as_bytes());
    let hash_hex = hex(&hash);
    let base = prefix.unwrap_or("tmp/apk-work");
    Path::new(base)
        .join(hash_hex)
        .to_string_lossy()
        .into_owned()
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Build the JADX argument list for one APK.
pub fn build_jadx_command(apk: &str, out_dir: &str, opts: &JadxOpts) -> Vec<String> {
    let mut args = Vec::new();
    if opts.show_res {
        args.push("--show-res".to_string());
    }
    if opts.show_smali {
        args.push("--show-sml".to_string());
    }
    if opts.resources_only {
        args.push("--no-src".to_string());
    }
    args.extend(["-d".to_string(), out_dir.to_string()]);
    args.extend(opts.extra_args.iter().cloned());
    args.push(apk.to_string());
    args
}

/// Parsed progress summary from a JADX log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JadxProgress {
    pub finished: bool,
    pub error_lines: Vec<String>,
    pub total_messages: usize,
}

/// Parse a JADX raw log into a progress summary.
pub fn parse_jadx_progress(log: &str) -> JadxProgress {
    let mut error_lines = Vec::new();
    let mut finished = false;
    for line in log.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("done") || lower.contains("finished") || lower.contains("saved") {
            finished = true;
        }
        if lower.contains("error") || lower.contains("exception") || lower.contains("fail") {
            error_lines.push(line.trim().to_string());
        }
    }
    JadxProgress {
        finished,
        error_lines,
        total_messages: log.lines().count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_basic() {
        let args = build_jadx_command("a.apk", "out", &JadxOpts::default());
        assert_eq!(args.last().unwrap(), "a.apk");
        assert!(args.windows(2).any(|w| w[0] == "-d" && w[1] == "out"));
    }

    #[test]
    fn progress_parses_errors() {
        let p = parse_jadx_progress("INFO: loading\nERROR: boom\nINFO: done");
        assert!(p.finished);
        assert_eq!(p.error_lines.len(), 1);
    }

    #[test]
    fn work_dir_stable() {
        let a = work_dir("/data/a.apk", None);
        let b = work_dir("/data/a.apk", None);
        assert_eq!(a, b);
        assert!(a.contains("apk-work"));
    }
}

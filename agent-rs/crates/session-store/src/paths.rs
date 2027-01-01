//! Directory layout (design 11.1) and the reversible safe-name encoding used
//! for session files.
//!
//! Layout under the agent root (default `$HOME/.pi-agent`):
//!
//! ```text
//! <root>/
//!   settings.json        Agent runtime / loop / tool / extension settings
//!   models.json          Custom providers, base URLs and model metadata
//!   auth.json            API keys (permissions 0600, never logged)
//!   AGENTS.md            Global user personality / rules file
//!   sessions/            JSONL session trees, grouped by encoded cwd
//!   skills/              User-level SKILL.md packages
//!   extensions/          External subprocess extension packages
//!   prompts/             Prompt template Markdown files (`{{var}}` placeholders)
//! ```

use std::path::{Path, PathBuf};

/// Resolved filesystem paths for the agent root.
#[derive(Debug, Clone)]
pub struct AgentPaths {
    /// Agent root directory (e.g. `$HOME/.pi-agent`).
    pub root: PathBuf,
}

impl AgentPaths {
    /// Build paths under `root`. The caller decides where the root lives;
    /// [`AgentPaths::from_home`] resolves the default `$HOME/.pi-agent`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Resolve the agent root: `root_dir/.pi-agent` under the supplied home
    /// directory. If `home_dir` is `None`, the `HOME` environment variable is
    /// used as a fallback; if that is unset as well, `"."` is used (the
    /// current working directory).
    pub fn from_home(home_dir: Option<&Path>) -> Self {
        let home = match home_dir {
            Some(h) => h.to_path_buf(),
            None => std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
        };
        Self::new(home.join(".pi-agent"))
    }

    /// Root directory itself.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `sessions/` — JSONL session trees.
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }

    /// `skills/` — user-level skills.
    pub fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }

    /// `extensions/` — external subprocess extensions.
    pub fn extensions_dir(&self) -> PathBuf {
        self.root.join("extensions")
    }

    /// `prompts/` — prompt templates.
    pub fn prompts_dir(&self) -> PathBuf {
        self.root.join("prompts")
    }

    /// `auth.json` — API keys.
    pub fn auth_path(&self) -> PathBuf {
        self.root.join("auth.json")
    }

    /// `models.json` — provider / model configuration.
    pub fn models_path(&self) -> PathBuf {
        self.root.join("models.json")
    }

    /// `settings.json` — agent settings.
    pub fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// Global `AGENTS.md` loaded into every session.
    pub fn global_agents_md(&self) -> PathBuf {
        self.root.join("AGENTS.md")
    }
}

/// Characters kept verbatim in encoded directory names; everything else is
/// percent-encoded as `%XX`.
fn is_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

/// Reversible encoding of an arbitrary working directory into a safe single
/// path component.
///
/// Rule: characters in `[A-Za-z0-9._-]` are kept verbatim; every other byte
/// (including `/`, spaces, non-ASCII UTF-8 bytes) is encoded as `%XX` (upper
/// case hex). The encoding is fully reversible via [`decode_dir_name`].
///
/// Examples:
/// - `/data/data/com.termux/files/home` → `%2Fdata%2Fdata%2Fcom.termux%2Ffiles%2Fhome`
/// - `my project` → `my%20project`
pub fn encode_dir_name(cwd: &str) -> String {
    let mut out = String::with_capacity(cwd.len());
    for byte in cwd.as_bytes() {
        if is_safe(*byte) {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

/// Reverse of [`encode_dir_name`]: percent-decode a directory name component.
/// Invalid `%XX` sequences are left untouched.
pub fn decode_dir_name(encoded: &str) -> String {
    let mut out = Vec::with_capacity(encoded.len());
    let bytes = encoded.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Session file name: `<yyyyMMdd-HHmmss>_<sessionId>.jsonl`.
pub fn session_file_name(session_id: &str, created_at: i64) -> String {
    let datetime = chrono::DateTime::from_timestamp_millis(created_at)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch"))
        .format("%Y%m%d-%H%M%S");
    format!("{datetime}_{session_id}.jsonl")
}

/// Full session file path: `sessions/<encoded-cwd>/<yyyyMMdd-HHmmss>_<id>.jsonl`.
pub fn resolve_session_path(
    sessions_dir: &Path,
    cwd: &str,
    session_id: &str,
    created_at: i64,
) -> PathBuf {
    sessions_dir
        .join(encode_dir_name(cwd))
        .join(session_file_name(session_id, created_at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_roundtrip() {
        for cwd in [
            "/data/data/com.termux/files/home",
            "my project dir",
            "/tmp/工程 文件",
            "simple",
            "a-b_c.d",
        ] {
            let encoded = encode_dir_name(cwd);
            assert_eq!(decode_dir_name(&encoded), cwd);
            assert!(!encoded.contains('/'));
            assert!(!encoded.contains(' '));
        }
    }

    #[test]
    fn session_file_name_format() {
        let name = session_file_name("abc123", 1_700_000_000_000);
        assert!(name.ends_with("_abc123.jsonl"));
        assert!(name.starts_with("20231114-"));
    }

    #[test]
    fn paths_under_root() {
        let p = AgentPaths::new("/opt/pi-agent");
        assert_eq!(
            p.settings_path(),
            PathBuf::from("/opt/pi-agent/settings.json")
        );
        assert_eq!(p.auth_path(), PathBuf::from("/opt/pi-agent/auth.json"));
        assert_eq!(p.sessions_dir(), PathBuf::from("/opt/pi-agent/sessions"));
        assert_eq!(p.prompts_dir(), PathBuf::from("/opt/pi-agent/prompts"));
    }
}

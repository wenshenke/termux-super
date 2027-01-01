//! Shared helpers for the headless `agent-cli` entry point.

use std::path::PathBuf;

/// Parsed command-line arguments.
#[derive(Debug, Clone, Default)]
pub struct CliArgs {
    /// Override agent home directory (`--home` / `AGENT_HOME`).
    pub home: Option<PathBuf>,
    /// Working directory for the session (`--cwd`).
    pub cwd: Option<String>,
    /// One-shot prompt text (`--prompt`).
    pub prompt: Option<String>,
    /// Existing session file to resume (`--session`).
    pub session: Option<PathBuf>,
    /// If set, run the JSON-RPC Unix socket server on this path (`--rpc`).
    pub rpc: Option<PathBuf>,
    /// Emit raw `AgentEvent` JSON lines (`--json-events`).
    pub json_events: bool,
    /// Print usage (`--help`).
    pub help: bool,
}

const USAGE: &str = "agent-cli [--home <dir>] [--cwd <dir>] --prompt <text> [--session <file>] [--rpc <socket>] [--json-events] [--help]";

/// Parse a raw argv list (excluding the program name).
pub fn parse_cli(args: Vec<String>) -> Result<CliArgs, String> {
    let mut out = CliArgs::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--help" | "-h" => out.help = true,
            "--json-events" => out.json_events = true,
            "--home" => {
                i += 1;
                out.home = Some(
                    args.get(i)
                        .ok_or_else(|| "--home requires a directory".to_string())?
                        .into(),
                );
            }
            "--cwd" => {
                i += 1;
                out.cwd = Some(
                    args.get(i)
                        .ok_or_else(|| "--cwd requires a directory".to_string())?
                        .clone(),
                );
            }
            "--prompt" => {
                i += 1;
                out.prompt = Some(
                    args.get(i)
                        .ok_or_else(|| "--prompt requires text".to_string())?
                        .clone(),
                );
            }
            "--session" => {
                i += 1;
                out.session = Some(
                    args.get(i)
                        .ok_or_else(|| "--session requires a file path".to_string())?
                        .into(),
                );
            }
            "--rpc" => {
                i += 1;
                out.rpc = Some(
                    args.get(i)
                        .ok_or_else(|| "--rpc requires a socket path".to_string())?
                        .into(),
                );
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(out)
}

/// Usage string printed by `--help`.
pub fn usage() -> &'static str {
    USAGE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prompt_and_flags() {
        let args = parse_cli(vec![
            "--home".to_string(),
            "/tmp/agent-home".to_string(),
            "--cwd".to_string(),
            "/tmp".to_string(),
            "--prompt".to_string(),
            "hello".to_string(),
            "--json-events".to_string(),
        ])
        .unwrap();
        assert_eq!(args.home, Some(PathBuf::from("/tmp/agent-home")));
        assert_eq!(args.cwd, Some("/tmp".to_string()));
        assert_eq!(args.prompt, Some("hello".to_string()));
        assert!(args.json_events);
        assert!(args.rpc.is_none());
    }

    #[test]
    fn parses_rpc_mode() {
        let args = parse_cli(vec!["--rpc".to_string(), "/tmp/agent.sock".to_string()]).unwrap();
        assert_eq!(args.rpc, Some(PathBuf::from("/tmp/agent.sock")));
    }

    #[test]
    fn missing_value_is_error() {
        assert!(parse_cli(vec!["--prompt".to_string()]).is_err());
    }

    #[test]
    fn unknown_argument_is_error() {
        assert!(parse_cli(vec!["--bogus".to_string()]).is_err());
    }
}

//! Shizuku (`rish`) one-shot channel.
//!
//! Unlike Root, Shizuku hands over a single elevated shell per invocation; the
//! channel runs `rish -c '<script>'` and captures merged output. A missing
//! `rish` binary yields [`FileEngineError::ToolUnavailable`] with an install hint.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Command;

use crate::error::{FileEngineError, FileEngineResult};
use crate::privilege::root::ChannelResponse;

/// Factory building the `rish` child command. Injectable for tests.
pub type RishFactory = Arc<dyn Fn(&str) -> Command + Send + Sync>;

/// Shizuku one-shot execution channel.
#[derive(Clone)]
pub struct RishChannel {
    rish_path: String,
    factory: Option<RishFactory>,
    timeout: Duration,
}

impl RishChannel {
    /// Use the `rish` binary resolved from `PATH`.
    pub fn new() -> Self {
        Self {
            rish_path: "rish".to_string(),
            factory: None,
            timeout: Duration::from_secs(15),
        }
    }

    /// Override the `rish` binary path.
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.rish_path = path.into();
        self
    }

    /// Inject a command factory (tests).
    pub fn with_factory(mut self, factory: RishFactory) -> Self {
        self.factory = Some(factory);
        self
    }

    /// Run one script through `rish -c`.
    pub async fn exec(&self, script: &str) -> FileEngineResult<ChannelResponse> {
        let mut cmd = match &self.factory {
            Some(f) => f(script),
            None => {
                let mut c = Command::new(&self.rish_path);
                c.arg("-c").arg(script);
                c
            }
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let child = cmd.spawn().map_err(|e| {
            FileEngineError::tool_unavailable(
                "rish",
                format!("未找到 Shizuku rish 通道：{e}（请在 Shizuku 中启动服务后重试）"),
            )
        })?;

        let output = tokio::time::timeout(self.timeout, child.wait_with_output()).await;

        match output {
            Ok(Ok(out)) => Ok(ChannelResponse {
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                exit_code: out.status.code().unwrap_or(-1),
            }),
            Ok(Err(e)) => Err(FileEngineError::Toolchain(e.to_string())),
            Err(_) => Err(FileEngineError::Cancelled),
        }
    }
}

impl Default for RishChannel {
    fn default() -> Self {
        Self::new()
    }
}

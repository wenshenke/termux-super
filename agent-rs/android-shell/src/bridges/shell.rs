//! Shell runner: wraps the core `LocalShellRunner` and injects the Termux
//! environment (`HOME`, `PREFIX`, `PATH`) plus the default working directory.

use std::path::Path;

use agent_core::shell::LocalShellRunner;
use async_trait::async_trait;
use bridge_api::error::BridgeError;
use bridge_api::shell::{OutputCallback, ShellOutput, ShellRequest, ShellRunner};

/// Headless shell preloaded with the Termux layout passed by `nativeInit`.
pub struct AndroidShellRunner {
    inner: LocalShellRunner,
    home: String,
    prefix: String,
}

impl AndroidShellRunner {
    pub fn new(home: String, prefix: String) -> Self {
        Self {
            inner: LocalShellRunner,
            home,
            prefix,
        }
    }

    fn default_path(&self) -> String {
        format!("{}/bin:/usr/bin:/bin:/usr/local/bin", self.prefix)
    }
}

#[async_trait]
impl ShellRunner for AndroidShellRunner {
    async fn run(
        &self,
        mut request: ShellRequest,
        on_output: OutputCallback,
    ) -> Result<ShellOutput, BridgeError> {
        request
            .env
            .entry("HOME".to_owned())
            .or_insert_with(|| self.home.clone());
        request
            .env
            .entry("PREFIX".to_owned())
            .or_insert_with(|| self.prefix.clone());
        request
            .env
            .entry("PATH".to_owned())
            .or_insert_with(|| self.default_path());
        if request.workdir.is_none() {
            request.workdir = Some(self.home.clone());
        }
        if request.shell_path.is_none() {
            let bundled_bash = Path::new(&self.prefix).join("bin/bash");
            if bundled_bash.exists() {
                request.shell_path = Some(bundled_bash.to_string_lossy().into_owned());
            }
        }
        self.inner.run(request, on_output).await
    }
}

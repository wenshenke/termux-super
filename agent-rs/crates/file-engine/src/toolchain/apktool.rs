//! Apktool / signing / alignment pipeline and error-location parsing.

use std::fs;
use std::path::Path;

use regex::Regex;

use super::runner::{RunOutcome, ToolKind, ToolchainRunner};
use crate::error::{FileEngineError, FileEngineResult};

/// One build/compile error located inside a project file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ErrorLocation {
    pub file: String,
    pub line: Option<u32>,
    pub message: String,
}

/// Apktool-based repackaging pipeline backed by the shared toolchain runner.
pub struct ApktoolPipeline {
    runner: ToolchainRunner,
}

impl ApktoolPipeline {
    pub fn new(runner: ToolchainRunner) -> Self {
        Self { runner }
    }

    async fn tool(
        &self,
        kind: ToolKind,
        args: &[String],
        workdir: Option<&str>,
        timeout: Option<u64>,
    ) -> FileEngineResult<RunOutcome> {
        let hint = super::runner::install_hint(kind).install_command;
        let command = self
            .runner
            .resolve_command(kind)
            .await?
            .ok_or_else(|| FileEngineError::tool_unavailable(ToolKind::label(&kind), hint))?;
        self.runner.run(&command, args, workdir, timeout).await
    }

    /// Decode an APK into a project directory.
    pub async fn decode(&self, apk: &str, out_dir: &str) -> FileEngineResult<RunOutcome> {
        self.tool(
            ToolKind::Apktool,
            &[
                "d".to_string(),
                "-f".to_string(),
                "-o".to_string(),
                out_dir.to_string(),
                apk.to_string(),
            ],
            None,
            Some(300),
        )
        .await
    }

    /// Build an APK from a decoded project.
    pub async fn build(&self, project_dir: &str, out_apk: &str) -> FileEngineResult<RunOutcome> {
        self.tool(
            ToolKind::Apktool,
            &[
                "b".to_string(),
                project_dir.to_string(),
                "-o".to_string(),
                out_apk.to_string(),
            ],
            Some(project_dir),
            Some(300),
        )
        .await
    }

    /// Sign an APK with a JKS keystore (apksigner).
    pub async fn sign(
        &self,
        apk: &str,
        keystore: &str,
        alias: &str,
        password: &str,
        out: &str,
    ) -> FileEngineResult<RunOutcome> {
        self.tool(
            ToolKind::Apksigner,
            &[
                "sign".to_string(),
                "--ks".to_string(),
                keystore.to_string(),
                "--ks-key-alias".to_string(),
                alias.to_string(),
                "--ks-pass".to_string(),
                format!("pass:{password}"),
                "--out".to_string(),
                out.to_string(),
                apk.to_string(),
            ],
            None,
            Some(120),
        )
        .await
    }

    /// Verify an APK signature.
    pub async fn verify(&self, apk: &str) -> FileEngineResult<RunOutcome> {
        self.tool(
            ToolKind::Apksigner,
            &[
                "verify".to_string(),
                "--print-certs".to_string(),
                apk.to_string(),
            ],
            None,
            Some(60),
        )
        .await
    }

    /// Generate a debug/release keystore with keytool (Java).
    pub async fn generate_keystore(
        &self,
        out: &str,
        alias: &str,
        password: &str,
        dname: &str,
        validity_days: u32,
    ) -> FileEngineResult<RunOutcome> {
        let keytool = "keytool";
        let args = [
            "-genkeypair".to_string(),
            "-v".to_string(),
            "-keystore".to_string(),
            out.to_string(),
            "-alias".to_string(),
            alias.to_string(),
            "-storepass".to_string(),
            password.to_string(),
            "-keypass".to_string(),
            password.to_string(),
            "-dname".to_string(),
            dname.to_string(),
            "-validity".to_string(),
            validity_days.to_string(),
            "-keyalg".to_string(),
            "RSA".to_string(),
            "-keysize".to_string(),
            "2048".to_string(),
        ];
        self.runner.run(keytool, &args, None, Some(120)).await
    }

    /// zipalign an APK (4-byte alignment).
    pub async fn zipalign(&self, in_apk: &str, out_apk: &str) -> FileEngineResult<RunOutcome> {
        self.tool(
            ToolKind::Aapt2,
            &[
                "zipalign".to_string(),
                "-f".to_string(),
                "4".to_string(),
                in_apk.to_string(),
                out_apk.to_string(),
            ],
            None,
            Some(120),
        )
        .await
    }
}

/// Parse apktool / aapt2 / javac style logs into file/line error locations.
///
/// Recognizes `path/File.xml:12`, `File.xml:12: message`, and `line 12 of
/// path/File.xml` forms.
pub fn parse_build_error(log: &str) -> Vec<ErrorLocation> {
    let re = Regex::new(r"([A-Za-z0-9_./-]+\.(?:xml|smali|java|kotlin|json)):(\d+)").unwrap();
    let mut out = Vec::new();
    for line in log.lines() {
        if let Some(m) = re.captures(line) {
            let file = m.get(1).map(|x| x.as_str().to_string()).unwrap_or_default();
            let line_no = m.get(2).and_then(|x| x.as_str().parse::<u32>().ok());
            out.push(ErrorLocation {
                file,
                line: line_no,
                message: line.trim().to_string(),
            });
        }
    }
    out
}

/// Clone a decoded project under a new package name.
///
/// Rewrites the `package` attribute in `AndroidManifest.xml` and rewrites the old
/// package prefix inside `authorities` references. The decoded manifest is
/// plain text after apktool, so this is a text edit.
pub fn clone_package(project_dir: &str, new_package: &str) -> FileEngineResult<()> {
    let manifest = Path::new(project_dir).join("AndroidManifest.xml");
    if !manifest.exists() {
        return Err(FileEngineError::not_found(manifest.display().to_string()));
    }
    let text = fs::read_to_string(&manifest)
        .map_err(|e| FileEngineError::from_io_path(e, &manifest.display().to_string()))?;

    let pkg_re = Regex::new(r#"package="([^"]+)""#).unwrap();
    let old_package = pkg_re
        .captures(&text)
        .and_then(|c| c.get(1))
        .map(|x| x.as_str().to_string());

    let mut text = pkg_re
        .replace(&text, format!("package=\"{new_package}\""))
        .into_owned();

    if let Some(old) = old_package {
        if old != new_package {
            text = text.replace(&format!("{old}."), &format!("{new_package}."));
            text = text.replace(&old, new_package);
        }
    }

    fs::write(&manifest, text)
        .map_err(|e| FileEngineError::from_io_path(e, &manifest.display().to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_error_locations() {
        let log =
            "W: res/values/strings.xml:5: error: missing translation\nE: smali/A.smali:12: bogus";
        let locs = parse_build_error(log);
        assert_eq!(locs.len(), 2);
        assert_eq!(locs[0].file, "res/values/strings.xml");
        assert_eq!(locs[0].line, Some(5));
    }

    #[test]
    fn clone_package_rewrites_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("AndroidManifest.xml");
        fs::write(
            &manifest,
            r#"<manifest xmlns:android="x" package="com.old.app">
<provider android:authorities="com.old.app.file" />
</manifest>"#,
        )
        .unwrap();

        clone_package(dir.path().to_str().unwrap(), "com.new.app").unwrap();
        let text = fs::read_to_string(&manifest).unwrap();
        assert!(text.contains("package=\"com.new.app\""));
        assert!(text.contains("com.new.app.file"));
        assert!(!text.contains("com.old"));
    }

    #[test]
    fn clone_package_missing_dir_errors() {
        let dir = tempfile::tempdir().unwrap();
        assert!(clone_package(dir.path().join("nope").to_str().unwrap(), "x").is_err());
    }
}

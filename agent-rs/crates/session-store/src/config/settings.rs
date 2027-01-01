//! `settings.json` schema (design 11.3).
//!
//! All fields tolerate being absent (`#[serde(default)]`), unknown fields are
//! ignored (forward-compatible reads), and defaults match the design table.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use agent_protocol::ThinkingLevel;

/// Dual-queue consumption mode for steering / follow-up messages (design 4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConsumptionMode {
    /// Consume one queued message per turn.
    #[default]
    OneAtATime,
    /// Drain the whole queue before continuing.
    All,
}

/// External subprocess extension launch configuration (design 6.2.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExternalExtensionConfig {
    /// Unique extension name.
    pub name: String,
    /// Whether the extension is enabled.
    pub enabled: bool,
    /// Executable command (absent for built-in extensions configured here).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Extra command-line arguments.
    pub args: Vec<String>,
    /// Per-request timeout in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl Default for ExternalExtensionConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            command: None,
            args: Vec::new(),
            timeout_ms: None,
        }
    }
}

/// Browser extension runtime settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    /// Idle minutes before the `:browser` process is reclaimed. `0` = reclaim
    /// immediately on exit; negative = never reclaim automatically.
    pub idle_timeout_minutes: i32,
    /// Whether WebView remote debugging / CDP is enabled.
    pub web_contents_debugging: bool,
    /// Custom user agent; empty string uses the default mobile UA.
    pub custom_user_agent: String,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            idle_timeout_minutes: 10,
            web_contents_debugging: true,
            custom_user_agent: String::new(),
        }
    }
}

/// Full `settings.json` configuration (design 11.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Default provider selected on first launch (optional until guided setup).
    pub default_provider: Option<String>,
    /// Default model id selected on first launch.
    pub default_model: Option<String>,
    /// Default reasoning / thinking level.
    pub thinking_level: ThinkingLevel,
    /// Steering queue consumption mode.
    pub steering_mode: ConsumptionMode,
    /// Follow-up queue consumption mode.
    pub follow_up_mode: ConsumptionMode,
    /// Context window ratio at which auto-compaction triggers (0..=1).
    pub compaction_threshold_ratio: f32,
    /// Number of recent tokens kept verbatim when compacting.
    pub keep_recent_tokens_on_compact: u64,
    /// New session working directory. The literal `$HOME` is resolved by the
    /// caller; this crate never hard-codes an Android home path.
    pub default_cwd: String,
    /// Prefix command prepended to every bash execution.
    pub bash_command_prefix: String,
    /// Non-sensitive extra environment variables for bash subprocesses.
    pub bash_extra_env: BTreeMap<String, String>,
    /// Whether `PI_*` session metadata is exposed to bash subprocesses.
    pub expose_session_env: bool,
    /// Enabled built-in native extensions.
    pub enabled_extensions: Vec<String>,
    /// Whether the `tool_search` meta-tool is active by default.
    pub tool_search_enabled: bool,
    /// Whether the minimal extension domain hint is appended to the system prompt.
    pub extension_hint_in_prompt: bool,
    /// Additional directories scanned for skills.
    pub skills_extra_dirs: Vec<String>,
    /// External subprocess extensions and their launch overrides.
    pub external_extensions: Vec<ExternalExtensionConfig>,
    /// Browser extension runtime settings.
    pub browser: BrowserSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_provider: None,
            default_model: None,
            thinking_level: ThinkingLevel::Off,
            steering_mode: ConsumptionMode::OneAtATime,
            follow_up_mode: ConsumptionMode::OneAtATime,
            compaction_threshold_ratio: 0.80,
            keep_recent_tokens_on_compact: 20_000,
            default_cwd: "$HOME".to_string(),
            bash_command_prefix: String::new(),
            bash_extra_env: BTreeMap::new(),
            expose_session_env: true,
            enabled_extensions: vec![
                "terminal".to_string(),
                "browser".to_string(),
                "files-ui".to_string(),
            ],
            tool_search_enabled: true,
            extension_hint_in_prompt: true,
            skills_extra_dirs: Vec::new(),
            external_extensions: Vec::new(),
            browser: BrowserSettings::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_table() {
        let s = Settings::default();
        assert_eq!(s.thinking_level, ThinkingLevel::Off);
        assert_eq!(s.steering_mode, ConsumptionMode::OneAtATime);
        assert_eq!(s.follow_up_mode, ConsumptionMode::OneAtATime);
        assert!((s.compaction_threshold_ratio - 0.80).abs() < f32::EPSILON);
        assert_eq!(s.keep_recent_tokens_on_compact, 20_000);
        assert_eq!(s.default_cwd, "$HOME");
        assert!(s.bash_command_prefix.is_empty());
        assert!(s.bash_extra_env.is_empty());
        assert!(s.expose_session_env);
        assert_eq!(
            s.enabled_extensions,
            vec!["terminal", "browser", "files-ui"]
        );
        assert!(s.tool_search_enabled);
        assert!(s.extension_hint_in_prompt);
        assert!(s.skills_extra_dirs.is_empty());
        assert!(s.external_extensions.is_empty());
        assert_eq!(s.browser.idle_timeout_minutes, 10);
        assert!(s.browser.web_contents_debugging);
        assert!(s.browser.custom_user_agent.is_empty());
        assert!(s.default_provider.is_none());
        assert!(s.default_model.is_none());
    }

    #[test]
    fn empty_json_yields_defaults_and_unknown_fields_ignored() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, Settings::default());

        let messy = r#"{
            "defaultProvider": "deepseek",
            "futureUnknownField": 42,
            "browser": { "idleTimeoutMinutes": 5, "another": "x" },
            "externalExtensions": [ { "name": "x", "enabled": false } ]
        }"#;
        let s: Settings = serde_json::from_str(messy).unwrap();
        assert_eq!(s.default_provider.as_deref(), Some("deepseek"));
        assert_eq!(s.browser.idle_timeout_minutes, 5);
        assert_eq!(s.external_extensions.len(), 1);
        assert!(!s.external_extensions[0].enabled);
    }

    #[test]
    fn wire_names_are_camel_case() {
        let s = Settings::default();
        let v = serde_json::to_value(&s).unwrap();
        assert!(v.get("defaultProvider").is_some());
        assert!(v.get("compactionThresholdRatio").is_some());
        assert!(v.get("keepRecentTokensOnCompact").is_some());
        assert!(v.get("bashExtraEnv").is_some());
        assert!(v.get("enabledExtensions").is_some());
        assert!(v.get("toolSearchEnabled").is_some());
        assert!(v.get("extensionHintInPrompt").is_some());
        assert!(v.get("skillsExtraDirs").is_some());
        assert!(v.get("externalExtensions").is_some());
    }
}

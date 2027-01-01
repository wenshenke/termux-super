//! System prompt composition (design 6.3.2). Progressive disclosure: only the
//! prompt snippets / guidelines of *active* tools are injected; skills are
//! listed by name + path only; the detailed skill body is read on demand via
//! the `read` tool.

use agent_protocol::ToolDeclaration;

use crate::tools::Tool;

/// Stable prompt parts that do not change while the active tool set changes.
#[derive(Debug, Clone, Default)]
pub struct SystemPromptParts {
    /// Base persona + Termux environment facts (~250-350 tokens).
    pub base_instructions: String,
    /// Optional short directory of available extension tool domains (~60-100 tokens).
    pub extension_hint: Option<String>,
    /// `<skills>` index: one line per discovered skill with name, description and path.
    pub skills_index: Option<String>,
}

/// Compose the full system prompt for a given active tool set.
///
/// Layout:
/// ```text
/// <base instructions>
///
/// <tools>
/// - bash: <prompt_snippet>
/// ...
/// </tools>
///
/// <rules>
/// - <prompt_guideline from an active tool>
/// ...
/// </rules>
///
/// <extension hint (optional)>
///
/// <skills index (optional)>
/// ```
/// The output is deterministic for a given input so the prompt prefix stays
/// cache-friendly across turns while the active tool set is unchanged.
pub fn compose_system_prompt(
    parts: &SystemPromptParts,
    active_tools: &[ToolDeclaration],
) -> String {
    let mut out = parts.base_instructions.trim().to_string();

    let snippets: Vec<String> = active_tools
        .iter()
        .filter_map(|t| {
            let snippet = t
                .prompt_snippet
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| first_sentence(&t.description));
            if snippet.is_empty() {
                None
            } else {
                Some(format!("- {}: {}", t.name, snippet.trim()))
            }
        })
        .collect();
    if !snippets.is_empty() {
        out.push_str("\n\n<tools>\n");
        out.push_str(&snippets.join("\n"));
        out.push_str("\n</tools>");
    }

    let rules: Vec<String> = active_tools
        .iter()
        .flat_map(|t| t.prompt_guidelines.iter())
        .map(|g| g.trim())
        .filter(|g| !g.is_empty())
        .map(|g| format!("- {g}"))
        .collect();
    if !rules.is_empty() {
        out.push_str("\n\n<rules>\n");
        out.push_str(&rules.join("\n"));
        out.push_str("\n</rules>");
    }

    if let Some(hint) = &parts.extension_hint {
        if !hint.trim().is_empty() {
            out.push_str("\n\n");
            out.push_str(hint.trim());
        }
    }

    if let Some(skills) = &parts.skills_index {
        if !skills.trim().is_empty() {
            out.push_str("\n\n<skills>\n");
            out.push_str(skills.trim());
            out.push_str("\n</skills>");
        }
    }

    out
}

/// Compose the prompt for a concrete active tool list.
pub fn compose_system_prompt_for_tools(
    parts: &SystemPromptParts,
    active_tools: &[std::sync::Arc<dyn Tool>],
) -> String {
    let decls: Vec<ToolDeclaration> = active_tools.iter().map(|t| t.declaration()).collect();
    compose_system_prompt(parts, &decls)
}

fn first_sentence(description: &str) -> String {
    let trimmed = description.trim();
    match trimmed.find(['。', '.', '\n']) {
        Some(idx) => trimmed[..=idx].trim_end_matches('\n').to_string(),
        None => trimmed.to_string(),
    }
}

/// Default base instructions: persona + the hard Termux environment facts
/// (design 6.3.2 item 1). Kept short; detailed survival tips live in the
/// bundled `termux-basics` skill.
pub const DEFAULT_BASE_PROMPT: &str = "You are a minimal coding agent running inside an Android Termux native Linux environment. \
You have the full permissions of the Termux app UID and act directly on the real shell and filesystem: no confirmation prompts, no sandbox, no path virtualization.\n\
Environment facts:\n\
- $HOME is /data/data/com.termux/files/home and $PREFIX is /data/data/com.termux/files/usr; Termux binaries live in $PREFIX/bin.\n\
- Install packages with `pkg install` (not apt), use $PREFIX/bin as PATH root.\n\
- Temp files belong in $TMPDIR ($PREFIX/tmp), not /tmp.\n\
- There is no systemd: background services run via tmux or nohup; check with `ps`.\n\
- Root is only available if `su` actually works; never assume it.\n\
- Prefer the `bash` tool with absolute paths for real work; use deferred tools via `tool_search` when a task needs the visible terminal, the built-in browser, or the file manager UI.";

/// Convenience: default parts with the bundled default base prompt.
pub fn default_prompt_parts(
    extension_hint: Option<String>,
    skills_index: Option<String>,
) -> SystemPromptParts {
    SystemPromptParts {
        base_instructions: DEFAULT_BASE_PROMPT.to_string(),
        extension_hint,
        skills_index,
    }
}

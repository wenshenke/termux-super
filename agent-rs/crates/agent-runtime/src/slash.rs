//! Built-in slash command resolution (design 8.2). Extension commands and
//! prompt templates are delegated to the extension host by the runtime.

use agent_protocol::AgentMessage;

/// Outcome of resolving a `/xxx` input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashOutcome {
    /// `/new` — start a fresh session.
    NewSession,
    /// `/compact [说明]` — manual compaction with optional retained-focus notes.
    Compact { instructions: Option<String> },
    /// Open a UI panel (no model call).
    OpenPanel { ui_action: String },
    /// `/skill:<name>` — load the skill body as a prompt.
    Skill { name: String },
    /// Fall back to the raw text as an ordinary prompt.
    Prompt { text: String },
    /// No built-in match; let the extension host / template resolver decide.
    Defer,
}

fn split_command(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim().strip_prefix('/')?;
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let name = parts.next().unwrap_or_default();
    let args = parts.next().unwrap_or_default().trim();
    Some((name, args))
}

/// Resolve a built-in slash command. `None` means the input is not a slash
/// command at all; [`SlashOutcome::Defer`] means it matched the slash shape
/// but no built-in handler owns it.
pub fn resolve(raw: &str) -> SlashOutcome {
    let Some((name, args)) = split_command(raw) else {
        return SlashOutcome::Prompt {
            text: raw.to_string(),
        };
    };

    match name {
        "new" => SlashOutcome::NewSession,
        "compact" => SlashOutcome::Compact {
            instructions: (!args.is_empty()).then(|| args.to_string()),
        },
        "model" => SlashOutcome::OpenPanel {
            ui_action: "open_model_panel".to_string(),
        },
        "tree" => SlashOutcome::OpenPanel {
            ui_action: "open_tree_panel".to_string(),
        },
        "tools" => SlashOutcome::OpenPanel {
            ui_action: "open_tools_panel".to_string(),
        },
        "skills" => SlashOutcome::OpenPanel {
            ui_action: "open_skills_panel".to_string(),
        },
        "settings" => SlashOutcome::OpenPanel {
            ui_action: "open_settings_panel".to_string(),
        },
        other => {
            if let Some(skill) = other.strip_prefix("skill:") {
                if !skill.is_empty() {
                    return SlashOutcome::Skill {
                        name: skill.to_string(),
                    };
                }
            }
            SlashOutcome::Defer
        }
    }
}

/// Build the user message for a skill prompt: the skill body is injected as a
/// plain user turn (progressive disclosure: the body is read on demand).
pub fn skill_prompt_body(skill_name: &str, body: &str) -> AgentMessage {
    AgentMessage::user_text(format!(
        "请按照技能「{skill_name}」的说明执行后续任务。技能说明如下：\n\n{body}"
    ))
}

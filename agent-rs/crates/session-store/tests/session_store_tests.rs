//! Integration tests for the session-store crate: U13 (tree branches),
//! U14 (non-destructive compaction, no orphan tool calls), U15 (corrupt
//! trailing line recovery), config persistence, fork and session listing.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::Duration;

use session_store::agent_protocol::{
    AgentMessage, AssistantContent, ThinkingLevel, ToolResultContent,
};
use session_store::{
    list_sessions, plan_compaction, AgentPaths, AuthStore, ConfigStore, EntryBody, SessionFile,
    Settings,
};

fn user(text: &str) -> AgentMessage {
    AgentMessage::user_text(text)
}

fn assistant_call(id: &str, name: &str) -> AgentMessage {
    AgentMessage::Assistant {
        content: vec![AssistantContent::ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            arguments_json: "{}".to_string(),
            raw_arguments: None,
        }],
        api: None,
        provider: None,
        model: None,
        usage: None,
        stop_reason: None,
        error_message: None,
        timestamp: 0,
    }
}

fn tool_result(id: &str, name: &str) -> AgentMessage {
    AgentMessage::ToolResult {
        tool_call_id: id.to_string(),
        tool_name: name.to_string(),
        content: vec![ToolResultContent::text("ok")],
        is_error: false,
        details: None,
        timestamp: 0,
    }
}

// ---- U13 -----------------------------------------------------------------

#[test]
fn u13_tree_branches_and_navigation_is_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/enc/s1.jsonl");
    let mut file = SessionFile::create_new(&path, "/home".into(), "s1".into()).unwrap();

    // Node A (root of the conversation).
    let a = file.append_message(user("A question")).unwrap();

    // Branch B: navigate back to A, then append B1, B2.
    file.navigate_tree(&a.id).unwrap();
    let b1 = file.append_message(user("B one")).unwrap();
    let b2 = file.append_message(user("B two")).unwrap();

    // Branch C: navigate back to A, append C1.
    file.navigate_tree(&a.id).unwrap();
    let c1 = file.append_message(user("C one")).unwrap();

    // Context at B2 contains only A → B messages, not C.
    let ctx_b = file.build_context(&b2.id).unwrap();
    let texts: Vec<String> = ctx_b.messages.iter().map(|m| m.plain_text()).collect();
    assert!(texts.contains(&"A question".to_string()));
    assert!(texts.contains(&"B one".to_string()));
    assert!(texts.contains(&"B two".to_string()));
    assert!(!texts.contains(&"C one".to_string()));
    assert_eq!(ctx_b.leaf_chain_ids.len(), 3);

    // Context at C1 contains only A → C.
    let ctx_c = file.build_context(&c1.id).unwrap();
    let texts_c: Vec<String> = ctx_c.messages.iter().map(|m| m.plain_text()).collect();
    assert!(texts_c.contains(&"C one".to_string()));
    assert!(!texts_c.contains(&"B one".to_string()));

    // Disk retains the whole tree: reopen and both branches are intact.
    let reopened = SessionFile::open(&path).unwrap();
    assert_eq!(reopened.entries().len(), 4);
    assert_eq!(reopened.branch_children(&a.id).len(), 2);
    assert!(reopened
        .branch_children(&a.id)
        .iter()
        .any(|e| e.id == b1.id));
    assert!(reopened
        .branch_children(&a.id)
        .iter()
        .any(|e| e.id == c1.id));

    // UI view at B also excludes C.
    let ui = reopened.build_ui_messages(&b2.id).unwrap();
    assert!(ui
        .iter()
        .any(|m| matches!(m, session_store::agent_protocol::UiMessage::User { .. })));
    assert_eq!(ui.len(), 3);
}

// ---- U14 -----------------------------------------------------------------

#[test]
fn u14_compaction_is_non_destructive_and_preserves_pairs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/enc/s1.jsonl");
    let mut file = SessionFile::create_new(&path, "/home".into(), "s1".into()).unwrap();

    file.append_message(user("old question one")).unwrap();
    file.append_message(assistant_call("call-1", "bash"))
        .unwrap();
    file.append_message(tool_result("call-1", "bash")).unwrap();
    file.append_message(user("old question two")).unwrap();
    file.append_message(assistant_call("call-2", "read"))
        .unwrap();
    file.append_message(tool_result("call-2", "read")).unwrap();
    file.append_message(user("tail message")).unwrap();

    let before_lines = fs::read_to_string(&path).unwrap().lines().count();

    // Gather persisted messages and plan the split with a tight token budget.
    let persisted: Vec<AgentMessage> = file
        .entries()
        .iter()
        .filter_map(|e| match &e.body {
            EntryBody::Message { message } => Some(message.clone()),
            _ => None,
        })
        .collect();
    let plan = plan_compaction(&persisted, 40);
    assert!(
        plan.keep_from_index > 0,
        "budget should drop the early messages"
    );
    let first_kept = file.entries()[plan.keep_from_index].id.clone();

    let compaction_entry = file
        .append_compaction(
            "summary of the folded history".into(),
            first_kept,
            plan.tokens_before,
        )
        .unwrap();

    // Original history is preserved: exactly one line appended.
    let after_lines = fs::read_to_string(&path).unwrap().lines().count();
    assert_eq!(after_lines, before_lines + 1);

    let ctx = file.build_context(&compaction_entry.id).unwrap();
    let compaction = ctx.compaction.expect("compaction marker must be present");
    assert_eq!(compaction.summary, "summary of the folded history");

    // The summary is injected as a system message as the first context message.
    match &ctx.messages[0] {
        AgentMessage::System { content, .. } => {
            assert!(content.contains("summary of the folded history"));
        }
        other => panic!("expected system summary message, got {other:?}"),
    }

    // Recent messages are still present verbatim.
    let texts: Vec<String> = ctx.messages.iter().map(|m| m.plain_text()).collect();
    assert!(texts.contains(&"tail message".to_string()));

    // Every kept toolResult has a matching kept toolCall.
    let kept_calls: Vec<&str> = ctx
        .messages
        .iter()
        .flat_map(|m| m.tool_calls().into_iter().map(|c| c.id))
        .collect();
    for m in &ctx.messages {
        if let AgentMessage::ToolResult { tool_call_id, .. } = m {
            assert!(
                kept_calls.contains(&tool_call_id.as_str()),
                "orphan toolResult {tool_call_id}"
            );
        }
    }

    // Backtracking to a pre-compaction node still yields the original history,
    // with no compaction marker injected.
    let old_node = file
        .entries()
        .iter()
        .find(|e| match &e.body {
            EntryBody::Message { message } => message.plain_text() == "old question one",
            _ => false,
        })
        .unwrap()
        .id
        .clone();
    let ctx_old = file.build_context(&old_node).unwrap();
    assert!(ctx_old.compaction.is_none());
    let old_texts: Vec<String> = ctx_old.messages.iter().map(|m| m.plain_text()).collect();
    assert!(old_texts.contains(&"old question one".to_string()));
}

// ---- U15 -----------------------------------------------------------------

#[test]
fn u15_corrupt_trailing_line_recovers_last_valid_leaf() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/enc/s1.jsonl");
    let mut file = SessionFile::create_new(&path, "/home".into(), "s1".into()).unwrap();
    file.append_message(user("first message")).unwrap();
    let leaf = file.leaf_id().to_string();

    // Half-written trailing line (simulates a power loss mid-write).
    {
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(
            f,
            "{{\"type\":\"message\",\"id\":\"broken\",\"parentId\":\"{}\"",
            leaf
        )
        .unwrap();
    }

    let reopened = SessionFile::open(&path).unwrap();
    assert_eq!(
        reopened.leaf_id(),
        leaf,
        "must recover to the last valid entry"
    );
    let ctx = reopened.build_context(&leaf).unwrap();
    assert_eq!(ctx.messages.len(), 1);
    assert_eq!(ctx.messages[0].plain_text(), "first message");
}

// ---- Config persistence ---------------------------------------------------

#[test]
fn corrupt_config_is_backed_up_and_falls_back_to_default() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AgentPaths::new(dir.path());
    fs::write(paths.settings_path(), "{ this is not valid json").unwrap();

    let store = ConfigStore::load_from(dir.path()).unwrap();
    assert_eq!(store.settings(), &Settings::default());
    assert!(paths.settings_path().with_extension("json.bak").exists());

    // The corrupt bytes were preserved in the backup.
    let backup = fs::read_to_string(paths.settings_path().with_extension("json.bak")).unwrap();
    assert!(backup.contains("not valid json"));
}

#[test]
fn config_atomic_write_leaves_no_tmp_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = ConfigStore::load_from(dir.path()).unwrap();
    let settings = Settings {
        default_provider: Some("deepseek".into()),
        ..Default::default()
    };
    store.set_settings(settings).unwrap();

    let tmp = dir.path().join("settings.tmp");
    assert!(!tmp.exists(), "atomic write must leave no .tmp file");

    let on_disk: Settings =
        serde_json::from_str(&fs::read_to_string(dir.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk.default_provider, Some("deepseek".to_string()));
}

#[test]
fn config_hot_reload_on_external_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = ConfigStore::load_from(dir.path()).unwrap();
    assert!(!store.reload_if_changed().unwrap());

    // External edit (e.g. vim in Termux).
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        dir.path().join("settings.json"),
        r#"{"defaultModel":"gpt-x","thinkingLevel":"high"}"#,
    )
    .unwrap();

    assert!(
        store.reload_if_changed().unwrap(),
        "external change must be detected"
    );
    assert_eq!(store.settings().default_model, Some("gpt-x".to_string()));
    assert_eq!(store.settings().thinking_level, ThinkingLevel::High);
    // Unmentioned fields keep their defaults.
    assert_eq!(store.settings().default_provider, None);
}

#[test]
fn auth_store_roundtrip_and_redacted_debug() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let mut auth = AuthStore::new();
    auth.set("openai", "sk-secret-123");
    auth.save_to(&path).unwrap();

    let loaded = AuthStore::load_from(&path).unwrap();
    assert_eq!(loaded.get("openai").as_deref(), Some("sk-secret-123"));
    let dbg = format!("{loaded:?}");
    assert!(!dbg.contains("sk-secret-123"));
}

// ---- Fork -----------------------------------------------------------------

#[test]
fn fork_to_file_clones_branch_without_touching_original() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/enc/s1.jsonl");
    let mut file = SessionFile::create_new(&path, "/home".into(), "s1".into()).unwrap();
    let a = file.append_message(user("A")).unwrap();
    let _b1 = file.append_message(user("B one")).unwrap();
    let b2 = file.append_message(user("B two")).unwrap();
    file.navigate_tree(&a.id).unwrap();
    file.append_message(user("C one")).unwrap();

    let fork_path = dir.path().join("sessions/fork/fork.jsonl");
    let fork = file.fork_to_file(&b2.id, &fork_path).unwrap();
    assert_eq!(fork.entries().len(), 3);
    assert_eq!(fork.leaf_id(), b2.id);
    assert_eq!(file.entries().len(), 4, "original session untouched");

    let reopened = SessionFile::open(&fork_path).unwrap();
    assert_eq!(reopened.entries().len(), 3);
    let ctx = reopened.build_context(&b2.id).unwrap();
    let texts: Vec<String> = ctx.messages.iter().map(|m| m.plain_text()).collect();
    assert!(texts.contains(&"B two".to_string()));
    assert!(!texts.contains(&"C one".to_string()));
}

// ---- Listing --------------------------------------------------------------

#[test]
fn list_sessions_extracts_metadata_and_paginates() {
    let dir = tempfile::tempdir().unwrap();
    let sessions = dir.path().join("sessions");

    let p1 = session_store::resolve_session_path(&sessions, "/home", "s1", 1_700_000_000_000);
    let mut f1 = SessionFile::create_new(&p1, "/home".into(), "s1".into()).unwrap();
    f1.append_message(user("hello there")).unwrap();
    f1.set_session_name(Some("First".into())).unwrap();

    let p2 = session_store::resolve_session_path(&sessions, "/home", "s2", 1_700_000_100_000);
    let mut f2 = SessionFile::create_new(&p2, "/home".into(), "s2".into()).unwrap();
    f2.append_message(user("second")).unwrap();

    let (list, total) = list_sessions(&sessions, 10, 0);
    assert_eq!(total, 2);
    assert_eq!(list.len(), 2);

    let first = list.iter().find(|e| e.session_id == "s1").unwrap();
    assert_eq!(first.name, Some("First".to_string()));
    assert_eq!(first.cwd, "/home");
    assert_eq!(first.message_count, 1);
    assert!(first.preview.as_deref().unwrap().contains("hello"));

    let (page, total2) = list_sessions(&sessions, 1, 0);
    assert_eq!(page.len(), 1);
    assert_eq!(total2, 2);
    let (_, total3) = list_sessions(&sessions, 1, 1);
    assert_eq!(total3, 2);
}

//! Facade-level interaction tests: IME bridge, tap -> command dispatch, back
//! navigation, event sequence deduplication and page-id contract.

use agent_protocol::{
    AgentCommand, AgentEvent, AgentEventPayload, SessionSnapshot, ThinkingLevel, UsageSummary,
};
use ui_core::{Point, ThemeMode, UiPrefs};
use ui_pages::{
    UiAction, UiApp, PAGE_AGENT, PAGE_BROWSER_FULLSCREEN_BOTTOM, PAGE_BROWSER_FULLSCREEN_TOP,
    PAGE_BROWSER_PANEL, PAGE_FILES, PAGE_TERMINAL_CHROME, PAGE_TERMINAL_NATIVE,
};

fn empty_snapshot() -> SessionSnapshot {
    SessionSnapshot {
        session_id: "facade".to_string(),
        session_name: None,
        session_file_path: None,
        cwd: "/".to_string(),
        leaf_id: "leaf".to_string(),
        branch_options: Vec::new(),
        provider: "p".to_string(),
        model_id: "m".to_string(),
        thinking_level: ThinkingLevel::Off,
        active_tool_names: Vec::new(),
        registered_tool_count: 0,
        run_state: agent_protocol::RunState::Idle,
        messages: Vec::new(),
        steering_queue: Vec::new(),
        follow_up_queue: Vec::new(),
        usage: UsageSummary::default(),
        extension_statuses: Default::default(),
        last_event_seq: 0,
    }
}

fn new_app() -> UiApp {
    let prefs = UiPrefs {
        theme_mode: ThemeMode::System,
        ..UiPrefs::default()
    };
    let mut app = UiApp::new(prefs, false);
    app.set_snapshot(empty_snapshot());
    app
}

fn event(seq: u64, payload: AgentEventPayload) -> AgentEvent {
    AgentEvent {
        seq,
        session_id: "facade".to_string(),
        timestamp: 1_000 + seq as i64,
        payload,
    }
}

#[test]
fn page_ids_match_spec() {
    assert_eq!(PAGE_AGENT, 1);
    assert_eq!(PAGE_TERMINAL_NATIVE, 2);
    assert_eq!(PAGE_FILES, 3);
    assert_eq!(PAGE_BROWSER_PANEL, 4);
    assert_eq!(PAGE_BROWSER_FULLSCREEN_TOP, 40);
    assert_eq!(PAGE_BROWSER_FULLSCREEN_BOTTOM, 41);
    assert_eq!(PAGE_TERMINAL_CHROME, 50);
}

#[test]
fn ime_bridge_roundtrips_editor_text() {
    let mut app = new_app();
    app.ime_insert("ab");
    assert_eq!(app.ime_text(), "ab");
    assert_eq!(app.ime_text_before_cursor(), "ab");
    assert_eq!(app.ime_text_after_cursor(), "");

    app.ime_move_cursor(1);
    assert_eq!(app.ime_text_before_cursor(), "a");
    assert_eq!(app.ime_text_after_cursor(), "b");

    app.ime_set_composing("x", 1);
    assert!(app.ime_text().contains("x"));
    app.ime_commit("y");
    assert_eq!(app.ime_text(), "ayb");
    app.ime_delete_surrounding(1, 0);
    assert_eq!(app.ime_text(), "ab");
}

#[test]
fn send_button_emits_prompt_command() {
    let mut app = new_app();
    app.ime_insert("帮我整理目录");
    // First frame registers hit regions.
    let _ = app.render_page(PAGE_AGENT, 360, 720, 1.0, 1_000);
    let actions = app.tap(PAGE_AGENT, Point::new(336.0, 648.0));
    assert!(
        actions.iter().any(|a| {
            matches!(
                a,
                UiAction::SendCommand(AgentCommand::Prompt { text, .. }) if text == "帮我整理目录"
            )
        }),
        "expected a Prompt command, got {actions:?}"
    );
    assert!(app.ime_text().is_empty());
}

#[test]
fn abort_button_emits_abort_command_while_running() {
    let mut app = new_app();
    app.apply_event(event(1, AgentEventPayload::AgentStart));
    let _ = app.render_page(PAGE_AGENT, 360, 720, 1.0, 1_000);
    let actions = app.tap(PAGE_AGENT, Point::new(336.0, 648.0));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, UiAction::SendCommand(AgentCommand::Abort))),
        "expected Abort command, got {actions:?}"
    );
}

#[test]
fn stale_sequence_events_are_deduplicated() {
    let mut app = new_app();
    let first = app.apply_event(event(5, AgentEventPayload::AgentStart));
    assert!(!first.is_empty());
    // Replayed and older sequences must be dropped.
    assert!(app
        .apply_event(event(
            5,
            AgentEventPayload::AgentEnd {
                new_messages: vec![]
            }
        ))
        .is_empty());
    assert!(app
        .apply_event(event(
            3,
            AgentEventPayload::Error {
                scope: agent_protocol::ErrorScope::Session,
                message: "stale".to_string(),
            }
        ))
        .is_empty());
}

#[test]
fn back_on_empty_agent_emits_no_action() {
    let mut app = new_app();
    let actions = app.back(PAGE_AGENT);
    assert!(actions.is_empty());
}

#[test]
fn unknown_page_tap_is_noop() {
    let mut app = new_app();
    let actions = app.tap(99, Point::new(10.0, 10.0));
    assert!(actions.is_empty());
}

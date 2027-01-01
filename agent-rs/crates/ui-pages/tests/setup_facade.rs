//! Facade-level tests for the first-run setup card, settings / skills panels
//! and the host-facing accessors added around the agent, files, terminal and
//! browser pages.

use agent_protocol::{SessionSnapshot, ThinkingLevel, UsageSummary};
use ui_core::{Point, ThemeMode, UiPrefs};
use ui_pages::{
    FileEntry, FileKind, OpenPanel, ProviderApi, SkillListItem, TerminalSessionView, UiAction,
    UiApp, PAGE_AGENT,
};

fn empty_snapshot() -> SessionSnapshot {
    SessionSnapshot {
        session_id: "setup".to_string(),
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

fn render(app: &mut UiApp) -> ui_pages::RenderResult<'_> {
    app.render_page(PAGE_AGENT, 360, 720, 1.0, 1_000)
}

#[test]
fn setup_card_renders_and_requests_redraw() {
    for system_is_dark in [false, true] {
        let mut app = UiApp::new(
            UiPrefs {
                theme_mode: ThemeMode::System,
                ..UiPrefs::default()
            },
            system_is_dark,
        );
        app.set_snapshot(empty_snapshot());
        app.set_setup_required(true);
        let result = render(&mut app);
        assert!(result.pixels().iter().any(|&b| b != 0));
        assert!(result.needs_redraw, "setup card appearing requests a frame");
        // A second static frame does not need another scheduled frame.
        let second = render(&mut app);
        assert!(!second.needs_redraw);
        drop(second);
    }
}

#[test]
fn setup_card_validates_then_saves_through_taps() {
    let mut app = new_app();
    app.set_setup_required(true);
    let _ = render(&mut app);

    // Save with every field empty: validation failure must produce no action.
    let actions = app.tap(PAGE_AGENT, Point::new(180.0, 424.0));
    assert!(
        actions.is_empty(),
        "empty setup must not emit a save action"
    );

    // Switch to the Anthropic protocol capsule.
    app.tap(PAGE_AGENT, Point::new(289.0, 144.0));
    assert_eq!(app.agent().setup_api(), ProviderApi::Anthropic);

    // Fill the three fields.
    app.tap(PAGE_AGENT, Point::new(180.0, 216.0));
    app.ime_insert("https://x.test");
    app.tap(PAGE_AGENT, Point::new(180.0, 292.0));
    app.ime_insert("sk-key");
    app.tap(PAGE_AGENT, Point::new(180.0, 368.0));
    app.ime_insert("model-x");

    let actions = app.tap(PAGE_AGENT, Point::new(180.0, 424.0));
    let Some(UiAction::SaveProviderSetup {
        name,
        api,
        base_url,
        api_key,
        model_id,
    }) = actions.iter().find_map(|a| match a {
        UiAction::SaveProviderSetup { .. } => Some(a.clone()),
        _ => None,
    })
    else {
        panic!("expected SaveProviderSetup action, got {actions:?}");
    };
    assert_eq!(name, "anthropic");
    assert_eq!(api, "anthropic");
    assert_eq!(base_url, "https://x.test");
    assert_eq!(api_key, "sk-key");
    assert_eq!(model_id, "model-x");

    // Card dismissed after save; the main empty state takes over.
    assert!(!app.agent().setup_required());
    assert!(app.ime_text().is_empty());
    let after = render(&mut app);
    assert!(after.pixels().iter().any(|&b| b != 0));
}

#[test]
fn settings_panel_opens_from_action_string() {
    let mut app = new_app();
    app.set_settings_summary(
        "openai".to_string(),
        "gpt-4o".to_string(),
        "https://x.test".to_string(),
        true,
    );
    assert!(app.open_panel_for_action("open_settings_panel"));
    assert_eq!(app.agent().panel(), OpenPanel::Settings);
    assert_eq!(app.agent().settings_summary().model_id, "gpt-4o");
    let result = render(&mut app);
    assert!(result.needs_redraw);
}

#[test]
fn skills_panel_lists_entries_and_opens_detail() {
    let mut app = new_app();
    app.set_skill_list(vec![
        SkillListItem {
            name: "git".to_string(),
            description: "Git 操作技能".to_string(),
        },
        SkillListItem {
            name: "browser".to_string(),
            description: "网页浏览技能".to_string(),
        },
    ]);
    assert!(app.open_panel_for_action("open_skills_panel"));
    let _ = render(&mut app);

    // Tap the first skill row; the host is asked for its full text.
    let actions = app.tap(PAGE_AGENT, Point::new(180.0, 298.0));
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::RequestSkillContent { name } if name == "git"
    )));

    app.set_skill_content(Some(("git".to_string(), "提交与分支操作".to_string())));
    assert_eq!(app.agent().skill_detail(), Some("git"));
    let detail = render(&mut app);
    assert!(detail.pixels().iter().any(|&b| b != 0));

    // System back returns to the list before closing the panel.
    let back = app.back(PAGE_AGENT);
    assert!(back.is_empty());
    assert!(app.agent().skill_detail().is_none());
    assert_eq!(app.agent().panel(), OpenPanel::Skills);
}

#[test]
fn unknown_panel_action_leaves_state_untouched() {
    let mut app = new_app();
    assert!(!app.open_panel_for_action("open_everything_panel"));
    assert_eq!(app.agent().panel(), OpenPanel::None);
}

#[test]
fn files_facade_accessors_manipulate_selection_and_search() {
    let mut app = new_app();
    app.set_files_entries(
        0,
        vec!["home".to_string()],
        vec![
            FileEntry {
                name: "a".to_string(),
                kind: FileKind::Doc,
                ..Default::default()
            },
            FileEntry {
                name: "b".to_string(),
                kind: FileKind::Folder,
                ..Default::default()
            },
            FileEntry {
                name: "c".to_string(),
                kind: FileKind::Doc,
                ..Default::default()
            },
        ],
    );

    app.files_select_all(0);
    assert_eq!(app.files().pane(0).unwrap().selection_len(), 3);
    app.files_invert_selection(0);
    assert_eq!(app.files().pane(0).unwrap().selection_len(), 0);
    app.files_select_all(0);
    app.files_clear_selection(0);
    assert_eq!(app.files().pane(0).unwrap().selection_len(), 0);

    app.files_set_multi_select(true);
    assert!(app.files().multi_select());
    app.files_set_multi_select(false);
    assert!(!app.files().multi_select());

    app.files_set_search(Some("note".to_string()));
    assert_eq!(app.files().search(), Some("note"));
    app.files_set_search(None);
    assert!(app.files().search().is_none());

    app.files_toggle_dual_pane();
    assert!(app.files().dual_pane());
    let _ = render(&mut app);
}

#[test]
fn terminal_facade_switches_sessions() {
    let mut app = new_app();
    app.set_terminal_sessions(vec![
        TerminalSessionView {
            title: "1".to_string(),
            process: "bash".to_string(),
        },
        TerminalSessionView {
            title: "2".to_string(),
            process: "ssh".to_string(),
        },
    ]);
    assert_eq!(app.terminal_switch(1), Some(1));
    assert_eq!(app.terminal_switch(9), None);
}

#[test]
fn browser_facade_sets_address_and_process_status() {
    let mut app = new_app();
    app.browser_set_address("https://example.com".to_string());
    assert_eq!(app.browser_panel().address_text(), "https://example.com");
    app.browser_set_process_status(true, Some(128));
    assert!(app.browser_panel().process_alive());
    assert_eq!(app.browser_panel().memory_mb(), Some(128));
}

#[test]
fn theme_mode_rebuilds_theme_and_requests_redraw() {
    let mut app = new_app();
    assert!(!app.theme().is_dark);
    app.set_theme_mode(ThemeMode::Dark, false);
    assert!(app.theme().is_dark);
    let result = render(&mut app);
    assert!(result.needs_redraw);
}

#[test]
fn unknown_page_tap_remains_noop() {
    let mut app = new_app();
    assert!(app.tap(99, Point::new(10.0, 10.0)).is_empty());
}

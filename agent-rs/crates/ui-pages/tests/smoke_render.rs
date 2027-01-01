//! Off-screen rendering smoke tests: every self-drawn page renders in both
//! light and dark without panicking, produces a correctly sized RGBA8 buffer,
//! contains non-transparent pixels, and is deterministic across two frames.

use agent_protocol::{AssistantContent, RunState, ThinkingLevel, UiMessage, UsageSummary};
use ui_core::{Point, ThemeMode, UiPrefs};
use ui_pages::{
    UiApp, PAGE_AGENT, PAGE_BROWSER_FULLSCREEN_BOTTOM, PAGE_BROWSER_FULLSCREEN_TOP,
    PAGE_BROWSER_PANEL, PAGE_FILES, PAGE_TERMINAL_CHROME,
};

fn snapshot() -> agent_protocol::SessionSnapshot {
    agent_protocol::SessionSnapshot {
        session_id: "smoke".to_string(),
        session_name: Some("冒烟会话".to_string()),
        session_file_path: None,
        cwd: "/".to_string(),
        leaf_id: "leaf-1".to_string(),
        branch_options: Vec::new(),
        provider: "provider-x".to_string(),
        model_id: "model-x".to_string(),
        thinking_level: ThinkingLevel::Medium,
        active_tool_names: Vec::new(),
        registered_tool_count: 0,
        run_state: RunState::Idle,
        messages: vec![
            UiMessage::User {
                id: "u1".to_string(),
                content: vec![agent_protocol::UserContent::text("你好，冒烟测试")],
                timestamp: 1_000,
            },
            UiMessage::Assistant {
                id: "a1".to_string(),
                content: vec![AssistantContent::text(
                    "这是一段渲染文本，用于校验自绘页面在浅深色下都能正常出图。",
                )],
                stop_reason: None,
                error_message: None,
                usage: None,
                provider: None,
                model: None,
                timestamp: 2_000,
            },
        ],
        steering_queue: Vec::new(),
        follow_up_queue: Vec::new(),
        usage: UsageSummary::default(),
        extension_statuses: Default::default(),
        last_event_seq: 0,
    }
}

fn build_app(system_is_dark: bool) -> UiApp {
    let prefs = UiPrefs {
        theme_mode: ThemeMode::System,
        ..UiPrefs::default()
    };
    let mut app = UiApp::new(prefs, system_is_dark);
    app.set_snapshot(snapshot());

    app.set_files_entries(
        0,
        vec!["home".to_string(), "user".to_string()],
        vec![
            ui_pages::FileEntry {
                name: "docs".to_string(),
                kind: ui_pages::FileKind::Folder,
                size: 0,
                modified: 1_000,
                perms: "rwxr-xr-x".to_string(),
                is_link: false,
                link_target: None,
            },
            ui_pages::FileEntry {
                name: "notes.md".to_string(),
                kind: ui_pages::FileKind::Doc,
                size: 2048,
                modified: 1_000,
                perms: "rw-r--r--".to_string(),
                is_link: false,
                link_target: None,
            },
        ],
    );
    app.set_files_quick_links(vec![ui_pages::QuickLink {
        label: "根目录".to_string(),
        path: "/".to_string(),
    }]);
    app.set_browser_tabs(vec![ui_pages::BrowserTabView {
        id: "tab-1".to_string(),
        title: "示例站点".to_string(),
        url: "https://example.com".to_string(),
        agent_controlled: true,
        thumbnail_path: None,
    }]);
    app.set_browser_bookmarks(vec![ui_pages::QuickLink {
        label: "书签".to_string(),
        path: "https://example.com".to_string(),
    }]);
    app.set_terminal_sessions(vec![ui_pages::TerminalSessionView {
        title: "终端 1".to_string(),
        process: "bash".to_string(),
    }]);
    app.set_browser_page(
        "https://example.com".to_string(),
        "示例站点".to_string(),
        true,
    );
    app.set_browser_navigable(false, true);
    app
}

fn self_drawn_pages() -> &'static [i32] {
    &[
        PAGE_AGENT,
        PAGE_FILES,
        PAGE_BROWSER_PANEL,
        PAGE_BROWSER_FULLSCREEN_TOP,
        PAGE_BROWSER_FULLSCREEN_BOTTOM,
        PAGE_TERMINAL_CHROME,
    ]
}

#[test]
fn every_page_renders_both_themes_with_valid_frame() {
    for system_is_dark in [false, true] {
        let mut app = build_app(system_is_dark);
        for &page in self_drawn_pages() {
            let width = 360u32;
            let height = 720u32;
            let result = app.render_page(page, width, height, 1.0, 1_000);
            assert_eq!(result.size.width, width as f32, "page {page} width");
            assert_eq!(result.size.height, height as f32, "page {page} height");
            assert_eq!(result.stride(), width as usize * 4, "page {page} stride");
            assert_eq!(
                result.pixels().len(),
                (width * height * 4) as usize,
                "page {page} buffer len"
            );
            assert!(
                result.pixels().iter().any(|&b| b != 0),
                "page {page} in dark={system_is_dark} has an empty buffer"
            );
            let first_pixels = result.pixels().to_vec();
            drop(result);

            // Determinism: a second frame must produce identical pixels.
            let second = app.render_page(page, width, height, 1.0, 1_000);
            assert_eq!(
                first_pixels,
                second.pixels().to_vec(),
                "page {page} frame is not deterministic"
            );
        }
    }
}

#[test]
fn terminal_chrome_reports_native_viewport() {
    let mut app = build_app(false);
    let result = app.render_page(PAGE_TERMINAL_CHROME, 360, 720, 1.0, 1_000);
    assert!(
        !result.native_rects.is_empty(),
        "terminal chrome must report the embedded native terminal rect"
    );
}

#[test]
fn switcher_overlays_agent_surface() {
    let mut app = build_app(false);
    // First frame registers the hit regions.
    let _ = app.render_page(PAGE_AGENT, 360, 720, 1.0, 1_000);
    // Open the four-screen switcher via the top-left grid control.
    app.tap(PAGE_AGENT, Point::new(20.0, 20.0));
    let result = app.render_page(PAGE_AGENT, 360, 720, 1.0, 1_000);
    assert!(result.needs_redraw);
    drop(result);
    // Tapping outside must still leave a valid frame buffer.
    app.tap(PAGE_AGENT, Point::new(180.0, 600.0));
    let _ = app.render_page(PAGE_AGENT, 360, 720, 1.0, 1_000);
}

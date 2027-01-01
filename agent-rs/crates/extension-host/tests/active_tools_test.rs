//! ActiveToolSet exposure-rule tests (U11 core rules).

mod common;

use std::sync::Arc;
use std::sync::Mutex;

use agent_core::tools::ToolRegistry;
use agent_protocol::ToolExposure;
use extension_host::ActiveToolSet;

use common::register_stub;

fn build(tools: &[(&str, ToolExposure, &str)]) -> Arc<ToolRegistry> {
    let mut registry = Arc::new(ToolRegistry::new());
    let r = Arc::get_mut(&mut registry).expect("registry unique");
    for (name, exposure, description) in tools {
        register_stub(r, name, *exposure, description);
    }
    registry
}

fn has(names: &[String], n: &str) -> bool {
    names.iter().any(|x| x == n)
}

#[tokio::test]
async fn seed_keeps_core_and_default_active_tools() {
    let registry = build(&[
        ("bash", ToolExposure::Core, "shell"),
        ("terminal", ToolExposure::Active, "terminal"),
        ("browser", ToolExposure::Deferred, "browser"),
        ("secret", ToolExposure::Hidden, "hidden"),
    ]);

    let active = ActiveToolSet::new(Arc::new(|_| {}));
    let names = active.seed(&registry).await;

    assert!(has(&names, "bash"));
    assert!(has(&names, "terminal"));
    assert!(!has(&names, "browser"));
    assert!(!has(&names, "secret"));
}

#[tokio::test]
async fn set_active_enforces_exposure_rules() {
    let registry = build(&[
        ("bash", ToolExposure::Core, "shell"),
        ("terminal", ToolExposure::Active, "terminal"),
        ("browser", ToolExposure::Deferred, "browser"),
        ("secret", ToolExposure::Hidden, "hidden"),
    ]);

    let changed: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let changed_cb = changed.clone();
    let active = ActiveToolSet::new(Arc::new(move |names| {
        changed_cb.lock().expect("lock").push(names.to_vec());
    }));
    active.seed(&registry).await;

    let names = active
        .set_active(
            &[
                "browser".to_string(),
                "secret".to_string(),
                "nope".to_string(),
            ],
            &registry,
        )
        .await;

    assert!(has(&names, "bash"), "core tool must stay active");
    assert!(
        has(&names, "browser"),
        "activatable deferred tool activates"
    );
    assert!(!has(&names, "secret"), "hidden tool is ignored");
    assert!(!has(&names, "nope"), "unknown tool is ignored");
    assert!(!has(&names, "terminal"), "replaced tool is removed");

    // The change callback fired with the resulting set.
    let recorded = changed.lock().expect("lock").clone();
    assert!(!recorded.is_empty());
    assert!(has(recorded.last().unwrap(), "browser"));
}

#[tokio::test]
async fn activate_only_adds_without_removing() {
    let registry = build(&[
        ("bash", ToolExposure::Core, "shell"),
        ("browser", ToolExposure::Deferred, "browser"),
    ]);

    let active = ActiveToolSet::new(Arc::new(|_| {}));
    active.seed(&registry).await;

    let names = active.activate(&["browser".to_string()], &registry).await;
    assert!(has(&names, "bash"));
    assert!(has(&names, "browser"));
}

#[tokio::test]
async fn active_set_is_concurrent() {
    let registry = build(&[
        ("bash", ToolExposure::Core, "shell"),
        ("browser", ToolExposure::Deferred, "browser"),
        ("terminal", ToolExposure::Active, "terminal"),
    ]);

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let mut tasks = Vec::new();
    for i in 0..8 {
        let active = active.clone();
        let registry = registry.clone();
        tasks.push(tokio::spawn(async move {
            let name = if i % 2 == 0 { "browser" } else { "terminal" };
            active.activate(&[name.to_string()], &registry).await;
        }));
    }
    for task in tasks {
        task.await.expect("join");
    }
    let names = active.active_names();
    assert!(has(&names, "bash"));
    assert!(has(&names, "browser"));
    assert!(has(&names, "terminal"));
}

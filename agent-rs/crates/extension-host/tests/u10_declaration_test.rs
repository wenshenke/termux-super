//! U10: deferred tool activation flow.
//!
//! The kernel-level transcript assertions (exactly one `toolsAdded` System
//! message after activation, no repeat on the next request, `toolsRemoved` on
//! deactivation) live alongside `agent_core::declare_tool_changes`; this test
//! covers the extension-host side: initial inactive state, activation notifies
//! the runtime, deactivation removes the tool from the active set.

mod common;

use std::sync::Arc;
use std::sync::Mutex;

use agent_core::tools::ToolRegistry;
use agent_protocol::ToolExposure;
use extension_host::ActiveToolSet;

use common::register_stub;

#[tokio::test]
async fn deferred_tool_is_inactive_then_activated_then_removed() {
    let mut registry = Arc::new(ToolRegistry::new());
    {
        let r = Arc::get_mut(&mut registry).expect("registry unique");
        register_stub(r, "bash", ToolExposure::Core, "shell");
        register_stub(r, "browser", ToolExposure::Deferred, "web browser");
    }

    let changes: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let changes_cb = changes.clone();
    let active = ActiveToolSet::new(Arc::new(move |names| {
        changes_cb.lock().expect("lock").push(names.to_vec());
    }));

    let seeded = active.seed(&registry).await;
    assert!(
        !seeded.iter().any(|n| n == "browser"),
        "deferred tool starts inactive"
    );

    let activated = active.activate(&["browser".to_string()], &registry).await;
    assert!(activated.iter().any(|n| n == "browser"));
    assert!(active.is_active("browser"));

    let recorded = changes.lock().expect("lock").clone();
    assert!(
        recorded.iter().any(|v| v.iter().any(|n| n == "browser")),
        "activation must notify the runtime"
    );

    // Deactivation: the tool leaves the active set again.
    let removed = active.set_active(&["bash".to_string()], &registry).await;
    assert!(!removed.iter().any(|n| n == "browser"));
    assert!(!active.is_active("browser"));
}

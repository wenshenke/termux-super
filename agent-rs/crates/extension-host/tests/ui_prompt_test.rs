//! ui_request_input: unattached short-circuit, oneshot roundtrip, timeout.

mod common;

use std::sync::Arc;
use std::time::Duration;

use agent_protocol::{AgentEventPayload, UiPromptKind};
use extension_host::services::InputRequest;

#[tokio::test]
async fn unattached_returns_none_immediately() {
    let services = common::test_services();
    services
        .ui_attached
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let value = services
        .request_input(
            "ext",
            InputRequest {
                kind: UiPromptKind::Select,
                title: "Pick".to_string(),
                options: vec![],
                timeout: None,
            },
        )
        .await;
    assert!(value.is_none());
}

#[tokio::test]
async fn prompt_roundtrip_through_event() {
    let sink = Arc::new(common::MockEventSink::new());
    let mut svc = common::test_services();
    svc.events = sink.clone();
    let services = Arc::new(svc);
    let svc = services.clone();
    let task = tokio::spawn(async move {
        svc.request_input(
            "ext",
            InputRequest {
                kind: UiPromptKind::Confirm,
                title: "Continue?".to_string(),
                options: vec![],
                timeout: Some(Duration::from_secs(5)),
            },
        )
        .await
    });

    let prompt_id = loop {
        let events = sink.recorded();
        if let Some(AgentEventPayload::UiPromptRequest { prompt_id, .. }) = events
            .iter()
            .find(|e| matches!(e, AgentEventPayload::UiPromptRequest { .. }))
        {
            break prompt_id.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    services
        .ui_prompts
        .respond(&prompt_id, Some(serde_json::json!("yes")));
    let value = task.await.expect("join").expect("response");
    assert_eq!(value, serde_json::json!("yes"));
}

#[tokio::test]
async fn prompt_times_out_to_none() {
    let services = common::test_services();
    let value = services
        .request_input(
            "ext",
            InputRequest {
                kind: UiPromptKind::Input,
                title: "Name?".to_string(),
                options: vec![],
                timeout: Some(Duration::from_millis(20)),
            },
        )
        .await;
    assert!(value.is_none());
}

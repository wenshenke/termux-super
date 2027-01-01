//! Slash command registration, parsing and prompt-template expansion.

mod common;

use std::sync::Arc;

use agent_core::tools::ToolRegistry;
use async_trait::async_trait;
use extension_host::api::CommandSpec;
use extension_host::error::ExtensionResult;
use extension_host::{
    CommandAction, Extension, ExtensionApi, ExtensionHost, ExternalConfig, InputResolution,
};

struct EchoCommand;

#[async_trait]
impl Extension for EchoCommand {
    fn name(&self) -> &str {
        "echo-cmd"
    }

    async fn init(&self, api: &mut ExtensionApi<'_>) -> ExtensionResult<()> {
        api.register_command(
            "echo",
            CommandSpec::new("Echo back the arguments", Some("[text]".to_string())),
            |args| {
                let text = format!("hello {args}");
                async move { CommandAction::InsertPrompt(text) }
            },
        )
    }
}

#[tokio::test]
async fn registered_command_executes_locally() {
    let services = common::test_services();
    let registry = Arc::new(ToolRegistry::new());
    let mut host = ExtensionHost::new(services, registry.clone(), ExternalConfig::default());
    host.register_extension(Arc::new(EchoCommand));
    let mut registry = Arc::try_unwrap(registry).expect("registry unique");
    host.init_all(&mut registry).await.expect("init host");

    match host.handle_input("/echo world").await {
        InputResolution::Prompt(text) => assert_eq!(text, "hello world"),
        other => panic!("expected Prompt, got {other:?}"),
    }

    match host.handle_input("/nope").await {
        InputResolution::Unchanged => {}
        other => panic!("unknown command should fall through, got {other:?}"),
    }
}

#[tokio::test]
async fn unknown_command_resolves_through_template_resolver() {
    let registry = Arc::new(ToolRegistry::new());
    let mut services = common::test_services();
    services.prompt_template_resolver = Arc::new(|name, _args| Some(format!("template:{name}")));

    let mut host = ExtensionHost::new(services, registry.clone(), ExternalConfig::default());
    let mut registry = Arc::try_unwrap(registry).expect("registry unique");
    host.init_all(&mut registry).await.expect("init host");

    match host.handle_input("/greet").await {
        InputResolution::Prompt(text) => assert_eq!(text, "template:greet"),
        other => panic!("expected Prompt, got {other:?}"),
    }
}

#[tokio::test]
async fn plain_input_is_unchanged() {
    let registry = Arc::new(ToolRegistry::new());
    let services = common::test_services();
    let host = ExtensionHost::new(services, registry, ExternalConfig::default());

    assert!(matches!(
        host.handle_input("just a normal prompt").await,
        InputResolution::Unchanged
    ));
}

//! Tool unit tests: schema validator, write, edit, read, accumulator ring.

mod common;

use agent_core::schema::validate;
use agent_core::tools::{bash::BashTool, edit::EditTool, read::ReadTool, write::WriteTool};
use agent_core::tools::{Tool, ToolInvocation};
use common::make_tool_context;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

fn inv(name: &str, arguments: serde_json::Value) -> ToolInvocation {
    ToolInvocation {
        call_id: "c1".into(),
        name: name.into(),
        arguments,
    }
}

// ---- schema validator -------------------------------------------------------

#[test]
fn schema_accepts_valid_object() {
    let schema = json!({
        "type": "object",
        "required": ["command"],
        "properties": {
            "command": { "type": "string" },
            "timeout": { "type": "number", "minimum": 0 },
        },
    });
    let value = json!({"command": "ls", "timeout": 5});
    assert!(validate(&value, &schema).is_ok());
}

#[test]
fn schema_rejects_missing_required_and_wrong_type() {
    let schema = json!({
        "type": "object",
        "required": ["command"],
        "properties": { "command": { "type": "string" }, "timeout": { "type": "number" } },
    });
    assert!(validate(&json!({"timeout": 1}), &schema).is_err());
    assert!(validate(&json!({"command": 123}), &schema).is_err());
}

#[test]
fn schema_checks_enum_min_max_and_length() {
    let schema = json!({
        "type": "object",
        "properties": {
            "mode": { "enum": ["a", "b"] },
            "n": { "type": "number", "minimum": 1, "maximum": 9 },
            "s": { "type": "string", "minLength": 1, "maxLength": 5 },
            "items": { "type": "array", "items": { "type": "number" } },
        },
    });
    assert!(validate(&json!({"mode": "c"}), &schema).is_err());
    assert!(validate(&json!({"n": 10}), &schema).is_err());
    assert!(validate(&json!({"n": 0}), &schema).is_err());
    assert!(validate(&json!({"s": ""}), &schema).is_err());
    assert!(validate(&json!({"items": [1, "x"]}), &schema).is_err());
    assert!(validate(&json!({"items": [1, 2]}), &schema).is_ok());
}

// ---- write ------------------------------------------------------------------

#[tokio::test]
async fn write_creates_file_with_0644() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("nested/dir/file.txt");
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);
    let res = WriteTool
        .execute(
            inv("write", json!({"path": path.to_str(), "content": "hello"})),
            &ctx,
        )
        .await;
    assert!(!res.is_error, "{}", res.text_of());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o644);
    assert_eq!(res.details.as_ref().unwrap()["created"], json!(true));
    assert_eq!(res.details.as_ref().unwrap()["bytes"], json!(5));
}

#[tokio::test]
async fn write_overwrite_preserves_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("secret.txt");
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);
    let res = WriteTool
        .execute(
            inv(
                "write",
                json!({"path": path.to_str(), "content": "new content"}),
            ),
            &ctx,
        )
        .await;
    assert!(!res.is_error, "{}", res.text_of());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new content");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "existing permission preserved");
}

// ---- edit -------------------------------------------------------------------

#[tokio::test]
async fn edit_rejects_zero_matches_and_leaves_file_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("f.txt");
    std::fs::write(&path, "alpha beta").unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);

    let res = EditTool
        .execute(
            inv(
                "edit",
                json!({"path": path.to_str(), "oldText": "missing", "newText": "x"}),
            ),
            &ctx,
        )
        .await;
    assert!(res.is_error);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "alpha beta");
}

#[tokio::test]
async fn edit_rejects_multiple_matches_and_leaves_file_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("f.txt");
    std::fs::write(&path, "dup dup dup").unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);

    let res = EditTool
        .execute(
            inv(
                "edit",
                json!({"path": path.to_str(), "oldText": "dup", "newText": "x"}),
            ),
            &ctx,
        )
        .await;
    assert!(res.is_error);
    assert!(res.text_of().contains("2") || res.text_of().contains("3"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "dup dup dup");
}

#[tokio::test]
async fn edit_replaces_unique_match_and_retains_crlf_bom_permission() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("f.txt");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]); // UTF-8 BOM
    bytes.extend_from_slice("line one\r\nline two\r\n".as_bytes());
    std::fs::write(&path, &bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);
    let res = EditTool
        .execute(
            inv(
                "edit",
                json!({"path": path.to_str(), "oldText": "line one", "newText": "line ONE"}),
            ),
            &ctx,
        )
        .await;
    assert!(!res.is_error, "{}", res.text_of());

    let raw = std::fs::read(&path).unwrap();
    assert!(raw.starts_with(&[0xEF, 0xBB, 0xBF]), "BOM preserved");
    let text = String::from_utf8_lossy(&raw).into_owned();
    assert!(text.contains("\r\n"), "CRLF style preserved");
    assert!(text.contains("line ONE\r\nline two"));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "permission preserved");
}

// ---- read -------------------------------------------------------------------

#[tokio::test]
async fn read_returns_text_with_line_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("f.txt");
    std::fs::write(&path, "aaa\nbbb\nccc").unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);

    let res = ReadTool
        .execute(inv("read", json!({"path": path.to_str()})), &ctx)
        .await;
    assert!(!res.is_error, "{}", res.text_of());
    assert!(res.text_of().contains("1\taaa"));
    assert!(res.text_of().contains("3\tccc"));
}

#[tokio::test]
async fn read_missing_and_directory_fail_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);

    let missing = tmp.path().join("nope.txt");
    let res = ReadTool
        .execute(inv("read", json!({"path": missing.to_str()})), &ctx)
        .await;
    assert!(res.is_error);

    let res = ReadTool
        .execute(inv("read", json!({"path": tmp.path().to_str()})), &ctx)
        .await;
    assert!(res.is_error);
}

#[tokio::test]
async fn read_oversized_line_is_truncated() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("f.txt");
    let long: String = "x".repeat(3000);
    std::fs::write(&path, &long).unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);

    let res = ReadTool
        .execute(inv("read", json!({"path": path.to_str()})), &ctx)
        .await;
    assert!(!res.is_error, "{}", res.text_of());
    assert!(res.text_of().contains("行超长已截断"));
}

// ---- accumulator -------------------------------------------------------------

#[test]
fn accumulator_small_output_does_not_spill() {
    let tmp = tempfile::tempdir().unwrap();
    let mut acc = agent_core::accumulator::OutputAccumulator::new(Some(tmp.path().to_path_buf()));
    acc.push("hello\n");
    acc.finish();
    assert!(!acc.truncated());
    assert!(acc.full_output_path().is_none());
    assert_eq!(acc.preview(), "hello\n");
}

#[test]
fn accumulator_spills_full_output_when_over_window() {
    let tmp = tempfile::tempdir().unwrap();
    let mut acc = agent_core::accumulator::OutputAccumulator::new(Some(tmp.path().to_path_buf()));
    let mut full = String::new();
    for i in 0..10_000 {
        let line = format!("line {}\n", i);
        acc.push(&line);
        full.push_str(&line);
    }
    acc.finish();
    assert!(acc.truncated());
    let spill = acc.full_output_path().expect("spill file opened");
    let on_disk = std::fs::read_to_string(&spill).unwrap();
    assert_eq!(
        on_disk, full,
        "spill file holds the full stream byte-for-byte"
    );
    assert!(acc.preview().len() <= agent_core::accumulator::MAX_BYTES);
}

#[test]
fn accumulator_long_single_line_is_byte_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let mut acc = agent_core::accumulator::OutputAccumulator::new(Some(tmp.path().to_path_buf()));
    let big = "y".repeat(200_000);
    acc.push(&big);
    acc.finish();
    assert!(acc.truncated());
    assert!(acc.preview().len() <= agent_core::accumulator::MAX_BYTES);
}

// ---- bash tool declaration sanity ------------------------------------------

#[test]
fn core_tools_are_core_and_active() {
    for tool in agent_core::core_tools() {
        let d = tool.declaration();
        assert_eq!(d.exposure, agent_protocol::ToolExposure::Core);
        assert!(d.is_active_by_default());
    }
    let names: Vec<String> = agent_core::core_tools()
        .iter()
        .map(|t| t.declaration().name)
        .collect();
    assert_eq!(names, vec!["bash", "read", "edit", "write"]);
}

#[test]
fn bash_declaration_schema_matches_spec() {
    let d = BashTool::declaration();
    let props = d.parameters["properties"].as_object().unwrap();
    assert!(props.contains_key("command"));
    assert!(props.contains_key("timeout"));
    assert!(props.contains_key("workdir"));
    let required = d.parameters["required"].as_array().unwrap();
    assert!(required.iter().any(|r| r.as_str() == Some("command")));
}

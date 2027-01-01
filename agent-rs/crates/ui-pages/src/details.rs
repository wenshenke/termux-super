//! Defensive extraction of structured tool-card data from the tool `details`
//! JSON object.
//!
//! Tool cards must never panic on a missing, null or wrongly typed field: the
//! details payload is produced by kernel tools and extensions and can evolve
//! independently of the UI. Every accessor falls back to a sensible empty
//! value.

use serde_json::Value;

/// Read a string field, accepting numbers that stringify themselves.
pub fn str_field(value: &Value, key: &str) -> Option<String> {
    let entry = value.get(key)?;
    match entry {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Read an unsigned integer field.
pub fn u64_field(value: &Value, key: &str) -> Option<u64> {
    value
        .get(key)
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
}

/// Read a boolean field, defaulting to `false`.
pub fn bool_field(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Read a string array field (ignoring non-string entries).
pub fn string_array(value: &Value, key: &str) -> Vec<String> {
    match value.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(s) => Some(s.clone()),
                Value::Object(_) => str_field(item, "name")
                    .or_else(|| str_field(item, "label"))
                    .or_else(|| str_field(item, "title")),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// One diff row extracted from an `edit` tool details payload.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DiffRow {
    /// `+` added line, `-` removed line, space context line.
    pub prefix: char,
    pub text: String,
}

/// Extract diff rows from `details.hunks` / `details.diff`, whichever is present.
pub fn diff_rows(value: &Value) -> Vec<DiffRow> {
    for key in ["hunks", "diff", "changes"] {
        if let Some(Value::Array(rows)) = value.get(key) {
            let mut out = Vec::new();
            for row in rows {
                let prefix = str_field(row, "op")
                    .or_else(|| str_field(row, "prefix"))
                    .and_then(|op| op.chars().next())
                    .unwrap_or(' ');
                let text = str_field(row, "text")
                    .or_else(|| str_field(row, "line"))
                    .unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                let prefix = match prefix {
                    '+' | '-' | ' ' => prefix,
                    'a' => '+',
                    'd' => '-',
                    _ => ' ',
                };
                out.push(DiffRow { prefix, text });
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    Vec::new()
}

/// Compact, human-readable preview of an arbitrary JSON value (generic card
/// fallback).
pub fn json_preview(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => {
            let head: Vec<String> = items.iter().take(8).map(json_preview).collect();
            let mut out = head.join(", ");
            if items.len() > 8 {
                out.push_str(&format!(" … ({} 项)", items.len()));
            }
            out
        }
        Value::Object(map) => {
            let head: Vec<String> = map
                .iter()
                .take(8)
                .map(|(k, v)| format!("{k}: {}", json_preview(v)))
                .collect();
            let mut out = head.join(", ");
            if map.len() > 8 {
                out.push_str(&format!(" … ({} 字段)", map.len()));
            }
            out
        }
    }
}

/// Truncate a multi-line body to at most `max_lines` lines, preserving the
/// tail (bash cards show the most recent output).
pub fn tail_lines(body: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = body.lines().collect();
    if lines.len() <= max_lines {
        return body.to_string();
    }
    lines[lines.len() - max_lines..].join("\n")
}

/// Middle-ellipsis a path so the file name stays visible.
pub fn shorten_path(path: &str, max_chars: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_chars {
        return path.to_string();
    }
    let Some(slash) = path.rfind('/') else {
        return truncate_end(path, max_chars);
    };
    let name = &path[slash + 1..];
    if name.chars().count() >= max_chars {
        return truncate_end(name, max_chars);
    }
    let keep_parent = max_chars - name.chars().count() - 1;
    let parent: String = path[..slash].chars().take(keep_parent).collect();
    format!("{parent}/…/{name}")
}

fn truncate_end(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Format a byte size as a short human label.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f32 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f32 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f32 / (1024.0 * 1024.0 * 1024.0))
    }
}

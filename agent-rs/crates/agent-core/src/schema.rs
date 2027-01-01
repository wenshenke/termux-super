//! Minimal JSON Schema validator covering the subset our tool declarations
//! use (design 4.6): `type`, `required`, `properties`, `enum`, `items`,
//! `minimum`, `maximum`, `minLength`, `maxLength`. No third-party schema
//! crate is pulled in.

use serde_json::Value;

/// Validate `value` against `schema`. Returns the first human-readable
/// violation when the value does not conform.
pub fn validate(value: &Value, schema: &Value) -> Result<(), String> {
    let Some(schema_obj) = schema.as_object() else {
        return Ok(());
    };

    if let Some(ty) = schema_obj.get("type").and_then(Value::as_str) {
        check_type(value, ty)?;
    }

    if let Some(enm) = schema_obj.get("enum").and_then(Value::as_array) {
        if !enm.iter().any(|v| v == value) {
            return Err(format!("value {value} is not in enum {enm:?}"));
        }
    }

    match value {
        Value::Object(map) => {
            if let Some(required) = schema_obj.get("required").and_then(Value::as_array) {
                for key in required {
                    if let Some(key) = key.as_str() {
                        if !map.contains_key(key) {
                            return Err(format!("missing required property `{key}`"));
                        }
                    }
                }
            }
            if let Some(props) = schema_obj.get("properties").and_then(Value::as_object) {
                for (key, sub) in props {
                    if let Some(v) = map.get(key) {
                        validate(v, sub).map_err(|e| format!("`{key}`: {e}"))?;
                    }
                }
            }
        }
        Value::Array(items) => {
            if let Some(item_schema) = schema_obj.get("items") {
                for (i, item) in items.iter().enumerate() {
                    validate(item, item_schema).map_err(|e| format!("items[{i}]: {e}"))?;
                }
            }
        }
        Value::String(s) => {
            if let Some(min) = schema_obj.get("minLength").and_then(Value::as_u64) {
                if s.chars().count() < min as usize {
                    return Err(format!("string shorter than minLength {min}"));
                }
            }
            if let Some(max) = schema_obj.get("maxLength").and_then(Value::as_u64) {
                if s.chars().count() > max as usize {
                    return Err(format!("string longer than maxLength {max}"));
                }
            }
        }
        Value::Number(n) => {
            if let Some(min) = schema_obj.get("minimum").and_then(Value::as_f64) {
                let Some(v) = n.as_f64() else {
                    return Err("non-finite number".into());
                };
                if v < min {
                    return Err(format!("number {v} is below minimum {min}"));
                }
            }
            if let Some(max) = schema_obj.get("maximum").and_then(Value::as_f64) {
                let Some(v) = n.as_f64() else {
                    return Err("non-finite number".into());
                };
                if v > max {
                    return Err(format!("number {v} is above maximum {max}"));
                }
            }
        }
        _ => {}
    }

    Ok(())
}

fn check_type(value: &Value, ty: &str) -> Result<(), String> {
    let ok = match ty {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => return Ok(()),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "expected type `{ty}`, got {}",
            value_type_name(value)
        ))
    }
}

fn value_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

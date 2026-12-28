//! Shared JSON Schema helpers plus schema-derived parameter summaries and empty-input checks.
//!
//! Each command module defines the JSON Schema for its own commands right alongside its
//! Rust types and validation logic using these compact constructors.

use serde_json::{Map, Value, json};

pub(super) fn empty() -> Value {
    json!({ "type": "object", "properties": {}, "examples": [{}] })
}

pub(super) fn obj(properties: Value, required: &[&str], examples: Value) -> Value {
    let mut root = Map::new();
    root.insert("type".into(), json!("object"));
    root.insert("properties".into(), properties);
    if !required.is_empty() {
        root.insert("required".into(), json!(required));
    }
    if !examples.is_null() {
        root.insert("examples".into(), examples);
    }
    Value::Object(root)
}

/// Use the advertised field set when decoding commands where ignoring a typo
/// could lose content. Other command schemas accept extension fields.
pub(super) fn closed(mut schema: Value) -> Value {
    schema["additionalProperties"] = Value::Bool(false);
    schema
}

/// Check names on closed objects and their nested members. The command
/// decoder owns value types and semantics. Open schemas allow extensions.
pub(super) fn check_fields(input: &Value, schema: &Value, cmd: &str) -> crate::Result<()> {
    if let (Some(items), Some(values)) = (schema.get("items"), input.as_array()) {
        for value in values {
            check_fields(value, items, cmd)?;
        }
    } else if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
        let fields = input.as_object().ok_or_else(|| super::bad(cmd, "expected an object"))?;
        for (name, value) in fields {
            let property = schema["properties"]
                .get(name)
                .ok_or_else(|| super::bad(cmd, format!("unknown parameter `{name}`")))?;
            check_fields(value, property, cmd)?;
        }
    }
    Ok(())
}

pub(super) fn targeted(
    require_target: bool,
    extra_props: Value,
    required: &[&str],
    example_patch: Value,
) -> Value {
    let mut props = Map::new();
    props.insert("target".into(), target());
    props.insert("slide".into(), index());
    props.insert("block".into(), json!({ "oneOf": [index(), str_()] }));
    if let Value::Object(extra) = extra_props {
        props.extend(extra);
    }
    let mut example = json!({ "target": { "slide": 0, "block": 0 } });
    if let (Some(dst), Value::Object(patch)) = (example.as_object_mut(), example_patch) {
        dst.extend(patch);
    }
    let mut schema = obj(Value::Object(props), required, json!([example]));
    if require_target {
        schema["anyOf"] = json!([{ "required": ["target"] }, { "required": ["slide", "block"] }]);
    } else {
        schema["dependentRequired"] = json!({ "slide": ["block"], "block": ["slide"] });
    }
    schema
}

pub(super) fn with_all_of(mut schema: Value, rules: Value) -> Value {
    schema["allOf"] = rules;
    schema
}

pub(super) fn with_any_of(mut schema: Value, branches: Value) -> Value {
    schema["anyOf"] = branches;
    schema
}

pub(super) fn index() -> Value {
    json!({ "type": "integer", "minimum": 0 })
}

pub(super) fn str_() -> Value {
    json!({ "type": "string" })
}

pub(super) fn bool_() -> Value {
    json!({ "type": "boolean" })
}

pub(super) fn num() -> Value {
    json!({ "type": "number" })
}

pub(super) fn range(bounds: std::ops::RangeInclusive<f64>) -> Value {
    json!({ "type": "number", "minimum": bounds.start(), "maximum": bounds.end() })
}

pub(super) fn vec3() -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 })
}

pub(super) fn keys() -> Value {
    json!({ "type": "array", "minItems": 1, "items": { "type": "string" } })
}

pub(super) fn target() -> Value {
    obj(json!({ "slide": index(), "block": { "oneOf": [index(), str_()] } }), &["slide", "block"], Value::Null)
}

pub(super) fn add_style_patch(schema: &mut Value) {
    schema["properties"]["set"] =
        json!({ "type": "object", "additionalProperties": { "type": ["number", "string"] } });
    schema["properties"]["unset"] = json!({ "type": "array", "items": { "type": "string" } });
    schema["properties"]["strict"] = json!({ "type": "boolean", "default": false });
}

pub(super) fn non_empty_patch() -> Value {
    json!({
        "anyOf": [
            { "required": ["set"], "properties": { "set": { "minProperties": 1 } } },
            { "required": ["unset"], "properties": { "unset": { "minItems": 1 } } }
        ]
    })
}

/// True when `{}` satisfies `schema` (no required keys and every structural combinator allows `{}`).
/// Drives command-palette eligibility directly from the canonical schema instead of parsing prose.
pub(super) fn accepts_empty(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else { return true };
    if obj.get("required").and_then(Value::as_array).is_some_and(|req| !req.is_empty()) {
        return false;
    }
    if let Some(any_of) = obj.get("anyOf").and_then(Value::as_array)
        && !any_of.iter().any(accepts_empty)
    {
        return false;
    }
    if let Some(one_of) = obj.get("oneOf").and_then(Value::as_array)
        && one_of.iter().filter(|branch| accepts_empty(branch)).count() != 1
    {
        return false;
    }
    if let Some(all_of) = obj.get("allOf").and_then(Value::as_array)
        && !all_of.iter().all(accepts_empty)
    {
        return false;
    }
    if let Some(not) = obj.get("not")
        && accepts_empty(not)
    {
        return false;
    }
    true
}

/// Derive a concise, human-readable parameter summary from a command's canonical JSON Schema.
pub(super) fn describe_params(schema: &Value) -> String {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return "{}".to_owned();
    };
    if props.is_empty() {
        return "{}".to_owned();
    }
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut parts = Vec::with_capacity(props.len());
    for (name, prop) in props {
        let opt = if required.contains(&name.as_str()) { "" } else { "?" };
        let ty = short_type(prop);
        if ty.is_empty() {
            parts.push(format!("{name}{opt}"));
        } else {
            parts.push(format!("{name}{opt}: {ty}"));
        }
    }
    format!("{{{}}}", parts.join(", "))
}

fn short_type(schema: &Value) -> String {
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return values.iter().map(enum_atom).collect::<Vec<_>>().join("|");
    }
    if let Some(one_of) = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array) {
        let alts: Vec<String> = one_of.iter().map(short_type).filter(|s| !s.is_empty()).collect();
        return alts.join("|");
    }
    match schema.get("type") {
        Some(Value::String(t)) => match t.as_str() {
            "array" => match schema.get("items").map(short_type).filter(|s| !s.is_empty()) {
                Some(inner) => format!("[{inner}]"),
                None => "array".to_owned(),
            },
            other => other.to_owned(),
        },
        Some(Value::Array(types)) => types.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("|"),
        _ => String::new(),
    }
}

fn enum_atom(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_owned(),
        other => other.to_string(),
    }
}

//! A small declarative schema with the AG-UI processing model built in:
//! a malformed known value is an error; an unknown property or union member is
//! removed with a warning.

use serde_json::{Map, Value};

use crate::{ProtocolError, Warning, patch};

#[derive(Debug)]
pub enum Shape {
    Any,
    NotNull,
    Str,
    Bool,
    Number,
    Int {
        min: i64,
        max: i64,
    },
    /// An object whose members the schema does not describe (all are kept).
    OpenObject,
    Const(&'static str),
    Enum(&'static [&'static str]),
    /// An RFC 6901 JSON Pointer.
    Pointer,
    Object(&'static Object),
    Array(&'static Shape),
    /// A list that must not be empty.
    NonEmpty(&'static Shape),
    Union(&'static Union),
    /// A string, or the given shape.
    StringOr(&'static Shape),
    /// A2UI component reference.
    ComponentId,
    /// A2UI static child list or data-bound template.
    ChildList,
    /// A2UI literal of the given shape, data binding or function call.
    Dynamic(&'static Shape),
    /// A2UI component action.
    Action,
    /// A2UI `@checks` list.
    Checks,
}

#[derive(Debug)]
pub struct Object {
    pub fields: &'static [Field],
    /// Keep members the schema does not describe (RFC 6902 operations).
    pub open: bool,
}

#[derive(Debug)]
pub struct Field {
    pub name: &'static str,
    pub required: bool,
    pub shape: &'static Shape,
}

/// Objects discriminated by the string member `tag`.
#[derive(Debug)]
pub struct Union {
    pub tag: &'static str,
    pub variants: &'static [(&'static str, &'static Object)],
}

pub(crate) const fn req(name: &'static str, shape: &'static Shape) -> Field {
    Field { name, required: true, shape }
}

pub(crate) const fn opt(name: &'static str, shape: &'static Shape) -> Field {
    Field { name, required: false, shape }
}

/// The largest integer JSON peers can exchange exactly.
pub const SAFE_INTEGER: i64 = 9_007_199_254_740_991;

fn child(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn expected(path: &str, what: &str, got: &Value) -> ProtocolError {
    ProtocolError::malformed(path, format!("expected {what}, received {}", kind(got)))
}

/// A UAX #31 style identifier (approximated with Unicode alphabetic / numeric).
pub fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Check `value` against `shape`. `Ok(None)` means the value is an
/// unrecognised union member that the caller must remove.
pub fn enforce(value: &Value, shape: &Shape, path: &str, warnings: &mut Vec<Warning>) -> Result<Option<Value>, ProtocolError> {
    let ok = || Ok(Some(value.clone()));
    match shape {
        Shape::Any => ok(),
        Shape::NotNull if value.is_null() => Err(expected(path, "a value", value)),
        Shape::NotNull => ok(),
        Shape::Str => {
            if value.is_string() {
                ok()
            } else {
                Err(expected(path, "string", value))
            }
        }
        Shape::Bool => {
            if value.is_boolean() {
                ok()
            } else {
                Err(expected(path, "boolean", value))
            }
        }
        Shape::Number => {
            if value.is_number() {
                ok()
            } else {
                Err(expected(path, "number", value))
            }
        }
        Shape::Int { min, max } => {
            let n = value.as_i64().or_else(|| value.as_f64().filter(|f| f.fract() == 0.0 && f.abs() <= SAFE_INTEGER as f64).map(|f| f as i64));
            match n {
                Some(n) if (*min..=*max).contains(&n) => ok(),
                _ => Err(ProtocolError::malformed(path, format!("expected an integer in {min}..={max}"))),
            }
        }
        Shape::OpenObject => {
            if value.is_object() {
                ok()
            } else {
                Err(expected(path, "object", value))
            }
        }
        Shape::Const(c) => {
            if value.as_str() == Some(*c) {
                ok()
            } else {
                Err(ProtocolError::malformed(path, format!("expected \"{c}\"")))
            }
        }
        Shape::Enum(set) => {
            if value.as_str().is_some_and(|s| set.contains(&s)) {
                ok()
            } else {
                Err(ProtocolError::malformed(path, format!("expected one of {set:?}")))
            }
        }
        Shape::Pointer => {
            if value.as_str().is_some_and(patch::is_pointer) {
                ok()
            } else {
                Err(ProtocolError::malformed(path, "expected a JSON Pointer"))
            }
        }
        Shape::Object(object) => {
            let map = value.as_object().ok_or_else(|| expected(path, "object", value))?;
            object_fields(map, object, None, path, warnings).map(|m| m.map(Value::Object))
        }
        Shape::NonEmpty(list) => {
            if value.as_array().is_some_and(Vec::is_empty) {
                return Err(ProtocolError::Malformed { path: path.to_owned(), reason: "the list is empty".into() });
            }
            enforce(value, list, path, warnings)
        }
        Shape::Array(item) => {
            let list = value.as_array().ok_or_else(|| expected(path, "array", value))?;
            let mut out = Vec::with_capacity(list.len());
            for (i, v) in list.iter().enumerate() {
                let at = format!("{path}/{i}");
                match enforce(v, item, &at, warnings)? {
                    Some(v) => out.push(v),
                    None => warnings.push(Warning(format!("removed unrecognised element at {at}"))),
                }
            }
            Ok(Some(Value::Array(out)))
        }
        Shape::Union(union) => {
            let map = value.as_object().ok_or_else(|| expected(path, "object", value))?;
            let tag_path = child(path, union.tag);
            let tag = map.get(union.tag).ok_or_else(|| ProtocolError::malformed(&tag_path, "required"))?;
            let tag = tag.as_str().ok_or_else(|| expected(&tag_path, "string", tag))?;
            match union.variants.iter().find(|(name, _)| *name == tag) {
                Some((_, object)) => object_fields(map, object, Some(union.tag), path, warnings).map(|m| m.map(Value::Object)),
                None => Ok(None),
            }
        }
        Shape::StringOr(other) => {
            if value.is_string() {
                ok()
            } else {
                enforce(value, other, path, warnings)
            }
        }
        Shape::ComponentId => {
            if value.as_str().is_some_and(is_identifier) {
                ok()
            } else {
                Err(ProtocolError::malformed(path, "expected a component identifier"))
            }
        }
        Shape::ChildList => child_list(value, path),
        Shape::Dynamic(literal) => {
            if value.as_object().is_some_and(|m| m.contains_key("@path") || m.contains_key("@call")) {
                binding_or_call(value, path, 0)?;
                ok()
            } else {
                enforce(value, literal, path, warnings)
            }
        }
        Shape::Action => action(value, path),
        Shape::Checks => {
            let list = value.as_array().ok_or_else(|| expected(path, "array", value))?;
            for (i, rule) in list.iter().enumerate() {
                let at = format!("{path}/{i}");
                let map = rule.as_object().ok_or_else(|| expected(&at, "object", rule))?;
                let condition = map.get("condition").ok_or_else(|| ProtocolError::malformed(&at, "condition is required"))?;
                binding_or_call(condition, &at, 0)?;
                if map.get("message").is_some_and(|m| !m.is_string()) || map.keys().any(|k| k != "condition" && k != "message") {
                    return Err(ProtocolError::malformed(&at, "not a check rule"));
                }
            }
            ok()
        }
    }
}

fn object_fields(
    map: &Map<String, Value>,
    object: &Object,
    tag: Option<&str>,
    path: &str,
    warnings: &mut Vec<Warning>,
) -> Result<Option<Map<String, Value>>, ProtocolError> {
    let mut out = Map::new();
    if let Some((key, value)) = tag.and_then(|t| map.get_key_value(t)) {
        out.insert(key.clone(), value.clone());
    }
    for field in object.fields {
        let at = child(path, field.name);
        match map.get(field.name) {
            Some(v) => match enforce(v, field.shape, &at, warnings)? {
                Some(v) => {
                    out.insert(field.name.into(), v);
                }
                None if field.required => return Ok(None),
                None => warnings.push(Warning(format!("removed unrecognised value at {at}"))),
            },
            None if field.required => return Err(ProtocolError::malformed(&at, "required")),
            None => {}
        }
    }
    for (key, value) in map {
        if out.contains_key(key) || object.fields.iter().any(|f| f.name == key) || tag == Some(key.as_str()) {
            continue;
        }
        if object.open {
            out.insert(key.clone(), value.clone());
        } else {
            warnings.push(Warning(format!("removed unknown property {}", child(path, key))));
        }
    }
    Ok(Some(out))
}

fn child_list(value: &Value, path: &str) -> Result<Option<Value>, ProtocolError> {
    let id = |v: &Value| v.as_str().is_some_and(is_identifier);
    let valid = match value {
        Value::Array(list) => list.iter().all(id),
        Value::Object(map) => map.len() == 2 && map.get("componentId").is_some_and(id) && map.get("path").is_some_and(Value::is_string),
        _ => false,
    };
    if valid { Ok(Some(value.clone())) } else { Err(ProtocolError::malformed(path, "expected a child list or a template")) }
}

/// Function calls nest through `args`; this bounds the recursion.
const CALL_DEPTH: usize = 16;

/// Validate `{"@path": …}` or `{"@call": …}`.
pub(crate) fn binding_or_call(value: &Value, path: &str, depth: usize) -> Result<(), ProtocolError> {
    let bad = |reason: &str| ProtocolError::malformed(path, reason);
    let map = value.as_object().ok_or_else(|| expected(path, "object", value))?;
    if let Some(target) = map.get("@path") {
        return if target.is_string() && map.len() == 1 { Ok(()) } else { Err(bad("not a data binding")) };
    }
    let name = map.get("@call").and_then(Value::as_str).ok_or_else(|| bad("expected @path or @call"))?;
    if name == "openUrl" {
        return Err(ProtocolError::Refused { path: path.into(), reason: "openUrl is not allowed".into() });
    }
    if name != "@index" && !crate::catalog::FUNCTIONS.contains(&name) {
        return Err(bad("unknown function"));
    }
    if map.keys().any(|k| !matches!(k.as_str(), "@call" | "args" | "catalogId" | "offset")) {
        return Err(bad("unknown function call member"));
    }
    let Some(args) = map.get("args") else { return Ok(()) };
    let args = args.as_object().ok_or_else(|| bad("args must be an object"))?;
    args.values().try_for_each(|v| nested_calls(v, path, depth.saturating_add(1)))
}

/// Every `@call` object anywhere inside a value must pass the same checks.
fn nested_calls(value: &Value, path: &str, depth: usize) -> Result<(), ProtocolError> {
    if depth > CALL_DEPTH {
        return Err(ProtocolError::Limit("function call nesting"));
    }
    match value {
        Value::Object(map) if map.contains_key("@call") => binding_or_call(value, path, depth),
        Value::Object(map) => map.values().try_for_each(|v| nested_calls(v, path, depth.saturating_add(1))),
        Value::Array(list) => list.iter().try_for_each(|v| nested_calls(v, path, depth.saturating_add(1))),
        _ => Ok(()),
    }
}

fn action(value: &Value, path: &str) -> Result<Option<Value>, ProtocolError> {
    let bad = |reason: &str| ProtocolError::malformed(path, reason);
    let map = value.as_object().filter(|m| m.len() == 1).ok_or_else(|| bad("expected an event or a functionCall"))?;
    if let Some(call) = map.get("functionCall") {
        binding_or_call(call, path, 0)?;
    } else {
        let event = map.get("event").and_then(Value::as_object).ok_or_else(|| bad("expected an event or a functionCall"))?;
        if !event.get("name").is_some_and(Value::is_string) {
            return Err(bad("event name is required"));
        }
        if event.keys().any(|k| !matches!(k.as_str(), "name" | "userMessage" | "context")) {
            return Err(bad("unknown event member"));
        }
        if let Some(context) = event.get("context") {
            let context = context.as_object().ok_or_else(|| bad("context must be an object"))?;
            context.values().try_for_each(|v| nested_calls(v, path, 0))?;
        }
        if let Some(message) = event.get("userMessage") {
            nested_calls(message, path, 0)?;
        }
    }
    Ok(Some(value.clone()))
}

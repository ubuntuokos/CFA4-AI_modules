//! A2UI 1.0 `agent_to_renderer` adapter (`a2ui-project/a2ui`, pinned commit
//! `f0c7a699740993cde0ba9fc9709731ad5506da0f`,
//! `specification/v1_0/json/agent_to_renderer.json`, SHA-256
//! `d15e9233bffd8a73f7e5b043a2b095eb5418d5779364b45db30a2f9ce70c3b61`).
//! Version 0.9 is not supported. Function calls between renderer and agent are
//! reported, not executed.

use serde_json::Value;

use crate::shape::{self, Object, Shape, opt, req};
use crate::surface::{Applied, Command, SurfaceStore};
use crate::{Limits, ProtocolError, Warning};

const STR: Shape = Shape::Str;
const ANY: Shape = Shape::Any;
const BOOL: Shape = Shape::Bool;
const OPEN: Shape = Shape::OpenObject;
// Each component is checked against the catalog, one by one.
const COMPONENTS: Shape = Shape::Array(&OPEN);

const CREATE: Object = Object {
    fields: &[
        req("surfaceId", &STR),
        opt("catalogId", &STR),
        opt("sendDataModel", &BOOL),
        opt("components", &COMPONENTS),
        opt("dataModel", &OPEN),
        opt("metadata", &OPEN),
    ],
    open: false,
};
const UPDATE_COMPONENTS: Object = Object { fields: &[req("surfaceId", &STR), req("components", &COMPONENTS)], open: false };
const UPDATE_DATA: Object = Object { fields: &[req("surfaceId", &STR), opt("path", &STR), req("value", &ANY)], open: false };
const DELETE: Object = Object { fields: &[req("surfaceId", &STR)], open: false };

/// A parsed message: a command for the store, or something CFA4 does not do.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub command: Option<Command>,
    pub warnings: Vec<Warning>,
}

pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Message, ProtocolError> {
    if bytes.len() > limits.message_bytes {
        return Err(ProtocolError::Limit("message size"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| ProtocolError::malformed("", e.to_string()))?;
    from_value(&value)
}

/// Convert one decoded message. The caller bounds its size.
pub fn from_value(value: &Value) -> Result<Message, ProtocolError> {
    let bad = |reason: &str| ProtocolError::malformed("", reason);
    let envelope = value.as_object().ok_or_else(|| bad("expected an object"))?;
    if envelope.get("version").and_then(Value::as_str) != Some("1.0") {
        return Err(ProtocolError::malformed("/version", "only A2UI 1.0 is supported"));
    }
    let mut keys = envelope.keys().filter(|k| *k != "version");
    let (Some(kind), None) = (keys.next(), keys.next()) else {
        return Err(bad("a message has exactly one of createSurface, updateComponents, updateDataModel, deleteSurface"));
    };
    let object = match kind.as_str() {
        "createSurface" => &CREATE,
        "updateComponents" => &UPDATE_COMPONENTS,
        "updateDataModel" => &UPDATE_DATA,
        "deleteSurface" => &DELETE,
        "callRendererFunction" | "agentFunctionResponse" => {
            return Ok(Message { command: None, warnings: vec![Warning(format!("{kind} is not supported"))] });
        }
        _ => return Err(bad("unknown message type")),
    };
    let body = envelope.get(kind).and_then(Value::as_object).ok_or_else(|| bad("the message body must be an object"))?;
    let mut warnings = Vec::new();
    let at = format!("/{kind}");
    let clean = shape::enforce(&Value::Object(body.clone()), &Shape::Object(object), &at, &mut warnings)?.ok_or_else(|| bad("unrecognised message"))?;
    let text = |name: &str| clean.get(name).and_then(Value::as_str).map(str::to_owned);
    let surface_id = text("surfaceId").ok_or_else(|| bad("surfaceId is required"))?;
    let components = || clean.get("components").and_then(Value::as_array).cloned().unwrap_or_default();
    let command = match kind.as_str() {
        "createSurface" => Command::Create {
            surface_id,
            catalog_id: text("catalogId"),
            send_data_model: clean.get("sendDataModel").and_then(Value::as_bool).unwrap_or(false),
            data: clean.get("dataModel").cloned(),
            components: components(),
        },
        "updateComponents" => {
            let components = components();
            if components.is_empty() {
                return Err(ProtocolError::malformed(&at, "components must not be empty"));
            }
            Command::UpdateComponents { surface_id, components }
        }
        "updateDataModel" => Command::UpdateData { surface_id, path: text("path").unwrap_or_default(), value: clean.get("value").cloned().unwrap_or_default() },
        _ => Command::Delete { surface_id },
    };
    Ok(Message { command: Some(command), warnings })
}

/// Parse one message and apply it. The warnings of both steps come together;
/// a message CFA4 does not act on yields only warnings.
pub fn apply(store: &mut SurfaceStore, bytes: &[u8]) -> Result<Applied, ProtocolError> {
    let Message { command, mut warnings } = parse(bytes, store.limits())?;
    let Some(command) = command else {
        return Ok(Applied { surface_id: String::new(), version: None, warnings });
    };
    let mut applied = store.apply(command)?;
    warnings.append(&mut applied.warnings);
    applied.warnings = warnings;
    Ok(applied)
}

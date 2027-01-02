//! What a person does on a surface (CFA4-AG-UI-INTEGRATION-001 F3, section 5.3).
//!
//! An interaction names a component and the surface version the person saw.
//! What it means is read from the surface CFA4 holds, never from the caller.
//! It can only change local state, send a message to the agent, or **ask** for
//! an engine command. There is no outcome that approves anything: the host
//! sends a command request down the same path as an agent's tool call
//! (`ToolHost` and `cfa4-approval`), where a person decides in native widgets.

use serde_json::{Map, Value};

use crate::surface::{Applied, Command, ComponentKind, Surface, SurfaceStore, absolute};
use crate::{Limits, ProtocolError, patch};

/// The event name by which a button asks for an engine command.
pub const COMMAND_EVENT: &str = "cfa4.command";

/// Data bindings resolve to at most this depth inside an event context.
const CONTEXT_DEPTH: usize = 16;

/// What the renderer reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    /// A button was pressed.
    Press,
    /// An input now holds this value.
    Change(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interaction {
    pub surface_id: String,
    /// The version the person saw.
    pub version: u64,
    pub component_id: String,
    /// The template item the component was drawn in; `""` outside templates.
    pub scope: String,
    pub gesture: Gesture,
}

/// Who is acting. Both come from the host, not from the surface or the agent.
#[derive(Clone, Copy, Debug)]
pub struct Rights<'a> {
    /// The project open now.
    pub project_uuid: &'a str,
    /// The engine commands in the manifest of the agent that made the surface.
    /// A surface gets no more rights than its agent.
    pub commands: &'a [String],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Only the surface changed; no model is called. `version` is the new one.
    Local { version: u64 },
    /// A typed message to the agent of `job_id`.
    Agent { job_id: String, name: String, context: Map<String, Value>, message: Option<String> },
    /// A request for an engine command. Nothing is approved or run.
    Command { job_id: String, command: String, input: Map<String, Value> },
    /// A catalog function the renderer runs itself.
    Function { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionError {
    #[error("the surface changed since it was shown (now version {current})")]
    Stale { current: u64 },
    #[error("no such surface or component")]
    Unknown,
    #[error("the interaction does not fit the component")]
    Invalid,
    #[error("not allowed: {0}")]
    Forbidden(&'static str),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
}

/// Check one interaction against the surface and say what it asks for.
pub fn handle(store: &mut SurfaceStore, interaction: &Interaction, rights: Rights<'_>) -> Result<Outcome, ActionError> {
    let limits = *store.limits();
    let surface = store.surface(&interaction.surface_id).ok_or(ActionError::Unknown)?;
    if surface.version != interaction.version {
        return Err(ActionError::Stale { current: surface.version });
    }
    if surface.origin.project_uuid != rights.project_uuid {
        return Err(ActionError::Forbidden("the surface belongs to another project"));
    }
    let component = surface.component(&interaction.component_id).ok_or(ActionError::Unknown)?;
    let ComponentKind::Known(spec) = component.kind else { return Err(ActionError::Invalid) };
    if !surface.has_instance(&component.id, &interaction.scope, &limits) {
        return Err(ActionError::Unknown);
    }
    match &interaction.gesture {
        Gesture::Press if spec.events.contains(&"action") => press(surface, component.properties.get("action"), &interaction.scope, rights, &limits),
        Gesture::Change(value) if spec.events.contains(&"change") => {
            check_value(spec.name, &component.properties, value)?;
            let path = component.properties.get("value").and_then(|v| v.get("@path")).and_then(Value::as_str);
            let Some(path) = path else { return Ok(Outcome::Local { version: surface.version }) };
            let command = Command::UpdateData { surface_id: surface.id.clone(), path: absolute(&interaction.scope, path), value: value.clone() };
            let Applied { version, .. } = store.apply(command)?;
            Ok(Outcome::Local { version: version.ok_or(ActionError::Unknown)? })
        }
        _ => Err(ActionError::Invalid),
    }
}

fn press(surface: &Surface, action: Option<&Value>, scope: &str, rights: Rights<'_>, limits: &Limits) -> Result<Outcome, ActionError> {
    let action = action.ok_or(ActionError::Invalid)?;
    if let Some(name) = action.get("functionCall").and_then(|c| c.get("@call")).and_then(Value::as_str) {
        return Ok(Outcome::Function { name: name.into() });
    }
    let event = action.get("event").and_then(Value::as_object).ok_or(ActionError::Invalid)?;
    let name = event.get("name").and_then(Value::as_str).ok_or(ActionError::Invalid)?;
    let raw = event.get("context").and_then(Value::as_object).cloned().unwrap_or_default();
    let job_id = surface.origin.job_id.clone();
    let mut budget = limits.message_bytes;
    if name != COMMAND_EVENT {
        let mut context = Map::new();
        for (key, value) in &raw {
            context.insert(key.clone(), resolved(surface, scope, value, 0, &mut budget)?);
        }
        let message = match event.get("userMessage") {
            Some(m) => resolved(surface, scope, m, 0, &mut budget)?.as_str().map(str::to_owned),
            None => None,
        };
        return Ok(Outcome::Agent { job_id, name: name.into(), context, message });
    }
    // The command is written out in the component: data cannot swap it after
    // the person has read the button.
    let command = raw.get("command").and_then(Value::as_str).ok_or(ActionError::Forbidden("the command must be a literal name"))?;
    if !rights.commands.iter().any(|c| c == command) {
        return Err(ActionError::Forbidden("the agent may not use this command"));
    }
    let input = match raw.get("input") {
        Some(value) => match resolved(surface, scope, value, 0, &mut budget)? {
            Value::Object(input) => input,
            _ => return Err(ActionError::Invalid),
        },
        None => Map::new(),
    };
    Ok(Outcome::Command { job_id, command: command.into(), input })
}

/// `value` with its data bindings replaced. Function calls are not evaluated
/// here, so a context that needs one is refused.
fn resolved(surface: &Surface, scope: &str, value: &Value, depth: usize, budget: &mut usize) -> Result<Value, ActionError> {
    let too_big = || ActionError::Protocol(ProtocolError::Limit("action context"));
    if depth > CONTEXT_DEPTH {
        return Err(too_big());
    }
    Ok(match value {
        Value::Object(map) if map.contains_key("@call") => return Err(ActionError::Invalid),
        Value::Object(map) => match map.get("@path").and_then(Value::as_str) {
            Some(path) => {
                let found = surface.resolve(scope, path).ok_or(ActionError::Invalid)?;
                let size = patch::measure(found, *budget, CONTEXT_DEPTH).ok_or_else(too_big)?;
                *budget = budget.saturating_sub(size);
                found.clone()
            }
            None => Value::Object(
                map.iter().map(|(k, v)| Ok((k.clone(), resolved(surface, scope, v, depth.saturating_add(1), budget)?))).collect::<Result<_, ActionError>>()?,
            ),
        },
        Value::Array(list) => Value::Array(list.iter().map(|v| resolved(surface, scope, v, depth.saturating_add(1), budget)).collect::<Result<_, _>>()?),
        other => other.clone(),
    })
}

/// A changed value has to be of the kind the input produces.
fn check_value(component: &str, properties: &Map<String, Value>, value: &Value) -> Result<(), ActionError> {
    let number = |name: &str| properties.get(name).and_then(Value::as_f64);
    let fits = match component {
        "CheckBox" => value.is_boolean(),
        "TextField" | "DateTimeInput" => value.is_string(),
        "Slider" => value.as_f64().is_some_and(|v| v >= number("min").unwrap_or(0.0) && number("max").is_some_and(|max| v <= max)),
        "ChoicePicker" => value.as_array().is_some_and(|chosen| {
            let options = properties.get("options").and_then(Value::as_array);
            let single = properties.get("variant").and_then(Value::as_str) == Some("mutuallyExclusive");
            chosen.len() <= options.map_or(0, Vec::len)
                && (!single || chosen.len() <= 1)
                && chosen
                    .iter()
                    .all(|c| c.as_str().is_some_and(|c| options.is_some_and(|o| o.iter().any(|o| o.get("value").and_then(Value::as_str) == Some(c)))))
        }),
        _ => false,
    };
    if fits { Ok(()) } else { Err(ActionError::Invalid) }
}

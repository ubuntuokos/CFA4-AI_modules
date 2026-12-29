//! AG-UI 1.0 (`spec/1.0/schema.json` of `ag-ui-protocol/ag-ui`, pinned commit
//! `3cd41f922185583e56930bae48e1f56b68e21747`, SHA-256
//! `4b5c93226838a0e72d88e6c5df20633c686c49fcb75d9be2815c6cbf9e48e71a`).
//!
//! The pipeline is the specification's: enforcement ([`parse`]) → chunk
//! expansion → verification → application (both in [`Session`]).

mod event;
mod schema;
mod session;

pub use event::{Event, Interrupt, Outcome, SubagentOutcome, TokenUsage};
pub use session::{RunState, Session};

use serde_json::Value;

use crate::{Limits, ProtocolError, Warning, shape};

/// The protocol version this crate implements.
pub const PROTOCOL_VERSION: &str = "1.0";

/// The result of enforcement on one wire event.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    /// `None`: an unrecognised event type, dropped.
    pub event: Option<Event>,
    pub warnings: Vec<Warning>,
}

/// Parse and enforce one event from its JSON bytes.
pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Parsed, ProtocolError> {
    if bytes.len() > limits.message_bytes {
        return Err(ProtocolError::Limit("event size"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| ProtocolError::malformed("", e.to_string()))?;
    enforce_event(&value)
}

/// Enforce one already decoded event. The caller bounds its size.
pub fn enforce_event(value: &Value) -> Result<Parsed, ProtocolError> {
    let mut warnings = Vec::new();
    let Some(clean) = shape::enforce(value, &schema::EVENT, "", &mut warnings)? else {
        let name = value.get("type").and_then(Value::as_str).unwrap_or("?");
        let name: String = name.chars().take(64).collect();
        warnings.push(Warning(format!("dropped an event of unrecognised type {name}")));
        return Ok(Parsed { event: None, warnings });
    };
    let event = serde_json::from_value(clean).map_err(|e| ProtocolError::malformed("", e.to_string()))?;
    Ok(Parsed { event: Some(event), warnings })
}

/// Check a `RunAgentInput` (the request body of a run); returns it with
/// unrecognised material removed.
pub fn enforce_run_input(value: &Value) -> Result<(Value, Vec<Warning>), ProtocolError> {
    let mut warnings = Vec::new();
    let clean = shape::enforce(value, &schema::RUN_AGENT_INPUT, "", &mut warnings)?.ok_or_else(|| ProtocolError::malformed("", "unrecognised run input"))?;
    Ok((clean, warnings))
}

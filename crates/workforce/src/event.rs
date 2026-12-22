//! Secret-free workforce event / trace envelope, aligned with `tasks.outbox`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::WorkforceError;
use crate::limits::{MAX_EVENT_BYTES, MAX_ID_CHARS};
use crate::scan::{is_id, reject_injection, scan_json};

/// Schema id of the workforce envelope.
pub const EVENT_SCHEMA_ID: &str = "cfa4.workforce.event/v1";
/// Event version of this envelope.
pub const EVENT_VERSION: u32 = 1;

/// Unified Event/Trace envelope. Field names follow the store Canonical Envelope
/// plus the WorkPlan identifiers required by the workforce plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkforceEventEnvelope {
    pub event_id: String,
    pub event_type: String,
    pub event_version: u32,
    pub occurred_at: String,
    #[serde(default)]
    pub published_at: Option<String>,
    pub producer: String,
    pub producer_instance: String,
    pub correlation_id: String,
    #[serde(default)]
    pub causation_id: Option<String>,
    pub trace_id: String,
    pub schema_id: String,
    pub schema_version: u32,
    pub content_type: String,
    pub classification: String,
    pub workplan_id: String,
    pub workplan_version: u32,
    #[serde(default)]
    pub subtask_id: Option<String>,
    pub policy_version: String,
    pub actor: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub job_id: Option<String>,
    pub payload: Value,
    #[serde(default)]
    pub metadata: Value,
}

/// Replayable trace record derived from envelopes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceRecord {
    pub workplan_id: String,
    pub workplan_version: u32,
    pub events: Vec<WorkforceEventEnvelope>,
}

impl WorkforceEventEnvelope {
    /// Parses and validates an envelope. Secrets and media blobs are refused.
    pub fn parse_json(text: &str) -> Result<Self, WorkforceError> {
        if text.len() > MAX_EVENT_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        if text.trim().is_empty() {
            return Err(WorkforceError::Truncated);
        }
        let value: Value = serde_json::from_str(text).map_err(|e| if e.is_eof() { WorkforceError::Truncated } else { WorkforceError::Parse(e.to_string()) })?;
        scan_json(&value, text.len(), MAX_EVENT_BYTES)?;
        let envelope: Self = serde_json::from_value(value).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        envelope.validate()?;
        Ok(envelope)
    }

    /// Validates ids, timestamps, schema and a secret-free payload.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        check_uuidish("event_id", &self.event_id)?;
        check_id("event_type", &self.event_type)?;
        if self.event_version != EVENT_VERSION {
            return Err(WorkforceError::Version(self.event_version.to_string()));
        }
        parse_rfc3339(&self.occurred_at)?;
        if let Some(published) = &self.published_at {
            parse_rfc3339(published)?;
        }
        check_id("producer", &self.producer)?;
        check_id("producer_instance", &self.producer_instance)?;
        check_uuidish("correlation_id", &self.correlation_id)?;
        if let Some(causation) = &self.causation_id {
            check_uuidish("causation_id", causation)?;
        }
        check_id("trace_id", &self.trace_id)?;
        if self.schema_id != EVENT_SCHEMA_ID {
            return Err(WorkforceError::Version(self.schema_id.clone()));
        }
        if self.content_type != "application/json" {
            return Err(WorkforceError::Field("content_type"));
        }
        if self.classification != "internal" {
            return Err(WorkforceError::Field("classification"));
        }
        check_id("workplan_id", &self.workplan_id)?;
        if self.workplan_version == 0 {
            return Err(WorkforceError::Field("workplan_version"));
        }
        if let Some(subtask) = &self.subtask_id {
            check_id("subtask_id", subtask)?;
        }
        if !crate::scan::is_policy_version(&self.policy_version) {
            return Err(WorkforceError::Field("policy_version"));
        }
        reject_injection("policy_version", &self.policy_version)?;
        check_id("actor", &self.actor)?;
        if let Some(task_id) = &self.task_id {
            check_id("task_id", task_id)?;
        }
        if let Some(job_id) = &self.job_id {
            check_id("job_id", job_id)?;
        }
        let payload_bytes = serde_json::to_vec(&self.payload).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        scan_json(&self.payload, payload_bytes.len(), crate::limits::MAX_STATE_BYTES)?;
        let metadata = if self.metadata.is_null() { Value::Object(Default::default()) } else { self.metadata.clone() };
        let metadata_bytes = serde_json::to_vec(&metadata).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        scan_json(&metadata, metadata_bytes.len(), crate::limits::MAX_STATE_BYTES)?;
        Ok(())
    }
}

impl TraceRecord {
    /// Validates every envelope and that they share one WorkPlan identity.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        check_id("workplan_id", &self.workplan_id)?;
        if self.events.is_empty() {
            return Err(WorkforceError::Field("events"));
        }
        for event in &self.events {
            event.validate()?;
            if event.workplan_id != self.workplan_id || event.workplan_version != self.workplan_version {
                return Err(WorkforceError::Correlation);
            }
        }
        Ok(())
    }
}

fn parse_rfc3339(text: &str) -> Result<(), WorkforceError> {
    chrono::DateTime::parse_from_rfc3339(text).map(|_| ()).map_err(|_| WorkforceError::Field("timestamp"))
}

fn check_id(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if !is_id(value) || value.len() > MAX_ID_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}

fn check_uuidish(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    // Outbox `event_id` is UUIDv7; correlation may be a UUID or a CFA4 id.
    if is_uuid(value) || is_id(value) { reject_injection(field, value) } else { Err(WorkforceError::Field(field)) }
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, byte) in bytes.iter().enumerate() {
        match i {
            8 | 13 | 18 | 23 => {
                if *byte != b'-' {
                    return false;
                }
            }
            _ => {
                if !byte.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

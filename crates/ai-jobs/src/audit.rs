//! The audit chain of one AI job run (plan 4. pont, `audit` modul; AC-03, AC-12).
//!
//! The canonical form and the hash come from the common `cfa4-audit` crate (L1, D-I): an event is
//! a JSON object with `seq`, `prev_hash`, `action` and the step's fields, and `hash` is
//! `SHA-256("cfa4-audit/v1" || 0x00 || canonical bytes)` over every field except `hash` itself.
//! The chain carries no clock and no random value: the same job and the same scripted model
//! answers give byte-identical events (AC-12).

use serde_json::{Map, Value};

use crate::error::AiJobsError;

/// The hash chain of one run's audit events. The first event's `prev_hash` is the genesis hash of
/// `cfa4-audit` (32 zero bytes, lower-case hex).
#[derive(Clone, Debug)]
pub struct AuditChain {
    seq: u64,
    prev_hash: String,
}

impl Default for AuditChain {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditChain {
    /// A new chain at `seq = 1` with the genesis `prev_hash`.
    pub fn new() -> Self {
        Self { seq: 1, prev_hash: cfa4_audit::to_hex(&cfa4_audit::GENESIS_PREV_HASH) }
    }

    /// Continues a chain after its last event (`seq` and `hash`): the next event gets `seq + 1`
    /// and `prev_hash` = the last event's `hash`. Used to close the first run's chain at the
    /// handoff (WP6) and to resume a chain later (WP7).
    pub fn continue_after(last: &Value) -> Result<Self, AiJobsError> {
        let seq = last.get("seq").and_then(Value::as_u64).ok_or_else(|| AiJobsError::Audit("the last event has no `seq`".into()))?;
        let hash = last.get("hash").and_then(Value::as_str).ok_or_else(|| AiJobsError::Audit("the last event has no `hash`".into()))?;
        Ok(Self { seq: seq.saturating_add(1), prev_hash: hash.to_owned() })
    }

    /// The next event of the chain: `seq`, `prev_hash`, `action`, the given fields and `hash`.
    /// Fields follow the `cfa4-audit` rules: only integers in the `int64` range, no floats.
    pub fn next(&mut self, action: &str, fields: Map<String, Value>) -> Result<Value, AiJobsError> {
        let mut event = Map::new();
        event.insert("seq".into(), Value::from(self.seq));
        event.insert("prev_hash".into(), Value::String(self.prev_hash.clone()));
        event.insert("action".into(), Value::String(action.to_owned()));
        for (key, value) in fields {
            event.insert(key, value);
        }
        let hash = cfa4_audit::event_hash(&Value::Object(event.clone())).map_err(|e| AiJobsError::Audit(e.to_string()))?;
        let hex = cfa4_audit::to_hex(&hash);
        event.insert("hash".into(), Value::String(hex.clone()));
        self.seq = self.seq.saturating_add(1);
        self.prev_hash = hex;
        Ok(Value::Object(event))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fields(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    #[test]
    fn the_chain_links_events_and_hashes_the_canonical_form() {
        let mut chain = AuditChain::new();
        let first = chain.next("ai.job.step", fields(json!({"step": 1, "task_id": "t"}))).unwrap();
        let second = chain.next("ai.job.step", fields(json!({"step": 2, "task_id": "t"}))).unwrap();
        assert_eq!(first["seq"], json!(1));
        assert_eq!(first["prev_hash"], json!("0".repeat(64)));
        assert_eq!(second["prev_hash"], first["hash"]);
        for event in [&first, &second] {
            let hash = cfa4_audit::event_hash(event).unwrap();
            assert_eq!(event["hash"], json!(cfa4_audit::to_hex(&hash)));
        }
        // a different field changes the hash
        let mut other = AuditChain::new();
        let changed = other.next("ai.job.step", fields(json!({"step": 1, "task_id": "u"}))).unwrap();
        assert_ne!(changed["hash"], first["hash"]);
    }

    #[test]
    fn a_float_field_is_refused_with_a_stable_code() {
        let mut chain = AuditChain::new();
        let bad = chain.next("ai.job.step", fields(json!({"ratio": 1.5}))).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_AUDIT");
    }
}

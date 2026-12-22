//! Canonical SHA-256 digests for WorkPlan graphs, capabilities and policy.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::WorkforceError;
use crate::scan::is_sha256_hex;

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in hash {
        out.push(hex_digit(byte >> 4));
        out.push(hex_digit(byte & 0x0f));
    }
    out
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => char::from(b'0' + nibble),
        _ => char::from(b'a' + (nibble - 10)),
    }
}

/// Canonical JSON bytes: object keys sorted, no extra whitespace.
pub fn canonical_json<T: Serialize>(value: &T) -> Result<Vec<u8>, WorkforceError> {
    let raw = serde_json::to_value(value).map_err(|e| WorkforceError::Parse(e.to_string()))?;
    let canonical = sort_value(raw);
    serde_json::to_vec(&canonical).map_err(|e| WorkforceError::Parse(e.to_string()))
}

fn sort_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<String> = map.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(child) = map.get(&key) {
                    out.insert(key, sort_value(child.clone()));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_value).collect()),
        other => other,
    }
}

/// SHA-256 hex of the canonical JSON form of `value`.
pub fn digest_of<T: Serialize>(value: &T) -> Result<String, WorkforceError> {
    Ok(sha256_hex(&canonical_json(value)?))
}

/// Fail-closed comparison of a pinned digest against freshly computed bytes.
pub fn verify_digest(kind: &'static str, pinned: &str, computed: &str) -> Result<(), WorkforceError> {
    if !is_sha256_hex(pinned) || !is_sha256_hex(computed) || pinned != computed {
        return Err(WorkforceError::DigestMismatch(kind));
    }
    Ok(())
}

/// Deterministic composite idempotency key:
/// `parent_task_id + step_reference + input_digest + graph_version`.
pub fn idempotency_key(parent_task_id: &str, step_reference: &str, input_digest: &str, graph_version: &str) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(parent_task_id.as_bytes());
    bytes.push(0x1f);
    bytes.extend_from_slice(step_reference.as_bytes());
    bytes.push(0x1f);
    bytes.extend_from_slice(input_digest.as_bytes());
    bytes.push(0x1f);
    bytes.extend_from_slice(graph_version.as_bytes());
    sha256_hex(&bytes)
}

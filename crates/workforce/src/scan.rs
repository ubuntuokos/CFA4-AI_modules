//! Hostile-payload scanning: code injection, secrets and media blobs.

use serde_json::Value;

use crate::error::WorkforceError;
use crate::limits::{MAX_JSON_DEPTH, MAX_JSON_KEYS};

const INJECTION_MARKERS: &[&str] = &[
    "$(",
    "${",
    "`",
    "eval(",
    "exec(",
    "execfile(",
    "__import__",
    "subprocess",
    "os.system",
    "os.popen",
    "/bin/sh",
    "/bin/bash",
    "bash -c",
    "python -c",
    "python3 -c",
    "node -e",
    "perl -e",
    "ruby -e",
    "{{",
    "{%",
    "<%",
    "<script",
    "javascript:",
    "Function(",
    "import os",
    "from os import",
    "#!",
    "&&",
    "||",
    "; rm ",
    "| sh",
    "| bash",
];

const SECRET_KEYS: &[&str] =
    &["password", "passwd", "secret", "token", "api_key", "apikey", "access_key", "private_key", "stream_key", "authorization", "credential", "credentials"];

const MEDIA_KEYS: &[&str] =
    &["media_blob", "raw_media", "media_bytes", "blob", "base64_media", "frame_bytes", "pcm", "waveform_bytes", "video_bytes", "audio_bytes"];

/// Returns true when `text` looks like a shell, script or template payload.
pub fn looks_like_injection(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    INJECTION_MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Rejects a string field that carries a code-injection payload.
pub fn reject_injection(field: &str, text: &str) -> Result<(), WorkforceError> {
    if looks_like_injection(text) {
        return Err(WorkforceError::CodeInjection(field.to_owned()));
    }
    Ok(())
}

fn key_matches(key: &str, names: &[&str]) -> bool {
    let lower = key.to_ascii_lowercase();
    names.iter().any(|name| lower == *name || lower.ends_with(&format!("_{name}")) || lower.contains(name))
}

/// Walks a JSON value and rejects secrets, media blobs, injection strings and oversized trees.
pub fn scan_json(value: &Value, bytes: usize, max_bytes: usize) -> Result<(), WorkforceError> {
    if bytes > max_bytes {
        return Err(WorkforceError::TooLarge);
    }
    scan_value(value, 0)
}

fn scan_value(value: &Value, depth: usize) -> Result<(), WorkforceError> {
    if depth > MAX_JSON_DEPTH {
        return Err(WorkforceError::Limit("json_depth"));
    }
    match value {
        Value::String(text) => reject_injection("json", text),
        Value::Array(items) => {
            if items.len() > MAX_JSON_KEYS {
                return Err(WorkforceError::Limit("json_array"));
            }
            for item in items {
                scan_value(item, depth.saturating_add(1))?;
            }
            Ok(())
        }
        Value::Object(map) => {
            if map.len() > MAX_JSON_KEYS {
                return Err(WorkforceError::Limit("json_keys"));
            }
            for (key, child) in map {
                if key_matches(key, SECRET_KEYS) {
                    return Err(WorkforceError::Secret(key.clone()));
                }
                if key_matches(key, MEDIA_KEYS) {
                    return Err(WorkforceError::MediaBlob(key.clone()));
                }
                reject_injection(key, key)?;
                scan_value(child, depth.saturating_add(1))?;
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

/// Replaces secret-looking object fields with `"[redacted]"` for logs. Does not
/// make a forbidden document valid: validators still reject secrets.
pub fn redact_secrets(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, child) in map {
                if key_matches(key, SECRET_KEYS) {
                    out.insert(key.clone(), Value::String("[redacted]".to_owned()));
                } else {
                    out.insert(key.clone(), redact_secrets(child));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_secrets).collect()),
        other => other.clone(),
    }
}

/// True when `id` is a non-empty identifier of letters, digits, `.`, `_` or `-`.
pub fn is_id(id: &str) -> bool {
    if id.is_empty() || id.len() > crate::limits::MAX_ID_CHARS {
        return false;
    }
    id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// Policy versions may also contain `/` (for example `cfa4.competency-router.policy/v1`).
pub fn is_policy_version(value: &str) -> bool {
    if value.is_empty() || value.len() > crate::limits::MAX_ID_CHARS {
        return false;
    }
    value.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' || c == '/')
}

/// True when `digest` is 64 lowercase hex characters.
pub fn is_sha256_hex(digest: &str) -> bool {
    digest.len() == crate::limits::DIGEST_HEX_LEN && digest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

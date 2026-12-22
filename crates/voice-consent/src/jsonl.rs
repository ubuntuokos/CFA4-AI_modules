//! Optional JSONL export/import with chain re-validation.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use crate::chain::{AuditEntry, ConsentAuditChain};
use crate::error::{ConsentError, Result};
use crate::record::VoiceConsentRecord;

/// Snapshot written as JSONL: one consent record or audit entry per line, tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonlSnapshot {
    pub records: Vec<VoiceConsentRecord>,
    pub chain: ConsentAuditChain,
}

/// Writes records then chain entries. The chain is verified before any byte is written.
pub fn export_jsonl(path: &Path, records: &[VoiceConsentRecord], chain: &ConsentAuditChain) -> Result<()> {
    chain.verify_chain()?;
    for rec in records {
        rec.validate()?;
    }
    let mut file = fs::File::create(path).map_err(|e| ConsentError::Jsonl(e.to_string()))?;
    for rec in records {
        let line = serde_json::json!({ "kind": "consent", "record": rec });
        writeln!(file, "{}", serde_json::to_string(&line).map_err(|e| ConsentError::Jsonl(e.to_string()))?).map_err(|e| ConsentError::Jsonl(e.to_string()))?;
    }
    for entry in chain.entries() {
        let line = serde_json::json!({ "kind": "audit", "entry": entry });
        writeln!(file, "{}", serde_json::to_string(&line).map_err(|e| ConsentError::Jsonl(e.to_string()))?).map_err(|e| ConsentError::Jsonl(e.to_string()))?;
    }
    file.flush().map_err(|e| ConsentError::Jsonl(e.to_string()))?;
    Ok(())
}

/// Reads a JSONL file, rebuilds the ledger and re-validates the hash chain.
pub fn import_jsonl(path: &Path) -> Result<JsonlSnapshot> {
    let file = fs::File::open(path).map_err(|e| ConsentError::Jsonl(e.to_string()))?;
    let reader = BufReader::new(file);
    let mut records = Vec::new();
    let mut entries = Vec::new();
    for (i, line) in reader.lines().enumerate() {
        let line = line.map_err(|e| ConsentError::Jsonl(e.to_string()))?;
        if line.trim().is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(&line).map_err(|e| ConsentError::Jsonl(format!("line {}: {e}", i.saturating_add(1))))?;
        match value.get("kind").and_then(|k| k.as_str()) {
            Some("consent") => {
                let rec: VoiceConsentRecord =
                    serde_json::from_value(value.get("record").cloned().unwrap_or(serde_json::Value::Null)).map_err(|e| ConsentError::Jsonl(e.to_string()))?;
                rec.validate()?;
                records.push(rec);
            }
            Some("audit") => {
                let entry: AuditEntry =
                    serde_json::from_value(value.get("entry").cloned().unwrap_or(serde_json::Value::Null)).map_err(|e| ConsentError::Jsonl(e.to_string()))?;
                entries.push(entry);
            }
            _ => return Err(ConsentError::Jsonl(format!("line {}: unknown kind", i.saturating_add(1)))),
        }
    }
    let mut chain = ConsentAuditChain::new();
    chain.replace_verified(entries)?;
    Ok(JsonlSnapshot { records, chain })
}

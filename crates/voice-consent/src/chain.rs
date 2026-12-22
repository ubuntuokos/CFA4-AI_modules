//! Append-only RFC 8785 JCS + SHA-256 audit hash chain.

use cfa4_audit::canonical_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::{ConsentError, Result};

/// `prev_hash` of the first entry: 32 zero bytes as lowercase hex.
pub const GENESIS_PREV_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One append-only audit row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditEntry {
    pub seq: u64,
    pub prev_hash: String,
    pub action: String,
    pub payload: Value,
    pub entry_hash: String,
}

/// In-memory append-only chain. JSONL persistence is [`crate::jsonl`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentAuditChain {
    entries: Vec<AuditEntry>,
}

impl ConsentAuditChain {
    /// Empty chain.
    pub fn new() -> Self {
        Self::default()
    }

    /// Entries in append order.
    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    /// Hash of the last entry, or the genesis prev-hash when empty.
    pub fn tip_hash(&self) -> &str {
        self.entries.last().map(|e| e.entry_hash.as_str()).unwrap_or(GENESIS_PREV_HASH)
    }

    /// Appends `action` + `payload` and returns the new entry.
    pub fn append(&mut self, action: &str, payload: Value) -> Result<AuditEntry> {
        if action.is_empty() {
            return Err(ConsentError::Invalid { field: "action", reason: "empty" });
        }
        if !payload.is_object() {
            return Err(ConsentError::Invalid { field: "payload", reason: "must be a JSON object" });
        }
        let seq = u64::try_from(self.entries.len()).unwrap_or(u64::MAX).saturating_add(1);
        let prev_hash = self.tip_hash().to_owned();
        let jcs = jcs_payload(seq, action, &payload)?;
        let entry_hash = hash_link(&prev_hash, &jcs)?;
        let entry = AuditEntry { seq, prev_hash, action: action.to_owned(), payload, entry_hash };
        self.entries.push(entry.clone());
        Ok(entry)
    }

    /// Recomputes every link. A one-byte mutation, a deletion or a reorder fails.
    pub fn verify_chain(&self) -> Result<()> {
        let mut expect_prev = GENESIS_PREV_HASH.to_owned();
        for (i, entry) in self.entries.iter().enumerate() {
            let expect_seq = u64::try_from(i).unwrap_or(u64::MAX).saturating_add(1);
            if entry.seq != expect_seq {
                return Err(ConsentError::ChainBroken(entry.seq));
            }
            if entry.prev_hash != expect_prev {
                return Err(ConsentError::ChainBroken(entry.seq));
            }
            let jcs = jcs_payload(entry.seq, &entry.action, &entry.payload)?;
            let got = hash_link(&entry.prev_hash, &jcs)?;
            if got != entry.entry_hash {
                return Err(ConsentError::ChainBroken(entry.seq));
            }
            expect_prev = entry.entry_hash.clone();
        }
        Ok(())
    }

    /// Replaces the in-memory entries after a successful [`Self::verify_chain`].
    pub fn replace_verified(&mut self, entries: Vec<AuditEntry>) -> Result<()> {
        let next = Self { entries };
        next.verify_chain()?;
        *self = next;
        Ok(())
    }

    /// Mutable entries for tamper tests.
    #[cfg(test)]
    pub fn entries_mut_for_test(&mut self) -> &mut Vec<AuditEntry> {
        &mut self.entries
    }
}

/// RFC 8785 canonical bytes of `{seq, action, payload}` (no `prev_hash`, no `entry_hash`).
pub fn jcs_payload(seq: u64, action: &str, payload: &Value) -> Result<Vec<u8>> {
    let value = json!({ "seq": seq, "action": action, "payload": payload });
    canonical_bytes(&value).map_err(|e| ConsentError::Canonical(e.to_string()))
}

/// `SHA-256(prev_hash_bytes || jcs_payload)` as lowercase hex.
pub fn hash_link(prev_hash_hex: &str, jcs_payload: &[u8]) -> Result<String> {
    let prev = decode_hash(prev_hash_hex)?;
    let mut h = Sha256::new();
    h.update(prev);
    h.update(jcs_payload);
    Ok(to_hex(&h.finalize()))
}

fn decode_hash(hex: &str) -> Result<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(ConsentError::Invalid { field: "prev_hash", reason: "need 64 lowercase hex characters" });
    }
    let mut out = [0u8; 32];
    for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
        let Some(slot) = out.get_mut(i) else {
            return Err(ConsentError::Invalid { field: "prev_hash", reason: "need 64 lowercase hex characters" });
        };
        let hi = hex_nibble(*chunk.first().unwrap_or(&0))?;
        let lo = hex_nibble(*chunk.get(1).unwrap_or(&0))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err(ConsentError::Invalid { field: "prev_hash", reason: "need 64 lowercase hex characters" }),
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        s.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
        s.push(char::from_digit(u32::from(b & 15), 16).unwrap_or('0'));
    }
    s
}

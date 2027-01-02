//! Narrow Audio MCP tools, `human_only` gate and RFC 8785 JCS audit chain (AC-25, AC-26, AC-27, R5.12).
//!
//! Grant/revoke of consent, model download/install and licence acceptance are never admitted
//! from MCP, agent, CLI or API. Clone and conversion run only with an active, unrevoked,
//! unexpired `HumanGui` consent. Every allowed and refused call is appended to the audit chain.

use cfa4_audit::canonical_bytes;
use cfa4_voice_consent::{ExecutionOrigin, VoiceConsentGate, VoiceConsentScope};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::{PipelineError, Result};

/// `prev_hash` of the first MCP audit entry.
pub const GENESIS_PREV_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Why an Audio MCP call was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpGateError {
    /// `human_only` tool from MCP, agent, CLI or API (R5.12, AC-26).
    #[error("human_only audio tool refused")]
    HumanOnlyRequired,
    /// Clone or conversion without an active HumanGui consent (AC-25).
    #[error("active HumanGui voice consent is required")]
    ConsentRequired,
    /// Tool is not on the allow-list.
    #[error("unknown audio MCP tool `{0}`")]
    UnknownTool(String),
    /// Payload is not a JSON object or is missing a required field.
    #[error("invalid MCP payload: {0}")]
    InvalidPayload(&'static str),
    /// Audit chain could not be written or verified.
    #[error("MCP audit: {0}")]
    Audit(String),
}

/// One catalogued Audio MCP tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioMcpTool {
    pub name: String,
    pub human_only: bool,
    pub requires_consent: bool,
    pub offline: bool,
}

/// Allow-list of Audio MCP tools. `human_only` rows are listed so they can be refused by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioMcpCatalog {
    tools: Vec<AudioMcpTool>,
}

impl Default for AudioMcpCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMcpCatalog {
    /// Canonical M6 catalog.
    pub fn new() -> Self {
        let allowed = [
            "audio.asr.transcribe",
            "audio.vad.detect",
            "audio.tts.synthesize",
            "audio.align.force",
            "audio.diarize",
            "audio.separate",
            "audio.dereverb",
            "audio.denoise",
            "audio.conlang.synthesize",
            "audio.voice_studio.render",
        ];
        let consent = ["audio.voice_clone.execute", "audio.voice_conversion.execute"];
        let human = ["audio.voice_consent.grant", "audio.voice_consent.revoke", "audio.model.download", "audio.model.install", "audio.license.accept"];
        let mut tools = Vec::new();
        for name in allowed {
            tools.push(AudioMcpTool { name: name.into(), human_only: false, requires_consent: false, offline: true });
        }
        for name in consent {
            tools.push(AudioMcpTool { name: name.into(), human_only: false, requires_consent: true, offline: true });
        }
        for name in human {
            tools.push(AudioMcpTool { name: name.into(), human_only: true, requires_consent: false, offline: true });
        }
        Self { tools }
    }

    pub fn tools(&self) -> &[AudioMcpTool] {
        &self.tools
    }

    pub fn get(&self, name: &str) -> Option<&AudioMcpTool> {
        self.tools.iter().find(|t| t.name == name)
    }
}

/// Decision after the gate. Execution of allowed tools stays offline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCallOutcome {
    pub tool_name: String,
    pub allowed: bool,
    pub audit_hash: String,
    pub consent_id: Option<String>,
}

/// One append-only MCP audit row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpAuditEntry {
    pub seq: u64,
    pub prev_hash: String,
    pub action: String,
    pub payload: Value,
    pub entry_hash: String,
}

/// In-memory RFC 8785 JCS SHA-256 chain for Audio MCP calls (AC-27).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioMcpAuditChain {
    entries: Vec<McpAuditEntry>,
}

impl AudioMcpAuditChain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[McpAuditEntry] {
        &self.entries
    }

    pub fn tip_hash(&self) -> &str {
        self.entries.last().map(|e| e.entry_hash.as_str()).unwrap_or(GENESIS_PREV_HASH)
    }

    /// Appends `action` + object payload.
    pub fn append(&mut self, action: &str, payload: Value) -> std::result::Result<McpAuditEntry, McpGateError> {
        if action.is_empty() {
            return Err(McpGateError::Audit("empty action".into()));
        }
        if !payload.is_object() {
            return Err(McpGateError::Audit("payload must be a JSON object".into()));
        }
        let seq = u64::try_from(self.entries.len()).unwrap_or(u64::MAX).saturating_add(1);
        let prev_hash = self.tip_hash().to_owned();
        let jcs = jcs_payload(seq, action, &payload)?;
        let entry_hash = hash_link(&prev_hash, &jcs)?;
        let entry = McpAuditEntry { seq, prev_hash, action: action.to_owned(), payload, entry_hash };
        self.entries.push(entry.clone());
        Ok(entry)
    }

    /// Recomputes every link. Mutation, deletion or reorder fails.
    pub fn verify_chain(&self) -> std::result::Result<(), McpGateError> {
        let mut expect_prev = GENESIS_PREV_HASH.to_owned();
        for (i, entry) in self.entries.iter().enumerate() {
            let expect_seq = u64::try_from(i).unwrap_or(u64::MAX).saturating_add(1);
            if entry.seq != expect_seq || entry.prev_hash != expect_prev {
                return Err(McpGateError::Audit(format!("chain broken at seq {}", entry.seq)));
            }
            let jcs = jcs_payload(entry.seq, &entry.action, &entry.payload)?;
            let got = hash_link(&entry.prev_hash, &jcs)?;
            if got != entry.entry_hash {
                return Err(McpGateError::Audit(format!("chain broken at seq {}", entry.seq)));
            }
            expect_prev = entry.entry_hash.clone();
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn entries_mut_for_test(&mut self) -> &mut Vec<McpAuditEntry> {
        &mut self.entries
    }
}

/// Gate that evaluates one MCP call against the catalog, consent ledger and audit chain.
#[derive(Debug, Clone, Default)]
pub struct AudioMcpGate {
    catalog: AudioMcpCatalog,
}

impl AudioMcpGate {
    pub fn new() -> Self {
        Self { catalog: AudioMcpCatalog::new() }
    }

    pub fn catalog(&self) -> &AudioMcpCatalog {
        &self.catalog
    }

    /// Evaluates one call. Every allowed and refused call is audited.
    pub fn evaluate(
        &self,
        origin: ExecutionOrigin,
        tool_name: &str,
        payload: &Value,
        consent_ledger: &VoiceConsentGate,
        audit_chain: &mut AudioMcpAuditChain,
    ) -> std::result::Result<McpCallOutcome, McpGateError> {
        evaluate_mcp_call(origin, tool_name, payload, consent_ledger, audit_chain)
    }
}

/// Evaluates one Audio MCP call (AC-25, AC-26, AC-27, R5.12).
///
/// `human_only` tools from MCP / agent / CLI / API / automation always return
/// [`McpGateError::HumanOnlyRequired`]. Clone and conversion need
/// [`VoiceConsentGate::verify_active_consent`]. The call is appended to `audit_chain`
/// whether it is allowed or refused.
pub fn evaluate_mcp_call(
    origin: ExecutionOrigin,
    tool_name: &str,
    payload: &Value,
    consent_ledger: &VoiceConsentGate,
    audit_chain: &mut AudioMcpAuditChain,
) -> std::result::Result<McpCallOutcome, McpGateError> {
    if !payload.is_object() {
        audit_decision(audit_chain, origin, tool_name, payload, false, None, Some("invalid_payload"))?;
        return Err(McpGateError::InvalidPayload("payload must be a JSON object"));
    }
    let catalog = AudioMcpCatalog::new();
    let Some(tool) = catalog.get(tool_name) else {
        audit_decision(audit_chain, origin, tool_name, payload, false, None, Some("unknown_tool"))?;
        return Err(McpGateError::UnknownTool(tool_name.to_owned()));
    };

    if tool.human_only {
        // The MCP catalog is not the GUI gesture path. Grant, revoke, download, install
        // and licence acceptance stay on the GUI's own path (R5.12), including when
        // `origin` is HumanGui but the call still arrives through this MCP gate.
        audit_decision(audit_chain, origin, tool_name, payload, false, None, Some("human_only"))?;
        return Err(McpGateError::HumanOnlyRequired);
    }

    let mut consent_id = None;
    if tool.requires_consent {
        match admit_clone(tool_name, payload, consent_ledger) {
            Ok(id) => consent_id = Some(id),
            Err(err) => {
                audit_decision(audit_chain, origin, tool_name, payload, false, None, Some("consent_required"))?;
                return Err(err);
            }
        }
    }

    let entry = audit_decision(audit_chain, origin, tool_name, payload, true, consent_id.as_deref(), None)?;
    Ok(McpCallOutcome { tool_name: tool_name.to_owned(), allowed: true, audit_hash: entry.entry_hash, consent_id })
}

/// Runs an already-admitted offline tool. Does not download a model and does not use the network.
pub fn run_mcp_tool(outcome: &McpCallOutcome, payload: &Value) -> Result<Value> {
    if !outcome.allowed {
        return Err(PipelineError::Invalid("mcp call was not admitted"));
    }
    if !payload.is_object() {
        return Err(PipelineError::Mcp(McpGateError::InvalidPayload("payload must be a JSON object")));
    }
    Ok(json!({
        "tool": outcome.tool_name,
        "offline": true,
        "network": false,
        "audit_hash": outcome.audit_hash,
        "consent_id": outcome.consent_id,
        "status": "admitted",
    }))
}

fn admit_clone(tool_name: &str, payload: &Value, ledger: &VoiceConsentGate) -> std::result::Result<String, McpGateError> {
    let speaker = payload.get("speaker_id").and_then(Value::as_str).ok_or(McpGateError::InvalidPayload("speaker_id is required"))?;
    if speaker.trim().is_empty() {
        return Err(McpGateError::InvalidPayload("speaker_id is empty"));
    }
    let scope = if tool_name == "audio.voice_conversion.execute" { VoiceConsentScope::VoiceConversion } else { VoiceConsentScope::VoiceClone };
    let now = payload_now(payload)?;
    match ledger.verify_active_consent(speaker, scope, now) {
        Ok(rec) => {
            if rec.origin != ExecutionOrigin::HumanGui {
                return Err(McpGateError::ConsentRequired);
            }
            ledger.verify_chain().map_err(|e| McpGateError::Audit(e.to_string()))?;
            Ok(rec.consent_id)
        }
        Err(_) => Err(McpGateError::ConsentRequired),
    }
}

fn payload_now(payload: &Value) -> std::result::Result<DateTime<Utc>, McpGateError> {
    if let Some(secs) = payload.get("now_unix").and_then(Value::as_i64) {
        return Utc.timestamp_opt(secs, 0).single().ok_or(McpGateError::InvalidPayload("now_unix is not a valid UTC timestamp"));
    }
    Ok(Utc::now())
}

fn audit_decision(
    chain: &mut AudioMcpAuditChain,
    origin: ExecutionOrigin,
    tool_name: &str,
    payload: &Value,
    allowed: bool,
    consent_id: Option<&str>,
    reason: Option<&str>,
) -> std::result::Result<McpAuditEntry, McpGateError> {
    let action = if allowed { "audio.mcp.allow" } else { "audio.mcp.refuse" };
    let body = json!({
        "origin": origin_token(origin),
        "tool": tool_name,
        "allowed": allowed,
        "consent_id": consent_id,
        "reason": reason,
        "payload_keys": payload_keys(payload),
    });
    chain.append(action, body)
}

fn payload_keys(payload: &Value) -> Vec<String> {
    match payload {
        Value::Object(map) => {
            let mut keys: Vec<String> = map.keys().cloned().collect();
            keys.sort();
            keys
        }
        _ => Vec::new(),
    }
}

fn origin_token(origin: ExecutionOrigin) -> &'static str {
    match origin {
        ExecutionOrigin::HumanGui => "human_gui",
        ExecutionOrigin::Mcp => "mcp",
        ExecutionOrigin::Cli => "cli",
        ExecutionOrigin::Api => "api",
        ExecutionOrigin::Agent => "agent",
        ExecutionOrigin::Automation => "automation",
    }
}

fn jcs_payload(seq: u64, action: &str, payload: &Value) -> std::result::Result<Vec<u8>, McpGateError> {
    let value = json!({ "seq": seq, "action": action, "payload": payload });
    canonical_bytes(&value).map_err(|e| McpGateError::Audit(e.to_string()))
}

fn hash_link(prev_hash_hex: &str, jcs: &[u8]) -> std::result::Result<String, McpGateError> {
    let prev = decode_hash(prev_hash_hex)?;
    let mut h = Sha256::new();
    h.update(prev);
    h.update(jcs);
    Ok(to_hex(&h.finalize()))
}

fn decode_hash(hex: &str) -> std::result::Result<[u8; 32], McpGateError> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(McpGateError::Audit("need 64 lowercase hex characters".into()));
    }
    let mut out = [0u8; 32];
    for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
        let Some(slot) = out.get_mut(i) else {
            return Err(McpGateError::Audit("need 64 lowercase hex characters".into()));
        };
        let hi = hex_nibble(*chunk.first().unwrap_or(&0))?;
        let lo = hex_nibble(*chunk.get(1).unwrap_or(&0))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> std::result::Result<u8, McpGateError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err(McpGateError::Audit("need 64 lowercase hex characters".into())),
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn jcs_chain_detects_mutation_deletion_and_reorder() {
        let mut chain = AudioMcpAuditChain::new();
        chain.append("audio.mcp.allow", json!({"tool": "audio.asr.transcribe", "n": 1})).unwrap();
        chain.append("audio.mcp.allow", json!({"tool": "audio.vad.detect", "n": 2})).unwrap();
        chain.append("audio.mcp.refuse", json!({"tool": "audio.model.download", "n": 3})).unwrap();
        chain.verify_chain().unwrap();

        let jcs = jcs_payload(1, "audio.mcp.allow", &json!({"b": 1, "a": 2})).unwrap();
        assert_eq!(String::from_utf8(jcs).unwrap(), r#"{"action":"audio.mcp.allow","payload":{"a":2,"b":1},"seq":1}"#);

        let mut mutated = chain.clone();
        mutated.entries_mut_for_test()[1].payload = json!({"tool": "audio.vad.detect", "n": 99});
        assert!(mutated.verify_chain().is_err());

        let mut deleted = chain.clone();
        deleted.entries_mut_for_test().remove(1);
        assert!(deleted.verify_chain().is_err());

        let mut swapped = chain.clone();
        swapped.entries_mut_for_test().swap(0, 1);
        assert!(swapped.verify_chain().is_err());
    }
}

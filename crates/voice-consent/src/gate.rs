//! `human_only` consent gate over an in-memory ledger and the audit chain.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, Utc};
use serde_json::json;

use crate::chain::ConsentAuditChain;
use crate::error::{ConsentError, Result};
use crate::jsonl::{JsonlSnapshot, export_jsonl, import_jsonl};
use crate::origin::ExecutionOrigin;
use crate::record::{VoiceConsentRecord, VoiceConsentScope, check_sha256, check_text};

/// Inputs of one `human_only` grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantConsentRequest {
    pub consent_id: String,
    pub speaker_id: String,
    pub speaker_display_name: String,
    pub scope: VoiceConsentScope,
    pub evidence_sha256: String,
    pub granted_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// Result of a successful grant or revoke: the ledger row and the new audit hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentWrite {
    pub record: VoiceConsentRecord,
    pub audit_hash: String,
}

#[derive(Debug, Default)]
struct Inner {
    records: BTreeMap<String, VoiceConsentRecord>,
    chain: ConsentAuditChain,
}

/// In-memory consent ledger. Persistence is optional JSONL; there is no SQL.
#[derive(Debug, Default)]
pub struct VoiceConsentGate {
    inner: Mutex<Inner>,
}

impl VoiceConsentGate {
    /// Empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records a consent. Only [`ExecutionOrigin::HumanGui`] succeeds (R5.12).
    pub fn grant_consent(&self, origin: ExecutionOrigin, req: GrantConsentRequest) -> Result<ConsentWrite> {
        require_human(origin)?;
        check_text("consent_id", &req.consent_id)?;
        check_text("speaker_id", &req.speaker_id)?;
        check_text("speaker_display_name", &req.speaker_display_name)?;
        check_sha256(&req.evidence_sha256)?;
        let record = VoiceConsentRecord {
            consent_id: req.consent_id,
            speaker_id: req.speaker_id,
            speaker_display_name: req.speaker_display_name,
            scope: req.scope,
            evidence_sha256: req.evidence_sha256,
            granted_at: req.granted_at,
            expires_at: req.expires_at,
            revoked_at: None,
            origin,
        };
        record.validate()?;
        let mut g = self.lock();
        if g.records.contains_key(&record.consent_id) {
            return Err(ConsentError::Duplicate(record.consent_id));
        }
        let payload = json!({
            "consent_id": record.consent_id,
            "speaker_id": record.speaker_id,
            "speaker_display_name": record.speaker_display_name,
            "scope": record.scope.token(),
            "evidence_sha256": record.evidence_sha256,
            "granted_at": record.granted_at.to_rfc3339(),
            "expires_at": record.expires_at.map(|t| t.to_rfc3339()),
            "origin": "human_gui",
        });
        let entry = g.chain.append("voice_consent.grant", payload)?;
        g.records.insert(record.consent_id.clone(), record.clone());
        Ok(ConsentWrite { record, audit_hash: entry.entry_hash })
    }

    /// Revokes a consent. Only [`ExecutionOrigin::HumanGui`] succeeds (R5.12).
    pub fn revoke_consent(&self, origin: ExecutionOrigin, consent_id: &str, revoked_at: DateTime<Utc>) -> Result<ConsentWrite> {
        require_human(origin)?;
        check_text("consent_id", consent_id)?;
        let mut g = self.lock();
        let Some(existing) = g.records.get(consent_id).cloned() else {
            return Err(ConsentError::NotFound { speaker_id: consent_id.to_owned() });
        };
        if existing.revoked_at.is_some() {
            return Err(ConsentError::Revoked(consent_id.to_owned()));
        }
        let mut record = existing;
        record.revoked_at = Some(revoked_at);
        record.validate()?;
        let payload = json!({
            "consent_id": record.consent_id,
            "speaker_id": record.speaker_id,
            "scope": record.scope.token(),
            "revoked_at": revoked_at.to_rfc3339(),
            "origin": "human_gui",
        });
        let entry = g.chain.append("voice_consent.revoke", payload)?;
        g.records.insert(record.consent_id.clone(), record.clone());
        Ok(ConsentWrite { record, audit_hash: entry.entry_hash })
    }

    /// Requires a matching, unrevoked, unexpired consent for `speaker_id` and `scope`.
    pub fn verify_active_consent(&self, speaker_id: &str, scope: VoiceConsentScope, now: DateTime<Utc>) -> Result<VoiceConsentRecord> {
        check_text("speaker_id", speaker_id)?;
        let g = self.lock();
        let mut found_scope_mismatch = false;
        let mut last_revoked: Option<String> = None;
        let mut last_expired: Option<String> = None;
        let mut active: Option<VoiceConsentRecord> = None;
        for rec in g.records.values() {
            if rec.speaker_id != speaker_id {
                continue;
            }
            if rec.scope != scope {
                found_scope_mismatch = true;
                continue;
            }
            match rec.is_active_at(scope, now) {
                Ok(()) => active = Some(rec.clone()),
                Err(ConsentError::Revoked(id)) => last_revoked = Some(id),
                Err(ConsentError::Expired(id)) => last_expired = Some(id),
                Err(e) => return Err(e),
            }
        }
        if let Some(rec) = active {
            return Ok(rec);
        }
        if let Some(id) = last_revoked {
            return Err(ConsentError::Revoked(id));
        }
        if let Some(id) = last_expired {
            return Err(ConsentError::Expired(id));
        }
        if found_scope_mismatch {
            return Err(ConsentError::ScopeMismatch(scope.token()));
        }
        Err(ConsentError::NotFound { speaker_id: speaker_id.to_owned() })
    }

    /// Hash of the last audit entry, or the genesis prev-hash.
    pub fn audit_tip(&self) -> String {
        self.lock().chain.tip_hash().to_owned()
    }

    /// Full chain check.
    pub fn verify_chain(&self) -> Result<()> {
        self.lock().chain.verify_chain()
    }

    /// Snapshot of the chain (for tests and JSONL).
    pub fn chain_snapshot(&self) -> ConsentAuditChain {
        self.lock().chain.clone()
    }

    /// Snapshot of ledger rows.
    pub fn records_snapshot(&self) -> Vec<VoiceConsentRecord> {
        self.lock().records.values().cloned().collect()
    }

    /// Writes JSONL and re-validates the chain first.
    pub fn export_jsonl(&self, path: &Path) -> Result<()> {
        let g = self.lock();
        let records: Vec<_> = g.records.values().cloned().collect();
        export_jsonl(path, &records, &g.chain)
    }

    /// Replaces the in-memory ledger from a JSONL file after chain validation.
    pub fn import_jsonl(&self, path: &Path) -> Result<()> {
        let JsonlSnapshot { records, chain } = import_jsonl(path)?;
        let mut map = BTreeMap::new();
        for rec in records {
            rec.validate()?;
            if map.insert(rec.consent_id.clone(), rec).is_some() {
                return Err(ConsentError::Duplicate("jsonl".into()));
            }
        }
        let mut g = self.lock();
        g.records = map;
        g.chain = chain;
        Ok(())
    }
}

fn require_human(origin: ExecutionOrigin) -> Result<()> {
    if origin.may_human_only() { Ok(()) } else { Err(ConsentError::HumanOnlyRequired) }
}

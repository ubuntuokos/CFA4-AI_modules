//! In-memory suggestion store and structured approval log. Approved records are immutable to AI.

use cfa4_ai_jobs::AuditChain;
use cfa4_ai_jobs::approval::{ApprovalDecision, ApprovalStatus};
use chrono::{TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::CameraAiError;
use crate::suggest::Suggestion;

/// Proof that a person acted in the GUI. Only the engine's `execute_human` path constructs this.
#[derive(Clone, Copy, Debug)]
pub struct HumanGesture {
    _private: (),
}

impl HumanGesture {
    /// Engine-only constructor. Analysis code cannot mint a gesture.
    pub fn from_engine() -> Self {
        Self { _private: () }
    }
}

/// One structured approval-log row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApprovalLogEntry {
    pub seq: u64,
    pub suggestion_id: String,
    pub capability: String,
    pub decision: String,
    pub actor: String,
    pub at_utc: String,
    pub preview: Value,
    pub rationale: String,
}

/// Pending suggestions, approved records and the approval log.
#[derive(Clone, Debug, Default)]
pub struct Store {
    pending: Vec<Suggestion>,
    approved: Vec<Suggestion>,
    log: Vec<ApprovalLogEntry>,
    audit: AuditChain,
    audit_events: Vec<Value>,
}

impl Store {
    /// Insert a new pending suggestion. Never touches approved records.
    pub fn insert_pending(&mut self, suggestion: Suggestion) -> Result<(), CameraAiError> {
        if suggestion.status != ApprovalStatus::PendingReview {
            return Err(CameraAiError::NotPending(suggestion.id));
        }
        if self.approved.iter().any(|s| s.camera_id == suggestion.camera_id && s.capability == suggestion.capability) {
            return Err(CameraAiError::ApprovedLocked);
        }
        self.pending.retain(|s| s.id != suggestion.id);
        self.pending.push(suggestion);
        Ok(())
    }

    /// AI / automation cannot write approved data.
    pub fn overwrite_approved(&mut self, _camera_id: &str, _capability: &str, _preview: Value) -> Result<(), CameraAiError> {
        Err(CameraAiError::ApprovedLocked)
    }

    /// Record a person's approval. Requires [`HumanGesture`].
    pub fn approve(&mut self, gesture: HumanGesture, suggestion_id: &str, utc_ms: i64) -> Result<Suggestion, CameraAiError> {
        let _ = gesture;
        self.decide(suggestion_id, ApprovalDecision::Approved, utc_ms)
    }

    /// Record a person's rejection. Requires [`HumanGesture`].
    pub fn reject(&mut self, gesture: HumanGesture, suggestion_id: &str, utc_ms: i64) -> Result<Suggestion, CameraAiError> {
        let _ = gesture;
        self.decide(suggestion_id, ApprovalDecision::Rejected, utc_ms)
    }

    fn decide(&mut self, suggestion_id: &str, decision: ApprovalDecision, utc_ms: i64) -> Result<Suggestion, CameraAiError> {
        let idx = self.pending.iter().position(|s| s.id == suggestion_id).ok_or_else(|| CameraAiError::NotFound(suggestion_id.to_owned()))?;
        let mut suggestion = self.pending.remove(idx);
        if suggestion.status != ApprovalStatus::PendingReview {
            return Err(CameraAiError::NotPending(suggestion_id.to_owned()));
        }
        suggestion.status = match decision {
            ApprovalDecision::Approved => ApprovalStatus::Approved,
            ApprovalDecision::Rejected | ApprovalDecision::Expired | ApprovalDecision::Cancelled => ApprovalStatus::Rejected,
        };
        if decision == ApprovalDecision::Approved {
            if self.approved.iter().any(|s| s.camera_id == suggestion.camera_id && s.capability == suggestion.capability) {
                return Err(CameraAiError::ApprovedLocked);
            }
            self.approved.push(suggestion.clone());
        }
        let at = Utc.timestamp_millis_opt(utc_ms).single().map(|t| t.to_rfc3339()).unwrap_or_else(|| utc_ms.to_string());
        let seq = u64::try_from(self.log.len()).unwrap_or(u64::MAX).saturating_add(1);
        self.log.push(ApprovalLogEntry {
            seq,
            suggestion_id: suggestion.id.clone(),
            capability: suggestion.capability.clone(),
            decision: decision.name().to_owned(),
            actor: "human".into(),
            at_utc: at,
            preview: suggestion.preview.clone(),
            rationale: suggestion.rationale.clone(),
        });
        let mut fields = Map::new();
        fields.insert("suggestion_id".into(), json!(suggestion.id));
        fields.insert("capability".into(), json!(suggestion.capability));
        fields.insert("decision".into(), json!(decision.name()));
        fields.insert("actor".into(), json!("human"));
        let event = self.audit.next("camera.ai.approval", fields).map_err(|e| CameraAiError::Audit(e.to_string()))?;
        self.audit_events.push(event);
        Ok(suggestion)
    }

    pub fn pending(&self) -> &[Suggestion] {
        &self.pending
    }

    pub fn approved(&self) -> &[Suggestion] {
        &self.approved
    }

    pub fn log(&self) -> &[ApprovalLogEntry] {
        &self.log
    }

    pub fn audit_events(&self) -> &[Value] {
        &self.audit_events
    }

    pub fn suggestion(&self, id: &str) -> Option<&Suggestion> {
        self.pending.iter().chain(self.approved.iter()).find(|s| s.id == id)
    }
}

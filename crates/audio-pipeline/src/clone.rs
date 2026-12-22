//! M6 Voice Clone / Voice Conversion gate. No inference, no download, no watermark (R3.4, R4.7).

use cfa4_ai_jobs::AudioJobProvenance;
use cfa4_ai_models::{admit_p1_voice_model, p1_voice_model};
use cfa4_voice_consent::{VoiceConsentGate, VoiceConsentScope};
use chrono::{DateTime, Utc};

use crate::error::{PipelineError, Result};

/// Proof that a clone or conversion job may run: consent id + audit hash (AC-17, AC-25).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneConsentProof {
    pub consent_id: String,
    pub audit_hash: String,
    pub speaker_id: String,
    pub scope: VoiceConsentScope,
}

/// Refuses Voice Clone / Voice Conversion unless the P1 licence is accepted (U1) and the
/// speaker has an active `human_only` consent. Does not run a model and never downloads.
pub fn admit_clone_or_conversion(
    gate: &VoiceConsentGate,
    speaker_id: &str,
    scope: VoiceConsentScope,
    now: DateTime<Utc>,
    model_id: &str,
    license_accepted: bool,
) -> Result<CloneConsentProof> {
    if !scope.requires_consent() {
        return Err(PipelineError::Invalid("clone gate is only for voice_clone and voice_conversion"));
    }
    if p1_voice_model(model_id).is_some() {
        let meta = admit_p1_voice_model(model_id, license_accepted).map_err(|e| PipelineError::License(e.to_string()))?;
        if !meta.capabilities.contains(&scope.token()) && !(scope == VoiceConsentScope::VoiceConversion && meta.requires_voice_consent) {
            return Err(PipelineError::Invalid("P1 model does not offer this clone scope"));
        }
    }
    let rec = gate.verify_active_consent(speaker_id, scope, now).map_err(|e| PipelineError::Consent(e.to_string()))?;
    gate.verify_chain().map_err(|e| PipelineError::Consent(e.to_string()))?;
    Ok(CloneConsentProof { consent_id: rec.consent_id, audit_hash: gate.audit_tip(), speaker_id: rec.speaker_id, scope })
}

/// Writes `consent_id` and `audit_hash` onto an existing provenance row (AC-17).
pub fn attach_consent_provenance(prov: &mut AudioJobProvenance, proof: &CloneConsentProof) -> Result<()> {
    if proof.consent_id.is_empty() {
        return Err(PipelineError::Provenance("consent_id is empty".into()));
    }
    if proof.audit_hash.len() != 64 {
        return Err(PipelineError::Provenance("audit_hash is not SHA-256 hex".into()));
    }
    prov.consent_id = Some(proof.consent_id.clone());
    prov.audit_hash = Some(proof.audit_hash.clone());
    prov.validate().map_err(|e| PipelineError::Provenance(e.to_string()))
}

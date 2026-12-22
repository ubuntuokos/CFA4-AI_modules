//! One voice-consent ledger row.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{ConsentError, Result};
use crate::origin::ExecutionOrigin;

/// Longest accepted identifier or display name.
pub const MAX_TEXT: usize = 256;

/// What the speaker authorised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceConsentScope {
    VoiceClone,
    VoiceConversion,
    VoiceDesign,
}

impl VoiceConsentScope {
    /// Stable token stored in the ledger and the audit payload.
    pub fn token(self) -> &'static str {
        match self {
            Self::VoiceClone => "voice_clone",
            Self::VoiceConversion => "voice_conversion",
            Self::VoiceDesign => "voice_design",
        }
    }

    /// Clone and conversion always need an active `human_only` consent (AC-25).
    pub fn requires_consent(self) -> bool {
        matches!(self, Self::VoiceClone | Self::VoiceConversion)
    }
}

/// One recorded consent. Calendar times are `chrono` (R5.10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceConsentRecord {
    pub consent_id: String,
    pub speaker_id: String,
    pub speaker_display_name: String,
    pub scope: VoiceConsentScope,
    /// SHA-256 of the user-supplied consent document or voice sample.
    pub evidence_sha256: String,
    pub granted_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub origin: ExecutionOrigin,
}

impl VoiceConsentRecord {
    /// Checks identifiers, the evidence hash and the time order.
    pub fn validate(&self) -> Result<()> {
        check_text("consent_id", &self.consent_id)?;
        check_text("speaker_id", &self.speaker_id)?;
        check_text("speaker_display_name", &self.speaker_display_name)?;
        check_sha256(&self.evidence_sha256)?;
        if let Some(exp) = self.expires_at
            && exp <= self.granted_at
        {
            return Err(ConsentError::Invalid { field: "expires_at", reason: "must be after granted_at" });
        }
        if let Some(rev) = self.revoked_at
            && rev < self.granted_at
        {
            return Err(ConsentError::Invalid { field: "revoked_at", reason: "must not precede granted_at" });
        }
        Ok(())
    }

    /// Whether this row is active at `now` for `scope`.
    pub fn is_active_at(&self, scope: VoiceConsentScope, now: DateTime<Utc>) -> Result<()> {
        if self.scope != scope {
            return Err(ConsentError::ScopeMismatch(scope.token()));
        }
        if self.revoked_at.is_some() {
            return Err(ConsentError::Revoked(self.consent_id.clone()));
        }
        if let Some(exp) = self.expires_at
            && now >= exp
        {
            return Err(ConsentError::Expired(self.consent_id.clone()));
        }
        if now < self.granted_at {
            return Err(ConsentError::Invalid { field: "now", reason: "before granted_at" });
        }
        Ok(())
    }
}

pub(crate) fn check_text(field: &'static str, value: &str) -> Result<()> {
    let t = value.trim();
    if t.is_empty() || t.len() > MAX_TEXT || t.chars().any(char::is_control) {
        return Err(ConsentError::Invalid { field, reason: "empty, too long or with control characters" });
    }
    Ok(())
}

pub(crate) fn check_sha256(hex: &str) -> Result<()> {
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        Ok(())
    } else {
        Err(ConsentError::Invalid { field: "evidence_sha256", reason: "need 64 lowercase hex characters" })
    }
}

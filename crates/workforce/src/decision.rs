//! Explainable routing `DecisionRecord` (plan §7.4). Secret-free and serializable.

use serde::{Deserialize, Serialize};

use crate::digest::digest_of;
use crate::error::WorkforceError;
use crate::limits::MAX_EVENT_BYTES;
use crate::scan::scan_json;

/// Kind string of a routing decision record.
pub const DECISION_KIND: &str = "cfa4.workforce.decision/v1";

/// Default routing mode. `AUTO` is opt-in only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoutingMode {
    Recommend,
    Auto,
}

/// Hard-filter stages of the 11-step pipeline. Soft ranking is step 11.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardFilterStage {
    DomainMatch,
    CapabilityMatch,
    AntiCapabilityFilter,
    AuthorityFilter,
    PlatformLicenceFilter,
    SecurityFilter,
    ResourceAdmission,
    ModelEligibility,
    EvidenceConformance,
    RuntimeHealth,
    SoftRanking,
}

impl HardFilterStage {
    /// 1-based pipeline index.
    pub fn step(self) -> u8 {
        match self {
            Self::DomainMatch => 1,
            Self::CapabilityMatch => 2,
            Self::AntiCapabilityFilter => 3,
            Self::AuthorityFilter => 4,
            Self::PlatformLicenceFilter => 5,
            Self::SecurityFilter => 6,
            Self::ResourceAdmission => 7,
            Self::ModelEligibility => 8,
            Self::EvidenceConformance => 9,
            Self::RuntimeHealth => 10,
            Self::SoftRanking => 11,
        }
    }

    /// Stable name.
    pub fn name(self) -> &'static str {
        match self {
            Self::DomainMatch => "DomainMatch",
            Self::CapabilityMatch => "CapabilityMatch",
            Self::AntiCapabilityFilter => "AntiCapabilityFilter",
            Self::AuthorityFilter => "AuthorityFilter",
            Self::PlatformLicenceFilter => "PlatformLicenceFilter",
            Self::SecurityFilter => "SecurityFilter",
            Self::ResourceAdmission => "ResourceAdmission",
            Self::ModelEligibility => "ModelEligibility",
            Self::EvidenceConformance => "EvidenceConformance",
            Self::RuntimeHealth => "RuntimeHealth",
            Self::SoftRanking => "SoftRanking",
        }
    }

    /// Filters that `user_override` can never skip.
    pub fn is_override_forbidden(self) -> bool {
        matches!(self, Self::AntiCapabilityFilter | Self::AuthorityFilter | Self::PlatformLicenceFilter | Self::SecurityFilter | Self::EvidenceConformance)
    }
}

/// Why a candidate was excluded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExclusionRecord {
    pub candidate_id: String,
    pub stage: HardFilterStage,
    pub reason_code: String,
    pub explanation: String,
}

/// Eligible candidate after the ten hard filters, with a deterministic score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankedAlternative {
    pub candidate_id: String,
    pub provider_id: String,
    #[serde(default)]
    pub model_ref: Option<String>,
    pub score: u64,
    pub rank: u32,
}

/// Structured fallback trace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FallbackTrace {
    pub from_candidate_id: String,
    pub to_candidate_id: String,
    pub reason: String,
}

/// Recorded user override attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserOverrideRecord {
    pub requested_candidate_id: String,
    pub actor: String,
    pub reason: String,
    pub accepted: bool,
    #[serde(default)]
    pub rejection_reason: Option<String>,
}

/// Incoming override request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserOverrideRequest {
    pub requested_candidate_id: String,
    pub actor: String,
    pub reason: String,
}

/// Audited rule that may authorize `AUTO` mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoPolicyRule {
    pub rule_id: String,
    pub policy_version: String,
    pub audited: bool,
    pub explicit_opt_in: bool,
}

/// One specialist proposal used for conflict detection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecialistProposal {
    pub specialist_id: String,
    pub candidate_id: String,
    pub summary: String,
}

/// Documented difference between conflicting specialist proposals.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalDifference {
    pub specialist_id: String,
    pub candidate_id: String,
    pub summary: String,
}

/// Selected provider / model reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedRef {
    pub candidate_id: String,
    pub provider_id: String,
    #[serde(default)]
    pub model_ref: Option<String>,
}

/// Explicit routing outcome (plan §7.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingOutcome {
    Selected { selected: SelectedRef },
    Blocked { reason_code: String, explanation: String },
    WaitForResourceAdmission { reason: String },
    UserDecisionRequired { reason: String, proposed: Option<SelectedRef> },
    HumanApprovalRequired { reason: String, proposed: Option<SelectedRef> },
    Escalation { differences: Vec<ProposalDifference> },
}

impl RoutingOutcome {
    /// Stable outcome name.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Selected { .. } => "selected",
            Self::Blocked { .. } => "blocked",
            Self::WaitForResourceAdmission { .. } => "wait_for_resource_admission",
            Self::UserDecisionRequired { .. } => "user_decision_required",
            Self::HumanApprovalRequired { .. } => "human_approval_required",
            Self::Escalation { .. } => "escalation",
        }
    }
}

/// Structured, secret-free routing decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRecord {
    pub kind: String,
    pub decision_id: String,
    pub decision_digest: String,
    pub routing_mode: RoutingMode,
    pub policy_version: String,
    pub workplan_id: String,
    pub workplan_version: u32,
    pub subtask_id: String,
    pub outcome: RoutingOutcome,
    #[serde(default)]
    pub selected: Option<SelectedRef>,
    pub excluded_candidates: Vec<ExclusionRecord>,
    pub ranked_alternatives: Vec<RankedAlternative>,
    #[serde(default)]
    pub fallback_used: Option<FallbackTrace>,
    #[serde(default)]
    pub user_override: Option<UserOverrideRecord>,
    #[serde(default)]
    pub auto_refused: bool,
    /// Skill basis of a skill-dependent decision (FINAL 1.3, SK-O4). Left out when no skill was requested,
    /// so earlier records keep their digest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_basis: Vec<SkillBasis>,
}

/// One skill the decision took into account: its `input_sha256`, `report_id` and projected state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillBasis {
    pub input_sha256: String,
    pub report_id: Option<String>,
    pub state: Option<crate::snapshot::SkillState>,
}

impl DecisionRecord {
    /// Fills `decision_digest` / `decision_id` and refuses secrets or media blobs.
    pub fn seal(mut self) -> Result<Self, WorkforceError> {
        self.kind = DECISION_KIND.to_owned();
        self.decision_id.clear();
        self.decision_digest.clear();
        let digest = digest_of(&self)?;
        self.decision_digest = digest.clone();
        self.decision_id = format!("dec-{digest}");
        self.validate_secret_free()?;
        Ok(self)
    }

    /// Recomputes the digest fail-closed.
    pub fn verify_digest(&self) -> Result<(), WorkforceError> {
        let mut copy = self.clone();
        copy.decision_id.clear();
        copy.decision_digest.clear();
        let computed = digest_of(&copy)?;
        crate::digest::verify_digest("decision_digest", &self.decision_digest, &computed)?;
        if self.decision_id != format!("dec-{}", self.decision_digest) {
            return Err(WorkforceError::DigestMismatch("decision_id"));
        }
        Ok(())
    }

    fn validate_secret_free(&self) -> Result<(), WorkforceError> {
        let value = serde_json::to_value(self).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        let bytes = serde_json::to_vec(&value).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        scan_json(&value, bytes.len(), MAX_EVENT_BYTES.saturating_mul(4))?;
        Ok(())
    }
}

//! Authority snapshots consumed by the Competency Router.
//!
//! `cfa4-workforce` does not call `cfa4-tasks`, `cfa4-ai-model-registry` or
//! `cfa4-route`. Callers pass already-decided snapshots; missing or uncertain
//! fields fail closed.

use serde::{Deserialize, Serialize};

use crate::workplan::OutputContract;

/// CFA4 platform target required by R5.1.
pub const PLATFORM_TARGET: &str = "x86_64-unknown-linux-gnu";

/// Skill intake state. `QUARANTINED` and `REJECTED` skills cannot execute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkillState {
    Accepted,
    Quarantined,
    Rejected,
    NotApplicable,
}

/// Read-only `skill.state` projection of one skill, handed over by the caller (FINAL 1.3, SK-O5).
/// The router never reads the skill registry itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillProjection {
    pub input_sha256: String,
    #[serde(default)]
    pub report_id: Option<String>,
    pub state: SkillState,
}

/// Platform, licence and local-first snapshot. `None` means uncertainty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformSnapshot {
    pub target: String,
    #[serde(default)]
    pub gpu_vendor_neutral: Option<bool>,
    #[serde(default)]
    pub local_only: Option<bool>,
    /// Code and dependency licence verdict (R3). `None` is uncertainty and
    /// excludes the candidate. The licence of a *model* never goes here: it
    /// never blocks, it only needs the user's one-time acceptance (R4.7).
    #[serde(default)]
    pub licence_ok: Option<bool>,
    #[serde(default)]
    pub licence_id: Option<String>,
    /// The model (weights, training data) licence still needs the user's
    /// one-time acceptance, or is unknown. Informational only: it never
    /// excludes a candidate (R4.7; the acceptance runs through J11
    /// `NeedsAcceptance`, `human_only`).
    #[serde(default)]
    pub model_licence_needs_acceptance: Option<bool>,
}

/// Sandbox and access snapshot. `None` means uncertainty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecuritySnapshot {
    #[serde(default)]
    pub sandbox_available: Option<bool>,
    #[serde(default)]
    pub access_granted: Option<bool>,
    pub sandbox_profile: String,
    pub access_level: String,
}

/// `cfa4-tasks` admission snapshot. `Wait` is not a hard reject.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionDecision {
    Accept,
    Wait { reason: String },
    Reject { reason: String },
    Uncertain,
}

/// Model Manager / `cfa4-ai-model-registry` eligibility snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelEligibility {
    NotRequired,
    Eligible {
        model_ref: String,
    },
    /// The model may stay among suggestions, but it is not executable until the
    /// one-time `human_only` licence acceptance (FINAL 1.3 §7.1/8, decisions 11 and 22).
    NeedsAcceptance {
        model_ref: String,
    },
    Ineligible {
        reason: String,
    },
    Uncertain,
}

/// Runtime availability snapshot. `None` means uncertainty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeSnapshot {
    #[serde(default)]
    pub available: Option<bool>,
    #[serde(default)]
    pub compatible: Option<bool>,
}

/// Integer soft-ranking inputs. Higher performance/success is better; lower
/// latency/load is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoftMetrics {
    pub latency_ms: u64,
    pub performance_milli: u32,
    pub success_rate_milli: u32,
    pub load_milli: u32,
}

/// Quality dimensions. A drop in any field is a quality downgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityProfile {
    pub precision_milli: u32,
    pub resolution: u32,
    pub quality_milli: u32,
    pub model_tier: u32,
}

impl QualityProfile {
    /// True when `self` is strictly below `floor` on any dimension.
    pub fn is_downgrade_from(self, floor: Self) -> bool {
        self.precision_milli < floor.precision_milli
            || self.resolution < floor.resolution
            || self.quality_milli < floor.quality_milli
            || self.model_tier < floor.model_tier
    }
}

/// Compute path of a candidate. Media-engine CPU headroom is never an automatic
/// AI fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputePath {
    Native,
    Gpu,
    CpuAi,
    CpuAiFromMediaHeadroom,
}

/// One routable workforce candidate plus the authority snapshots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingCandidate {
    pub candidate_id: String,
    pub manifest: crate::registry::WorkforceRoleManifest,
    pub output_contract: OutputContract,
    pub platform: PlatformSnapshot,
    pub security: SecuritySnapshot,
    pub admission: AdmissionDecision,
    pub model: ModelEligibility,
    pub skill_state: SkillState,
    pub runtime: RuntimeSnapshot,
    pub metrics: SoftMetrics,
    pub quality: QualityProfile,
    pub compute_path: ComputePath,
}

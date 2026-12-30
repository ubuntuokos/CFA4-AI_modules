//! Deterministic Competency Router (plan §7). WorkPlan-level domain / role /
//! provider resolution only: no `ModelRouter`, no `AgentExecutor`, no LLM.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::capability::canonical_capability_id;
use crate::decision::{
    AutoPolicyRule, DECISION_KIND, DecisionRecord, ExclusionRecord, FallbackTrace, HardFilterStage, ProposalDifference, RankedAlternative, RoutingMode,
    RoutingOutcome, SelectedRef, SkillBasis, SpecialistProposal, UserOverrideRecord, UserOverrideRequest,
};
use crate::error::WorkforceError;
use crate::limits::{MAX_ID_CHARS, MAX_LIST};
use crate::registry::{EvidenceState, FORBIDDEN_AUTHORITIES, Health, WorkforceRoleManifest};
use crate::scan::{is_id, reject_injection};
use crate::snapshot::{AdmissionDecision, ComputePath, ModelEligibility, PLATFORM_TARGET, QualityProfile, RoutingCandidate, SkillState};
use crate::workplan::{ApprovalNeed, FrozenWorkPlan, OutputContract, Subtask};

/// Versioned routing policy. Weights are static; live self-modification is forbidden.
pub const POLICY_VERSION: &str = "cfa4.competency-router.policy/v1";

/// Soft-ranking weights (sum 100). Latency and load are inverted.
pub const WEIGHT_LATENCY: u32 = 25;
pub const WEIGHT_PERFORMANCE: u32 = 30;
pub const WEIGHT_SUCCESS: u32 = 30;
pub const WEIGHT_LOAD: u32 = 15;

const LATENCY_REF_MS: u64 = 1_000;
const SCORE_SCALE: u64 = 1_000;

/// Static, versioned ranking policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingPolicy {
    pub policy_version: String,
    pub weight_latency: u32,
    pub weight_performance: u32,
    pub weight_success: u32,
    pub weight_load: u32,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            policy_version: POLICY_VERSION.to_owned(),
            weight_latency: WEIGHT_LATENCY,
            weight_performance: WEIGHT_PERFORMANCE,
            weight_success: WEIGHT_SUCCESS,
            weight_load: WEIGHT_LOAD,
        }
    }
}

impl RoutingPolicy {
    /// Refuses a mutated or unversioned policy.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        if self.policy_version != POLICY_VERSION {
            return Err(WorkforceError::Version(self.policy_version.clone()));
        }
        let sum = self.weight_latency.saturating_add(self.weight_performance).saturating_add(self.weight_success).saturating_add(self.weight_load);
        if sum != 100
            || self.weight_latency != WEIGHT_LATENCY
            || self.weight_performance != WEIGHT_PERFORMANCE
            || self.weight_success != WEIGHT_SUCCESS
            || self.weight_load != WEIGHT_LOAD
        {
            return Err(WorkforceError::Routing("policy_weights"));
        }
        Ok(())
    }
}

/// One routing call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingRequest {
    pub workplan_id: String,
    pub workplan_version: u32,
    pub subtask_id: String,
    pub domain: String,
    pub required_capabilities: Vec<String>,
    /// Languages the task needs (the user's and every mixed-in language, N8). Empty = language-independent task.
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub task_tags: Vec<String>,
    #[serde(default)]
    pub requested_authorities: Vec<String>,
    pub output_contract: OutputContract,
    #[serde(default)]
    pub model_backed: bool,
    pub required_sandbox: String,
    pub required_access: String,
    pub quality_floor: QualityProfile,
    #[serde(default = "default_recommend")]
    pub routing_mode: RoutingMode,
    #[serde(default)]
    pub auto_policy: Option<AutoPolicyRule>,
    #[serde(default)]
    pub user_override: Option<UserOverrideRequest>,
    #[serde(default)]
    pub specialist_proposals: Vec<SpecialistProposal>,
    #[serde(default = "default_approval_none")]
    pub approval: ApprovalNeed,
    #[serde(default)]
    pub human_only: bool,
    #[serde(default)]
    pub quality_downgrade_accepted: bool,
    #[serde(default)]
    pub primary_candidate_id: Option<String>,
    /// Full `input_sha256` ids of the agent skills the task needs. Empty means no skill is needed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_skills: Vec<String>,
    /// Caller-supplied read-only `skill.state` projection. A skill without a matching entry excludes the candidate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_projection: Vec<crate::snapshot::SkillProjection>,
}

/// Reason code of a language exclusion; a block caused only by it becomes the language-not-covered card.
pub const LANGUAGE_REASON: &str = "WF_ROUTE_LANGUAGE";

fn default_recommend() -> RoutingMode {
    RoutingMode::Recommend
}

fn default_approval_none() -> ApprovalNeed {
    ApprovalNeed::None
}

impl RoutingRequest {
    /// Builds a request from a frozen WorkPlan subtask.
    pub fn from_subtask(plan: &FrozenWorkPlan, subtask: &Subtask) -> Result<Self, WorkforceError> {
        let mut required_capabilities = Vec::new();
        if let Some(cap) = &subtask.capability {
            required_capabilities.push(cap.clone());
        }
        Ok(Self {
            workplan_id: plan.plan().workplan_id.clone(),
            workplan_version: plan.plan().workplan_version,
            subtask_id: subtask.id.clone(),
            domain: subtask.domain.clone(),
            required_capabilities,
            languages: Vec::new(),
            task_tags: Vec::new(),
            requested_authorities: Vec::new(),
            output_contract: subtask.outputs.clone(),
            model_backed: false,
            required_sandbox: "agent-host".to_owned(),
            required_access: "local".to_owned(),
            quality_floor: QualityProfile { precision_milli: 0, resolution: 0, quality_milli: 0, model_tier: 0 },
            routing_mode: RoutingMode::Recommend,
            auto_policy: None,
            user_override: None,
            specialist_proposals: Vec::new(),
            approval: subtask.approval,
            human_only: subtask.human_only,
            quality_downgrade_accepted: false,
            primary_candidate_id: subtask.provider_id.clone(),
            required_skills: Vec::new(),
            skill_projection: Vec::new(),
        })
    }

    fn validate(&self) -> Result<(), WorkforceError> {
        check_id("workplan_id", &self.workplan_id)?;
        check_id("subtask_id", &self.subtask_id)?;
        check_id("domain", &self.domain)?;
        if self.workplan_version == 0 {
            return Err(WorkforceError::Field("workplan_version"));
        }
        check_list("required_capabilities", &self.required_capabilities, false)?;
        check_list("languages", &self.languages, false)?;
        for language in &self.languages {
            if !crate::language::is_supported_language(language) {
                return Err(WorkforceError::Field("languages"));
            }
        }
        check_list("task_tags", &self.task_tags, false)?;
        check_list("requested_authorities", &self.requested_authorities, false)?;
        check_id("outputs.kind", &self.output_contract.kind)?;
        if let Some(schema) = &self.output_contract.schema_id {
            check_id("schema_id", schema)?;
        }
        check_id("required_sandbox", &self.required_sandbox)?;
        check_id("required_access", &self.required_access)?;
        if let Some(primary) = &self.primary_candidate_id {
            check_id("primary_candidate_id", primary)?;
        }
        if self.required_skills.len() > MAX_LIST || self.skill_projection.len() > MAX_LIST {
            return Err(WorkforceError::Limit("required_skills"));
        }
        if self.required_skills.iter().any(|skill| !crate::registry::is_full_sha256(skill)) {
            return Err(WorkforceError::Field("required_skills"));
        }
        for entry in &self.skill_projection {
            if !crate::registry::is_full_sha256(&entry.input_sha256) {
                return Err(WorkforceError::Field("skill_projection"));
            }
            if let Some(report) = &entry.report_id {
                check_id("skill_projection.report_id", report)?;
            }
        }
        if let Some(over) = &self.user_override {
            check_id("user_override.requested_candidate_id", &over.requested_candidate_id)?;
            check_id("user_override.actor", &over.actor)?;
            reject_injection("user_override.reason", &over.reason)?;
        }
        if self.specialist_proposals.len() > MAX_LIST {
            return Err(WorkforceError::Limit("specialist_proposals"));
        }
        for proposal in &self.specialist_proposals {
            check_id("specialist_id", &proposal.specialist_id)?;
            check_id("proposal.candidate_id", &proposal.candidate_id)?;
            reject_injection("proposal.summary", &proposal.summary)?;
        }
        if let Some(rule) = &self.auto_policy {
            check_id("auto_policy.rule_id", &rule.rule_id)?;
            if rule.policy_version.is_empty() {
                return Err(WorkforceError::Field("auto_policy.policy_version"));
            }
            reject_injection("auto_policy.policy_version", &rule.policy_version)?;
        }
        Ok(())
    }
}

/// WorkPlan-level competency resolver.
#[derive(Clone, Debug, Default)]
pub struct CompetencyRouter {
    policy: RoutingPolicy,
}

impl CompetencyRouter {
    /// Router with the static F2 policy.
    pub fn new() -> Self {
        Self { policy: RoutingPolicy::default() }
    }

    /// Router with an explicit policy. Unknown versions and mutated weights fail.
    pub fn with_policy(policy: RoutingPolicy) -> Result<Self, WorkforceError> {
        policy.validate()?;
        Ok(Self { policy })
    }

    /// Active policy version.
    pub fn policy_version(&self) -> &str {
        &self.policy.policy_version
    }

    /// Runs the 11-step pipeline and returns a sealed [`DecisionRecord`].
    pub fn route(&self, request: &RoutingRequest, candidates: &[RoutingCandidate]) -> Result<DecisionRecord, WorkforceError> {
        self.policy.validate()?;
        request.validate()?;
        if candidates.len() > MAX_LIST {
            return Err(WorkforceError::Limit("candidates"));
        }

        let (mode, auto_refused) = resolve_mode(request, &self.policy)?;
        let mut ordered = candidates.to_vec();
        ordered.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));
        let mut seen = HashSet::new();
        for candidate in &ordered {
            check_id("candidate_id", &candidate.candidate_id)?;
            candidate.manifest.validate()?;
            if !seen.insert(candidate.candidate_id.clone()) {
                return Err(WorkforceError::DuplicateId(candidate.candidate_id.clone()));
            }
        }

        let fallback_ids = declared_fallback_ids(request, &ordered);
        let mut excluded = Vec::new();
        let mut waiting = Vec::new();
        let mut eligible_primary = Vec::new();
        let mut eligible_fallback = Vec::new();
        let mut suggestion_only = Vec::new();

        for candidate in &ordered {
            if !in_selection_pool(request, candidate, &fallback_ids) {
                excluded.push(exclusion(
                    candidate,
                    HardFilterStage::SoftRanking,
                    "WF_ROUTE_FALLBACK_UNDECLARED",
                    "candidate is outside the primary and predeclared fallback set",
                ));
                continue;
            }
            let is_fallback_only = fallback_ids.contains(&candidate.candidate_id) && !is_primary(request, candidate, &fallback_ids);
            match evaluate_hard_filters(request, candidate) {
                HardResult::Pass => {
                    if request.model_backed && matches!(candidate.model, ModelEligibility::NeedsAcceptance { .. }) {
                        suggestion_only.push(candidate);
                    } else if is_fallback_only {
                        eligible_fallback.push(candidate);
                    } else {
                        eligible_primary.push(candidate);
                    }
                }
                HardResult::Wait { reason } => {
                    waiting.push((candidate, reason));
                    excluded.push(exclusion(candidate, HardFilterStage::ResourceAdmission, "WF_ROUTE_WAIT", "cfa4-tasks admission returned Wait"));
                }
                HardResult::Exclude(record) => excluded.push(record),
            }
        }

        excluded.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));

        let mut ranked = rank_candidates(&self.policy, &eligible_primary);
        let mut fallback_used = None;
        let mut selected = ranked.first().and_then(|row| selected_from_rank(row, &ordered));

        if selected.is_none()
            && let Some((fallback, from_id)) = pick_fallback(request, &ordered, &eligible_fallback, &fallback_ids, &mut excluded)?
        {
            if fallback.compute_path == ComputePath::CpuAiFromMediaHeadroom {
                excluded.push(exclusion(
                    fallback,
                    HardFilterStage::SoftRanking,
                    "WF_ROUTE_CPU_AI_FALLBACK",
                    "media-engine CPU headroom is not an automatic AI fallback",
                ));
            } else if fallback.quality.is_downgrade_from(request.quality_floor) && !request.quality_downgrade_accepted {
                let proposed = selected_ref(fallback);
                return seal_record(
                    request,
                    mode,
                    auto_refused,
                    &self.policy,
                    RoutingOutcome::UserDecisionRequired {
                        reason: "fallback would reduce precision, resolution, quality or model tier".to_owned(),
                        proposed: Some(proposed.clone()),
                    },
                    Some(proposed),
                    excluded,
                    rank_candidates(&self.policy, &eligible_fallback),
                    None,
                    override_record(request, false, Some("quality downgrade requires an explicit user decision".to_owned())),
                );
            } else {
                fallback_used = Some(FallbackTrace {
                    from_candidate_id: from_id,
                    to_candidate_id: fallback.candidate_id.clone(),
                    reason: "predeclared fallback with identical output contract and verified evidence".to_owned(),
                });
                ranked = rank_candidates(&self.policy, &eligible_fallback);
                selected = Some(selected_ref(fallback));
            }
        }

        if let Some(conflict) = conflicting_proposals(&request.specialist_proposals) {
            return seal_record(
                request,
                mode,
                auto_refused,
                &self.policy,
                RoutingOutcome::Escalation { differences: conflict },
                selected,
                excluded,
                ranked,
                fallback_used,
                None,
            );
        }

        let mut override_out = None;
        if let Some(over) = &request.user_override {
            match apply_override(request, over, &ordered, &excluded) {
                Ok(chosen) => {
                    selected = Some(selected_ref(chosen));
                    override_out = Some(UserOverrideRecord {
                        requested_candidate_id: over.requested_candidate_id.clone(),
                        actor: over.actor.clone(),
                        reason: over.reason.clone(),
                        accepted: true,
                        rejection_reason: None,
                    });
                }
                Err(reason) => {
                    override_out = Some(UserOverrideRecord {
                        requested_candidate_id: over.requested_candidate_id.clone(),
                        actor: over.actor.clone(),
                        reason: over.reason.clone(),
                        accepted: false,
                        rejection_reason: Some(reason.clone()),
                    });
                    return seal_record(
                        request,
                        mode,
                        auto_refused,
                        &self.policy,
                        RoutingOutcome::Blocked { reason_code: "WF_OVERRIDE_REJECTED".to_owned(), explanation: reason },
                        selected,
                        excluded,
                        ranked,
                        fallback_used,
                        override_out,
                    );
                }
            }
        }

        if selected.is_none() && eligible_primary.is_empty() && eligible_fallback.is_empty() && !suggestion_only.is_empty() {
            let ranked_suggestions = rank_candidates(&self.policy, &suggestion_only);
            let proposed = ranked_suggestions.first().and_then(|row| selected_from_rank(row, &ordered));
            return seal_record(
                request,
                mode,
                auto_refused,
                &self.policy,
                RoutingOutcome::HumanApprovalRequired {
                    reason: "model licence needs the user's one-time human_only acceptance before execution".to_owned(),
                    proposed: proposed.clone(),
                },
                proposed,
                excluded,
                ranked_suggestions,
                fallback_used,
                override_out,
            );
        }

        if selected.is_none() {
            if !waiting.is_empty() && eligible_primary.is_empty() && eligible_fallback.is_empty() {
                let reason = waiting.first().map(|(_, reason)| reason.clone()).unwrap_or_else(|| "resource admission wait".to_owned());
                return seal_record(
                    request,
                    mode,
                    auto_refused,
                    &self.policy,
                    RoutingOutcome::WaitForResourceAdmission { reason },
                    None,
                    excluded,
                    ranked,
                    fallback_used,
                    override_out,
                );
            }
            let language_only = !excluded.is_empty() && excluded.iter().all(|item| item.reason_code == LANGUAGE_REASON);
            let explanation = if excluded.is_empty() {
                "no candidate was supplied".to_owned()
            } else if language_only {
                "no candidate covers the required language; the host shows a language-not-covered card and never switches language silently".to_owned()
            } else {
                "no candidate passed every hard filter and no valid predeclared fallback remained".to_owned()
            };
            return seal_record(
                request,
                mode,
                auto_refused,
                &self.policy,
                RoutingOutcome::Blocked { reason_code: if language_only { LANGUAGE_REASON } else { "WF_ROUTE_BLOCKED" }.to_owned(), explanation },
                None,
                excluded,
                ranked,
                fallback_used,
                override_out,
            );
        }

        let chosen = selected.clone();
        if let Some(chosen_ref) = &chosen
            && let Some(candidate) = find_candidate(&ordered, &chosen_ref.candidate_id)
        {
            if candidate.quality.is_downgrade_from(request.quality_floor) && !request.quality_downgrade_accepted {
                return seal_record(
                    request,
                    mode,
                    auto_refused,
                    &self.policy,
                    RoutingOutcome::UserDecisionRequired {
                        reason: "selected candidate is below the requested quality floor".to_owned(),
                        proposed: Some(chosen_ref.clone()),
                    },
                    chosen,
                    excluded,
                    ranked,
                    fallback_used,
                    override_out,
                );
            }
            if candidate.compute_path == ComputePath::CpuAiFromMediaHeadroom {
                return seal_record(
                    request,
                    mode,
                    auto_refused,
                    &self.policy,
                    RoutingOutcome::Blocked {
                        reason_code: "WF_ROUTE_CPU_AI_FALLBACK".to_owned(),
                        explanation: "media-engine CPU headroom is not an automatic AI fallback".to_owned(),
                    },
                    None,
                    excluded,
                    ranked,
                    fallback_used,
                    override_out,
                );
            }
        }

        if request.human_only || matches!(request.approval, ApprovalNeed::Required) {
            return seal_record(
                request,
                mode,
                auto_refused,
                &self.policy,
                RoutingOutcome::HumanApprovalRequired { reason: "approval-required or human_only operation (R5.12)".to_owned(), proposed: chosen.clone() },
                chosen,
                excluded,
                ranked,
                fallback_used,
                override_out,
            );
        }

        let Some(chosen_ref) = chosen else {
            return Err(WorkforceError::Routing("selected"));
        };
        seal_record(
            request,
            mode,
            auto_refused,
            &self.policy,
            RoutingOutcome::Selected { selected: chosen_ref.clone() },
            Some(chosen_ref),
            excluded,
            ranked,
            fallback_used,
            override_out,
        )
    }
}

enum HardResult {
    Pass,
    Wait { reason: String },
    Exclude(ExclusionRecord),
}

fn resolve_mode(request: &RoutingRequest, policy: &RoutingPolicy) -> Result<(RoutingMode, bool), WorkforceError> {
    match request.routing_mode {
        RoutingMode::Recommend => Ok((RoutingMode::Recommend, false)),
        RoutingMode::Auto => {
            let authorized =
                request.auto_policy.as_ref().is_some_and(|rule| rule.audited && rule.explicit_opt_in && rule.policy_version == policy.policy_version);
            if authorized { Ok((RoutingMode::Auto, false)) } else { Ok((RoutingMode::Recommend, true)) }
        }
    }
}

fn declared_fallback_ids(request: &RoutingRequest, candidates: &[RoutingCandidate]) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if let Some(primary) = &request.primary_candidate_id {
        if let Some(candidate) = find_candidate(candidates, primary) {
            ids.extend(candidate.manifest.fallbacks.iter().cloned());
        }
        return ids;
    }
    for candidate in candidates {
        ids.extend(candidate.manifest.fallbacks.iter().cloned());
    }
    ids
}

fn is_primary(request: &RoutingRequest, candidate: &RoutingCandidate, fallback_ids: &BTreeSet<String>) -> bool {
    if let Some(primary) = &request.primary_candidate_id {
        return candidate.candidate_id == *primary;
    }
    !fallback_ids.contains(&candidate.candidate_id)
}

fn in_selection_pool(request: &RoutingRequest, candidate: &RoutingCandidate, fallback_ids: &BTreeSet<String>) -> bool {
    if request.primary_candidate_id.is_some() { is_primary(request, candidate, fallback_ids) || fallback_ids.contains(&candidate.candidate_id) } else { true }
}

fn evaluate_hard_filters(request: &RoutingRequest, candidate: &RoutingCandidate) -> HardResult {
    if !candidate.manifest.domains.iter().any(|domain| domain == &request.domain) {
        return HardResult::Exclude(exclusion(
            candidate,
            HardFilterStage::DomainMatch,
            "WF_ROUTE_DOMAIN",
            "task domain is not in the candidate declared domains",
        ));
    }
    let mut required_canonical = Vec::new();
    for cap in &request.required_capabilities {
        let Some(canonical) = canonical_capability_id(cap) else {
            return HardResult::Exclude(exclusion(
                candidate,
                HardFilterStage::CapabilityMatch,
                "WF_ROUTE_CAPABILITY",
                "a required capability name is not mapped to a canonical capability.id",
            ));
        };
        required_canonical.push(canonical);
    }
    let candidate_canonical: Vec<String> = candidate.manifest.capabilities.iter().filter_map(|item| canonical_capability_id(item)).collect();
    for cap in &required_canonical {
        if !candidate_canonical.iter().any(|item| item == cap) {
            return HardResult::Exclude(exclusion(candidate, HardFilterStage::CapabilityMatch, "WF_ROUTE_CAPABILITY", "a required capability is missing"));
        }
    }
    if !candidate.manifest.languages.is_empty() {
        for language in &request.languages {
            if !candidate.manifest.languages.iter().any(|item| item == language) {
                return HardResult::Exclude(exclusion(
                    candidate,
                    HardFilterStage::CapabilityMatch,
                    LANGUAGE_REASON,
                    "a required language is not declared by the candidate (no silent fallback to another language)",
                ));
            }
        }
    }
    for anti in &candidate.manifest.anti_capabilities {
        let anti_canonical = canonical_capability_id(anti);
        let required_hit = request.required_capabilities.iter().any(|cap| cap == anti)
            || anti_canonical.as_ref().is_some_and(|anti_id| required_canonical.iter().any(|cap| cap == anti_id));
        if required_hit || anti == &request.domain || request.task_tags.iter().any(|tag| tag == anti) {
            return HardResult::Exclude(exclusion(
                candidate,
                HardFilterStage::AntiCapabilityFilter,
                "WF_ROUTE_ANTI_CAPABILITY",
                "candidate anti-capability matches the task and cannot be overridden",
            ));
        }
    }
    if let Some(reason) = authority_failure(request, &candidate.manifest) {
        return HardResult::Exclude(exclusion(candidate, HardFilterStage::AuthorityFilter, "WF_ROUTE_AUTHORITY", &reason));
    }
    if let Some(reason) = platform_failure(candidate) {
        return HardResult::Exclude(exclusion(candidate, HardFilterStage::PlatformLicenceFilter, "WF_ROUTE_PLATFORM", &reason));
    }
    if let Some(reason) = security_failure(request, candidate) {
        return HardResult::Exclude(exclusion(candidate, HardFilterStage::SecurityFilter, "WF_ROUTE_SECURITY", &reason));
    }
    match &candidate.admission {
        AdmissionDecision::Accept => {}
        AdmissionDecision::Wait { reason } => return HardResult::Wait { reason: reason.clone() },
        AdmissionDecision::Reject { reason } => {
            return HardResult::Exclude(exclusion(candidate, HardFilterStage::ResourceAdmission, "WF_ROUTE_ADMISSION_REJECT", reason));
        }
        AdmissionDecision::Uncertain => {
            return HardResult::Exclude(exclusion(
                candidate,
                HardFilterStage::ResourceAdmission,
                "WF_ROUTE_ADMISSION_UNCERTAIN",
                "resource admission is uncertain (fail-closed)",
            ));
        }
    }
    if request.model_backed {
        match &candidate.model {
            ModelEligibility::Eligible { .. } | ModelEligibility::NeedsAcceptance { .. } => {}
            ModelEligibility::NotRequired => {
                return HardResult::Exclude(exclusion(
                    candidate,
                    HardFilterStage::ModelEligibility,
                    "WF_ROUTE_MODEL",
                    "model-backed work requires an eligible model snapshot",
                ));
            }
            ModelEligibility::Ineligible { reason } => {
                return HardResult::Exclude(exclusion(candidate, HardFilterStage::ModelEligibility, "WF_ROUTE_MODEL", reason));
            }
            ModelEligibility::Uncertain => {
                return HardResult::Exclude(exclusion(
                    candidate,
                    HardFilterStage::ModelEligibility,
                    "WF_ROUTE_MODEL_UNCERTAIN",
                    "model eligibility is uncertain (fail-closed)",
                ));
            }
        }
    }
    if let Some(reason) = evidence_failure(request, candidate) {
        return HardResult::Exclude(exclusion(candidate, HardFilterStage::EvidenceConformance, "WF_ROUTE_EVIDENCE", &reason));
    }
    if let Some(reason) = runtime_failure(candidate) {
        return HardResult::Exclude(exclusion(candidate, HardFilterStage::RuntimeHealth, "WF_ROUTE_HEALTH", &reason));
    }
    HardResult::Pass
}

fn authority_failure(request: &RoutingRequest, manifest: &WorkforceRoleManifest) -> Option<String> {
    for authority in &manifest.authority_scope {
        if FORBIDDEN_AUTHORITIES.contains(&authority.as_str()) {
            return Some(format!("candidate claims forbidden authority {authority}"));
        }
        if manifest.forbidden_authority.iter().any(|item| item == authority) {
            return Some(format!("authority {authority} is listed as forbidden"));
        }
    }
    for requested in &request.requested_authorities {
        if FORBIDDEN_AUTHORITIES.contains(&requested.as_str()) {
            return Some(format!("task requested forbidden authority {requested}"));
        }
        if manifest.forbidden_authority.iter().any(|item| item == requested) {
            return Some(format!("requested authority {requested} is forbidden for this candidate"));
        }
        if !manifest.authority_scope.iter().any(|item| item == requested) {
            return Some(format!("requested authority {requested} is outside the candidate scope"));
        }
    }
    None
}

fn platform_failure(candidate: &RoutingCandidate) -> Option<String> {
    if candidate.platform.target != PLATFORM_TARGET {
        return Some("platform target is not Ubuntu 26.04 Linux x86_64 (R5.1)".to_owned());
    }
    match candidate.platform.local_only {
        Some(true) if candidate.manifest.local_only => {}
        Some(false) => return Some("local-first policy failed".to_owned()),
        _ => return Some("local-first status is uncertain (fail-closed)".to_owned()),
    }
    // Only the code and dependency licence excludes (R3). The model licence is
    // never a filter: `model_licence_needs_acceptance` is not read here (R4.7).
    match candidate.platform.licence_ok {
        Some(true) => {}
        Some(false) => return Some("code/dependency licence snapshot rejected the candidate".to_owned()),
        None => return Some("code/dependency licence status is uncertain (fail-closed)".to_owned()),
    }
    if candidate.manifest.resource_profile.gpu || candidate.compute_path == ComputePath::Gpu {
        match candidate.platform.gpu_vendor_neutral {
            Some(true) => {}
            Some(false) => return Some("GPU path is vendor-locked (R5.3)".to_owned()),
            None => return Some("GPU vendor neutrality is uncertain (fail-closed)".to_owned()),
        }
    }
    None
}

fn security_failure(request: &RoutingRequest, candidate: &RoutingCandidate) -> Option<String> {
    if candidate.security.sandbox_profile != request.required_sandbox || candidate.manifest.sandbox_profile != request.required_sandbox {
        return Some("required sandbox profile is not available".to_owned());
    }
    if candidate.security.access_level != request.required_access {
        return Some("required access level is not available".to_owned());
    }
    match candidate.security.sandbox_available {
        Some(true) => {}
        Some(false) => return Some("required sandbox is unavailable".to_owned()),
        None => return Some("sandbox availability is uncertain (fail-closed)".to_owned()),
    }
    match candidate.security.access_granted {
        Some(true) => {}
        Some(false) => return Some("required access is not granted".to_owned()),
        None => return Some("access level is uncertain (fail-closed)".to_owned()),
    }
    None
}

fn evidence_failure(request: &RoutingRequest, candidate: &RoutingCandidate) -> Option<String> {
    match candidate.skill_state {
        SkillState::Quarantined => return Some("QUARANTINED skill cannot execute".to_owned()),
        SkillState::Rejected => return Some("REJECTED skill cannot execute".to_owned()),
        SkillState::Accepted | SkillState::NotApplicable => {}
    }
    if let Some(reason) = skill_failure(request, candidate) {
        return Some(reason);
    }
    match candidate.manifest.evidence_state {
        EvidenceState::Verified => None,
        EvidenceState::Pending => Some("evidence is PENDING".to_owned()),
        EvidenceState::Blocked => Some("evidence is BLOCKED".to_owned()),
        EvidenceState::Failed => Some("evidence is FAILED".to_owned()),
    }
}

/// FINAL 1.3 AC-29: a requested skill needs an allow-listed role plus a matching `ACCEPTED`
/// projection with a `report_id`. Anything missing, wrong or different excludes (fail-closed).
fn skill_failure(request: &RoutingRequest, candidate: &RoutingCandidate) -> Option<String> {
    for wanted in &request.required_skills {
        if !candidate.manifest.skills.iter().any(|skill| &skill.input_sha256 == wanted) {
            return Some(format!("requested skill {wanted} is not on the role's allow-list"));
        }
        let Some(entry) = request.skill_projection.iter().find(|entry| &entry.input_sha256 == wanted) else {
            return Some(format!("skill {wanted} has no skill.state projection (fail-closed)"));
        };
        if entry.state != SkillState::Accepted {
            return Some(format!("skill {wanted} is not ACCEPTED"));
        }
        if entry.report_id.as_deref().is_none_or(str::is_empty) {
            return Some(format!("skill {wanted} has no report_id (fail-closed)"));
        }
    }
    None
}

fn runtime_failure(candidate: &RoutingCandidate) -> Option<String> {
    match candidate.manifest.health {
        Health::Unavailable => return Some("candidate health is unavailable".to_owned()),
        Health::Unknown => return Some("candidate health is unknown (fail-closed)".to_owned()),
        Health::Healthy | Health::Degraded => {}
    }
    match candidate.runtime.available {
        Some(true) => {}
        Some(false) => return Some("candidate is not available at runtime".to_owned()),
        None => return Some("runtime availability is uncertain (fail-closed)".to_owned()),
    }
    match candidate.runtime.compatible {
        Some(true) => None,
        Some(false) => Some("candidate is not compatible at runtime".to_owned()),
        None => Some("runtime compatibility is uncertain (fail-closed)".to_owned()),
    }
}

fn rank_candidates(policy: &RoutingPolicy, eligible: &[&RoutingCandidate]) -> Vec<RankedAlternative> {
    let mut scored: Vec<(&RoutingCandidate, u64)> = eligible.iter().map(|candidate| (*candidate, score_of(policy, candidate))).collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.candidate_id.cmp(&b.0.candidate_id)));
    scored
        .into_iter()
        .enumerate()
        .map(|(index, (candidate, score))| RankedAlternative {
            candidate_id: candidate.candidate_id.clone(),
            provider_id: candidate.manifest.provider_id.clone(),
            model_ref: model_ref(candidate),
            score,
            rank: u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX),
        })
        .collect()
}

fn score_of(policy: &RoutingPolicy, candidate: &RoutingCandidate) -> u64 {
    let latency = latency_score(candidate.metrics.latency_ms);
    let performance = u64::from(candidate.metrics.performance_milli.min(1_000));
    let success = u64::from(candidate.metrics.success_rate_milli.min(1_000));
    let load = u64::from(1_000u32.saturating_sub(candidate.metrics.load_milli.min(1_000)));
    u64::from(policy.weight_latency)
        .saturating_mul(latency)
        .saturating_add(u64::from(policy.weight_performance).saturating_mul(performance))
        .saturating_add(u64::from(policy.weight_success).saturating_mul(success))
        .saturating_add(u64::from(policy.weight_load).saturating_mul(load))
}

fn latency_score(latency_ms: u64) -> u64 {
    let denom = LATENCY_REF_MS.saturating_add(latency_ms);
    if denom == 0 {
        return SCORE_SCALE;
    }
    SCORE_SCALE.saturating_mul(LATENCY_REF_MS) / denom
}

fn pick_fallback<'a>(
    request: &RoutingRequest,
    ordered: &'a [RoutingCandidate],
    eligible_fallback: &[&'a RoutingCandidate],
    fallback_ids: &BTreeSet<String>,
    excluded: &mut Vec<ExclusionRecord>,
) -> Result<Option<(&'a RoutingCandidate, String)>, WorkforceError> {
    let from_id =
        request.primary_candidate_id.clone().or_else(|| ordered.first().map(|candidate| candidate.candidate_id.clone())).unwrap_or_else(|| "none".to_owned());
    let mut valid = Vec::new();
    for candidate in eligible_fallback {
        if !fallback_ids.contains(&candidate.candidate_id) {
            excluded.push(exclusion(candidate, HardFilterStage::SoftRanking, "WF_ROUTE_FALLBACK_UNDECLARED", "fallback is not predeclared on the manifest"));
            continue;
        }
        if candidate.output_contract != request.output_contract {
            excluded.push(exclusion(candidate, HardFilterStage::SoftRanking, "WF_ROUTE_FALLBACK_CONTRACT", "fallback output contract does not match"));
            continue;
        }
        if candidate.manifest.evidence_state != EvidenceState::Verified {
            excluded.push(exclusion(candidate, HardFilterStage::EvidenceConformance, "WF_ROUTE_EVIDENCE", "fallback lacks verified conformance evidence"));
            continue;
        }
        valid.push(*candidate);
    }
    valid.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));
    let ranked = rank_candidates(&RoutingPolicy::default(), &valid);
    if let Some(best) = ranked.first()
        && let Some(candidate) = find_candidate(ordered, &best.candidate_id)
    {
        return Ok(Some((candidate, from_id)));
    }
    Ok(None)
}

fn apply_override<'a>(
    request: &RoutingRequest,
    over: &UserOverrideRequest,
    ordered: &'a [RoutingCandidate],
    excluded: &[ExclusionRecord],
) -> Result<&'a RoutingCandidate, String> {
    let Some(candidate) = find_candidate(ordered, &over.requested_candidate_id) else {
        return Err("requested candidate is not in the routing set".to_owned());
    };
    if let Some(record) = excluded.iter().find(|item| item.candidate_id == over.requested_candidate_id) {
        if record.stage.is_override_forbidden()
            || record.reason_code == "WF_ROUTE_PLATFORM"
            || candidate.skill_state == SkillState::Quarantined
            || candidate.skill_state == SkillState::Rejected
        {
            return Err(format!("user_override refused: {} ({})", record.stage.name(), record.reason_code));
        }
        return Err(format!("user_override refused: candidate failed {} ({})", record.stage.name(), record.reason_code));
    }
    match evaluate_hard_filters(request, candidate) {
        HardResult::Pass if request.model_backed && matches!(candidate.model, ModelEligibility::NeedsAcceptance { .. }) => {
            Err("user_override refused: model licence needs human_only acceptance before execution".to_owned())
        }
        HardResult::Pass => Ok(candidate),
        HardResult::Wait { .. } => Err("user_override refused: candidate is waiting for resource admission".to_owned()),
        HardResult::Exclude(record) => Err(format!("user_override refused: {} ({})", record.stage.name(), record.reason_code)),
    }
}

fn conflicting_proposals(proposals: &[SpecialistProposal]) -> Option<Vec<ProposalDifference>> {
    if proposals.len() < 2 {
        return None;
    }
    let mut by_candidate: BTreeMap<&str, Vec<&SpecialistProposal>> = BTreeMap::new();
    for proposal in proposals {
        by_candidate.entry(proposal.candidate_id.as_str()).or_default().push(proposal);
    }
    if by_candidate.len() < 2 {
        return None;
    }
    let mut differences: Vec<ProposalDifference> = proposals
        .iter()
        .map(|proposal| ProposalDifference {
            specialist_id: proposal.specialist_id.clone(),
            candidate_id: proposal.candidate_id.clone(),
            summary: proposal.summary.clone(),
        })
        .collect();
    differences.sort_by(|a, b| a.specialist_id.cmp(&b.specialist_id).then_with(|| a.candidate_id.cmp(&b.candidate_id)));
    Some(differences)
}

fn selected_from_rank(rank: &RankedAlternative, ordered: &[RoutingCandidate]) -> Option<SelectedRef> {
    find_candidate(ordered, &rank.candidate_id).map(selected_ref)
}

fn selected_ref(candidate: &RoutingCandidate) -> SelectedRef {
    SelectedRef { candidate_id: candidate.candidate_id.clone(), provider_id: candidate.manifest.provider_id.clone(), model_ref: model_ref(candidate) }
}

fn model_ref(candidate: &RoutingCandidate) -> Option<String> {
    match &candidate.model {
        ModelEligibility::Eligible { model_ref } | ModelEligibility::NeedsAcceptance { model_ref } => Some(model_ref.clone()),
        _ => None,
    }
}

fn find_candidate<'a>(ordered: &'a [RoutingCandidate], id: &str) -> Option<&'a RoutingCandidate> {
    ordered.iter().find(|candidate| candidate.candidate_id == id)
}

fn exclusion(candidate: &RoutingCandidate, stage: HardFilterStage, reason_code: &str, explanation: &str) -> ExclusionRecord {
    ExclusionRecord { candidate_id: candidate.candidate_id.clone(), stage, reason_code: reason_code.to_owned(), explanation: explanation.to_owned() }
}

fn override_record(request: &RoutingRequest, accepted: bool, rejection_reason: Option<String>) -> Option<UserOverrideRecord> {
    request.user_override.as_ref().map(|over| UserOverrideRecord {
        requested_candidate_id: over.requested_candidate_id.clone(),
        actor: over.actor.clone(),
        reason: over.reason.clone(),
        accepted,
        rejection_reason,
    })
}

#[allow(clippy::too_many_arguments)]
fn seal_record(
    request: &RoutingRequest,
    mode: RoutingMode,
    auto_refused: bool,
    policy: &RoutingPolicy,
    outcome: RoutingOutcome,
    selected: Option<SelectedRef>,
    mut excluded: Vec<ExclusionRecord>,
    ranked: Vec<RankedAlternative>,
    fallback_used: Option<FallbackTrace>,
    user_override: Option<UserOverrideRecord>,
) -> Result<DecisionRecord, WorkforceError> {
    let skill_basis: Vec<SkillBasis> = request
        .required_skills
        .iter()
        .map(|wanted| {
            let entry = request.skill_projection.iter().find(|entry| &entry.input_sha256 == wanted);
            SkillBasis { input_sha256: wanted.clone(), report_id: entry.and_then(|e| e.report_id.clone()), state: entry.map(|e| e.state) }
        })
        .collect();
    if matches!(outcome, RoutingOutcome::Selected { .. }) && skill_basis.iter().any(|basis| basis.report_id.as_deref().is_none_or(str::is_empty)) {
        return Err(WorkforceError::Routing("skill_without_report"));
    }
    excluded.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id).then_with(|| a.reason_code.cmp(&b.reason_code)));
    DecisionRecord {
        kind: DECISION_KIND.to_owned(),
        decision_id: String::new(),
        decision_digest: String::new(),
        routing_mode: mode,
        policy_version: policy.policy_version.clone(),
        workplan_id: request.workplan_id.clone(),
        workplan_version: request.workplan_version,
        subtask_id: request.subtask_id.clone(),
        outcome,
        selected,
        excluded_candidates: excluded,
        ranked_alternatives: ranked,
        fallback_used,
        user_override,
        auto_refused,
        skill_basis,
    }
    .seal()
}

fn check_list(field: &'static str, items: &[String], required: bool) -> Result<(), WorkforceError> {
    if required && items.is_empty() {
        return Err(WorkforceError::Field(field));
    }
    if items.len() > MAX_LIST {
        return Err(WorkforceError::Limit(field));
    }
    for item in items {
        check_id(field, item)?;
    }
    Ok(())
}

fn check_id(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if !is_id(value) || value.len() > MAX_ID_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}

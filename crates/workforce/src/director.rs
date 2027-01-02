//! Orchestration Director core (plan F3a): intent intake, deterministic
//! decomposition, CompetencyRouter step binding, and port-driven dispatch.
//!
//! LLM-free. No model selection, resource reservation, media-backend choice,
//! database write, shell spawn, ToolHost bypass or `human_only` self-approval.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::decision::{DecisionRecord, RoutingMode, RoutingOutcome};
use crate::digest::{digest_of, sha256_hex};
use crate::error::WorkforceError;
use crate::event::{EVENT_SCHEMA_ID, EVENT_VERSION, WorkforceEventEnvelope};
use crate::human::{ActorKind, FailurePolicy, HumanDecision, HumanDecisionKind, satisfy_human_gate};
use crate::limits::{MAX_ID_CHARS, MAX_LIST, MAX_TEXT_CHARS};
use crate::ports::{
    DelegatedAiJobRequest, DelegatedTaskRequest, DelegationAck, DelegationStatus, DirectorPorts, HumanApprovalPort, HumanGateRequest, MAX_HANDOFF_DEPTH,
};
use crate::registry::{FORBIDDEN_AUTHORITIES, WorkforceRegistry};
use crate::router::{CompetencyRouter, POLICY_VERSION, RoutingRequest};
use crate::scan::{is_id, is_sha256_hex, reject_injection, scan_json};
use crate::snapshot::{QualityProfile, RoutingCandidate};
use crate::state::{SubtaskState, WaitReason, WorkPlanInstance, WorkPlanState};
use crate::validation::{Executor, ValidationReport, ValidationVerdict};
use crate::workplan::{
    ApprovalNeed, FrozenWorkPlan, NodeType, OutputContract, ResourceNeed, Subtask, WORKPLAN_KIND, WorkPlan, WorkPlanLimits, WorkPlanPolicy, WorkPlanRequest,
};

/// Domain id of the Creative Workflow Engine (direct creative delegation).
pub const DOMAIN_CREATIVE: &str = "creative-ai-workflow";
/// Direct creative target; never an intermediate Media Production Director.
pub const TARGET_CREATIVE_ENGINE: &str = "creative-workflow-engine";
/// Manual editing target; the Director is not required.
pub const TARGET_ENGINE_MANUAL: &str = "cfa4-engine";

const TEMPLATE_SINGLE: &str = "cfa4.director.template.single-domain.v1";
const TEMPLATE_CREATIVE: &str = "cfa4.director.template.creative-direct.v1";
const TEMPLATE_CROSS: &str = "cfa4.director.template.cross-domain.v1";
const GRAPH_VERSION: &str = "g1";

/// Known workforce domains the Director may name. Unknown domains fail closed.
pub const KNOWN_DOMAINS: &[&str] =
    &["creative-ai-workflow", "media-intelligence", "audio", "editorial", "delivery", "live-studio", "manual-edit", "vfx-3d", "localization"];

/// How the Director classified an intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationClass {
    /// Traditional editing; Director is not required (AC-19 / §3.0).
    ManualBypass,
    /// One non-creative domain delegated straight to its authority.
    DirectCommand { domain: String, target: String },
    /// Purely creative intent delegated to [`TARGET_CREATIVE_ENGINE`].
    SingleDomain { domain: String, target: String },
    /// Multi-domain immutable WorkPlan DAG.
    CrossDomainWorkPlan,
}

/// Structured, secret-free user goal plus workspace context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorIntent {
    pub goal: String,
    pub project_id: String,
    pub project_revision: String,
    pub workspace_id: String,
    pub parent_task_id: String,
    pub correlation_id: String,
    #[serde(default)]
    pub requested_domains: Vec<String>,
    #[serde(default)]
    pub requested_capabilities: Vec<String>,
    /// Languages the task needs. Empty = language-independent task. Copied onto every routing request.
    #[serde(default)]
    pub languages: Vec<String>,
    /// True when the steps need model eligibility (FINAL 1.3 §7.1 step 8).
    #[serde(default)]
    pub model_backed: bool,
    #[serde(default = "default_recommend")]
    pub routing_mode: RoutingMode,
    #[serde(default = "default_policy")]
    pub policy_version: String,
    pub occurred_at: String,
    #[serde(default)]
    pub manual_editing: bool,
    #[serde(default)]
    pub handoff_depth: u32,
    #[serde(default)]
    pub nested_agent_spawn: bool,
    #[serde(default)]
    pub requested_authorities: Vec<String>,
    #[serde(default = "default_quality_floor")]
    pub quality_floor: QualityProfile,
    #[serde(default)]
    pub quality_downgrade_accepted: bool,
}

fn default_recommend() -> RoutingMode {
    RoutingMode::Recommend
}

fn default_policy() -> String {
    POLICY_VERSION.to_owned()
}

fn default_quality_floor() -> QualityProfile {
    QualityProfile { precision_milli: 0, resolution: 0, quality_milli: 0, model_tier: 0 }
}

/// Optional per-candidate authority overlay. Missing overlay keeps registry snapshots.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorSnapshots {
    #[serde(default)]
    pub admission: BTreeMap<String, crate::snapshot::AdmissionDecision>,
    #[serde(default)]
    pub quality: BTreeMap<String, QualityProfile>,
}

/// One executable step plus its explainable routing record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepBinding {
    pub subtask_id: String,
    pub decision: DecisionRecord,
}

/// Explicit blocker surfaced by planning; never silently dropped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorBlocker {
    pub subtask_id: String,
    pub outcome: String,
    pub reason: String,
}

/// Immutable plan plus every step `DecisionRecord`.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectorPlanBundle {
    pub classification: DelegationClass,
    pub frozen: Option<FrozenWorkPlan>,
    pub bindings: Vec<StepBinding>,
    pub blockers: Vec<DirectorBlocker>,
    pub graph_digest: Option<String>,
    pub capability_digest: Option<String>,
    pub policy_digest: Option<String>,
}

/// Run of one frozen plan. Serializable; [`crate::run::RunStateDocument`] is its persisted form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorRunState {
    pub instance: WorkPlanInstance,
    pub graph_digest: String,
    pub subtasks: BTreeMap<String, SubtaskState>,
    pub dispatched_keys: BTreeSet<String>,
    pub evidence_refs: Vec<String>,
    pub events: Vec<WorkforceEventEnvelope>,
    pub last_causation_id: String,
    /// Action steps whose required approval a person has given.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub approved: BTreeSet<String>,
    /// Assessed validation reports, by the step that produced them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub validations: BTreeMap<String, ValidationOutcome>,
    /// Steps skipped because a condition chose the other branch; they do not fail the run.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub branch_skipped: BTreeSet<String>,
}

/// What the Director keeps of an assessed report; the report itself is step output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationOutcome {
    pub verdict: ValidationVerdict,
    pub report_sha256: String,
    pub output_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<String>,
}

impl DirectorRunState {
    /// Forgets what is known about a step that has to run again.
    pub fn forget_step(&mut self, step_id: &str) {
        self.validations.remove(step_id);
        self.branch_skipped.remove(step_id);
    }
}

/// Result of dispatching currently ready steps.
#[derive(Clone, Debug, PartialEq)]
pub struct DispatchReport {
    pub state: DirectorRunState,
    pub acks: Vec<DelegationAck>,
    pub skipped_idempotent: Vec<String>,
    pub blockers: Vec<DirectorBlocker>,
}

/// Completion event consumed by [`OrchestrationDirector::handle_completion`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletionEvent {
    pub event_id: String,
    pub correlation_id: String,
    pub causation_id: String,
    pub workplan_id: String,
    pub subtask_id: String,
    pub graph_digest: String,
    pub succeeded: bool,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
}

/// Resume after a completion event.
#[derive(Clone, Debug, PartialEq)]
pub enum ResumeOutcome {
    DuplicateIgnored { state: DirectorRunState },
    Resumed { state: DirectorRunState, next_ready: Vec<String> },
    Completed { state: DirectorRunState },
    Failed { state: DirectorRunState },
    RequiresReconciliation { state: DirectorRunState },
}

/// Human-readable structured summary (§3.1 #8–9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorSummary {
    pub workplan_id: String,
    pub state: String,
    pub classification: String,
    pub completed_steps: Vec<String>,
    pub waiting_steps: Vec<String>,
    pub blockers: Vec<DirectorBlocker>,
    pub evidence_refs: Vec<String>,
    pub text: String,
}

/// CFA4-owned Orchestration Director. Alias: [`DirectorRuntime`].
#[derive(Clone, Debug, Default)]
pub struct OrchestrationDirector {
    router: CompetencyRouter,
}

/// Runtime name used by the F3a task statement.
pub type DirectorRuntime = OrchestrationDirector;

impl DirectorIntent {
    /// Validates ids, secrets, injection, policy, handoff depth and forbidden scopes.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        check_text("goal", &self.goal)?;
        check_id("project_id", &self.project_id)?;
        check_id("project_revision", &self.project_revision)?;
        check_id("workspace_id", &self.workspace_id)?;
        check_id("parent_task_id", &self.parent_task_id)?;
        check_id("correlation_id", &self.correlation_id)?;
        chrono::DateTime::parse_from_rfc3339(&self.occurred_at).map_err(|_| WorkforceError::Field("occurred_at"))?;
        if self.policy_version != POLICY_VERSION {
            return Err(WorkforceError::Version(self.policy_version.clone()));
        }
        if self.requested_domains.len() > MAX_LIST || self.requested_capabilities.len() > MAX_LIST {
            return Err(WorkforceError::Limit("intent.lists"));
        }
        for domain in &self.requested_domains {
            check_id("requested_domain", domain)?;
        }
        for cap in &self.requested_capabilities {
            check_id("requested_capability", cap)?;
        }
        if self.languages.len() > MAX_LIST {
            return Err(WorkforceError::Limit("languages"));
        }
        for language in &self.languages {
            check_id("language", language)?;
            if !crate::language::is_supported_language(language) {
                return Err(WorkforceError::Field("languages"));
            }
        }
        for authority in &self.requested_authorities {
            check_id("requested_authority", authority)?;
            if FORBIDDEN_AUTHORITIES.contains(&authority.as_str()) || is_forbidden_scope(authority) {
                return Err(WorkforceError::ForbiddenScope(authority.clone()));
            }
        }
        if self.nested_agent_spawn || self.handoff_depth > MAX_HANDOFF_DEPTH {
            return Err(WorkforceError::HandoffDepth(self.handoff_depth.max(u32::from(self.nested_agent_spawn).saturating_add(MAX_HANDOFF_DEPTH))));
        }
        let value = serde_json::to_value(self).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        let bytes = serde_json::to_vec(&value).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        scan_json(&value, bytes.len(), crate::limits::MAX_WORKPLAN_BYTES)?;
        Ok(())
    }
}

impl OrchestrationDirector {
    /// Director with the static F2 routing policy.
    pub fn new() -> Self {
        Self { router: CompetencyRouter::new() }
    }

    /// Manual editing never requires the Director.
    pub fn requires_director(intent: &DirectorIntent) -> bool {
        !intent.manual_editing && !intent.requested_domains.iter().any(|d| d == "manual-edit")
    }

    /// Deterministic, LLM-free plan. Invalid intents fail closed.
    pub fn plan(&self, intent: &DirectorIntent, registry: &WorkforceRegistry, snapshots: &DirectorSnapshots) -> Result<DirectorPlanBundle, WorkforceError> {
        intent.validate()?;
        if !Self::requires_director(intent) {
            return Ok(DirectorPlanBundle {
                classification: DelegationClass::ManualBypass,
                frozen: None,
                bindings: Vec::new(),
                blockers: Vec::new(),
                graph_digest: None,
                capability_digest: None,
                policy_digest: None,
            });
        }
        let domains = resolve_domains(intent)?;
        let classification = classify(&domains);
        let mut workplan = decompose(intent, &domains, &classification)?;
        attach_agent_manifests(&mut workplan, registry);
        assign_idempotency_keys(&mut workplan, intent)?;
        workplan.adaptive = true;
        workplan.pin_digests()?;
        let frozen = FrozenWorkPlan::freeze(workplan)?;
        let candidates = assemble_candidates(registry, snapshots);
        let mut bindings = Vec::new();
        let mut blockers = Vec::new();
        for subtask in &frozen.plan().subtasks {
            if !matches!(subtask.node_type, NodeType::Action) {
                continue;
            }
            let mut request = RoutingRequest::from_subtask(&frozen, subtask)?;
            request.routing_mode = intent.routing_mode;
            request.quality_floor = intent.quality_floor;
            request.quality_downgrade_accepted = intent.quality_downgrade_accepted;
            request.languages = intent.languages.clone();
            request.model_backed = intent.model_backed;
            if let Some(role) = &subtask.role {
                request.task_tags.push(role.clone());
            }
            let pool: Vec<RoutingCandidate> = candidates.iter().filter(|c| c.manifest.domains.iter().any(|d| d == &subtask.domain)).cloned().collect();
            let decision = self.router.route(&request, &pool)?;
            decision.verify_digest()?;
            if !matches!(decision.outcome, RoutingOutcome::Selected { .. }) {
                blockers.push(DirectorBlocker {
                    subtask_id: subtask.id.clone(),
                    outcome: decision.outcome.name().to_owned(),
                    reason: outcome_reason(&decision.outcome),
                });
            }
            bindings.push(StepBinding { subtask_id: subtask.id.clone(), decision });
        }
        Ok(DirectorPlanBundle {
            classification,
            graph_digest: Some(frozen.graph_digest().to_owned()),
            capability_digest: Some(frozen.capability_digest().to_owned()),
            policy_digest: Some(frozen.policy_digest().to_owned()),
            frozen: Some(frozen),
            bindings,
            blockers,
        })
    }

    /// Starts a run from a planned bundle.
    pub fn start_run(&self, bundle: &DirectorPlanBundle, correlation_id: &str) -> Result<DirectorRunState, WorkforceError> {
        let frozen = bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        frozen.plan().verify_pinned_digests()?;
        let mut instance = WorkPlanInstance::new(frozen.plan().workplan_id.clone(), frozen.plan().workplan_version, correlation_id.to_owned())?;
        instance.transition(WorkPlanState::Validated)?;
        instance.transition(WorkPlanState::Ready)?;
        let mut subtasks = BTreeMap::new();
        for subtask in &frozen.plan().subtasks {
            subtasks.insert(subtask.id.clone(), SubtaskState::Pending);
        }
        Ok(DirectorRunState {
            instance,
            graph_digest: frozen.graph_digest().to_owned(),
            subtasks,
            dispatched_keys: BTreeSet::new(),
            evidence_refs: Vec::new(),
            events: Vec::new(),
            last_causation_id: correlation_id.to_owned(),
            approved: BTreeSet::new(),
            validations: BTreeMap::new(),
            branch_skipped: BTreeSet::new(),
        })
    }

    /// Delegates ready steps through the L2 ports and enters `WAITING`.
    pub fn dispatch_ready_steps(
        &self,
        mut run_state: DirectorRunState,
        plan_bundle: &DirectorPlanBundle,
        ports: &mut DirectorPorts<'_>,
    ) -> Result<DispatchReport, WorkforceError> {
        let frozen = plan_bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        frozen.plan().verify_pinned_digests()?;
        if frozen.graph_digest() != run_state.graph_digest {
            return Err(WorkforceError::GraphDigestMismatch);
        }
        if matches!(run_state.instance.state, WorkPlanState::Ready | WorkPlanState::Waiting { .. }) {
            run_state.instance.transition(WorkPlanState::Running)?;
        } else if !matches!(run_state.instance.state, WorkPlanState::Running) {
            return Err(WorkforceError::InvalidTransition);
        }

        let mut acks = Vec::new();
        let mut skipped = Vec::new();
        let mut blockers = plan_bundle.blockers.clone();
        let mut seen_this_dispatch = HashSet::new();
        loop {
            settle(frozen, &mut run_state);
            let ready: Vec<String> = ready_steps(frozen, &run_state).into_iter().filter(|id| seen_this_dispatch.insert(id.clone())).collect();
            if ready.is_empty() {
                break;
            }
            for step_id in ready {
                let subtask = find_subtask(frozen, &step_id)?;
                match subtask.node_type {
                    NodeType::Boundary => {
                        mark(&mut run_state, &step_id, SubtaskState::Succeeded)?;
                        continue;
                    }
                    NodeType::HumanGate => {
                        let gate = HumanGateRequest {
                            gate_id: format!("gate-{}", subtask.id),
                            workplan_id: frozen.plan().workplan_id.clone(),
                            step_id: subtask.id.clone(),
                            graph_digest: frozen.graph_digest().to_owned(),
                            correlation_id: run_state.instance.correlation_id.clone(),
                            policy_version: POLICY_VERSION.to_owned(),
                            requested_by: ActorKind::Agent,
                        };
                        ports.human.register_gate(&gate)?;
                        mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::Approval })?;
                        emit_event(&mut run_state, frozen, Some(&step_id), "workforce.human_gate.registered", json!({ "gate_id": gate.gate_id }))?;
                        continue;
                    }
                    NodeType::Condition => {
                        evaluate_condition(frozen, &mut run_state, subtask)?;
                        continue;
                    }
                    NodeType::WaitEvent | NodeType::Decision => {
                        mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::ExternalEvent })?;
                        continue;
                    }
                    NodeType::Action => {}
                    other => return Err(WorkforceError::NodePhase(other.name().to_owned())),
                }

                let binding = plan_bundle.bindings.iter().find(|b| b.subtask_id == step_id).ok_or(WorkforceError::Field("binding"))?;
                match &binding.decision.outcome {
                    RoutingOutcome::Selected { selected } => {
                        if (matches!(subtask.approval, ApprovalNeed::Required) || subtask.human_only) && !run_state.approved.contains(&step_id) {
                            let gate = HumanGateRequest {
                                gate_id: format!("gate-{}", subtask.id),
                                workplan_id: frozen.plan().workplan_id.clone(),
                                step_id: subtask.id.clone(),
                                graph_digest: frozen.graph_digest().to_owned(),
                                correlation_id: run_state.instance.correlation_id.clone(),
                                policy_version: POLICY_VERSION.to_owned(),
                                requested_by: ActorKind::Agent,
                            };
                            ports.human.register_gate(&gate)?;
                            mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::Approval })?;
                            continue;
                        }
                        let key = subtask.idempotency_key.clone().ok_or(WorkforceError::Idempotency)?;
                        if run_state.dispatched_keys.contains(&key) {
                            skipped.push(step_id.clone());
                            mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::ExternalEvent })?;
                            continue;
                        }
                        let payload_ref = format!("ref-{}", subtask.id);
                        let ack = if let Some(manifest) = &subtask.agent_manifest_id {
                            let request = DelegatedAiJobRequest {
                                workplan_id: frozen.plan().workplan_id.clone(),
                                step_id: subtask.id.clone(),
                                graph_digest: frozen.graph_digest().to_owned(),
                                idempotency_key: key.clone(),
                                correlation_id: run_state.instance.correlation_id.clone(),
                                causation_id: run_state.last_causation_id.clone(),
                                selected_candidate_id: selected.candidate_id.clone(),
                                decision_digest: binding.decision.decision_digest.clone(),
                                payload_ref,
                                agent_manifest_id: manifest.clone(),
                                handoff_depth: 1,
                                human_only: false,
                                capability: subtask.capability.clone().ok_or(WorkforceError::Field("capability"))?,
                                implementation: selected.provider_id.clone(),
                                job_class: None,
                                seed: None,
                                device: None,
                                language: None,
                            };
                            request.validate()?;
                            ports.ai_jobs.submit_ai_job(&request)?
                        } else {
                            let request = DelegatedTaskRequest {
                                workplan_id: frozen.plan().workplan_id.clone(),
                                step_id: subtask.id.clone(),
                                graph_digest: frozen.graph_digest().to_owned(),
                                idempotency_key: key.clone(),
                                correlation_id: run_state.instance.correlation_id.clone(),
                                causation_id: run_state.last_causation_id.clone(),
                                selected_candidate_id: selected.candidate_id.clone(),
                                decision_digest: binding.decision.decision_digest.clone(),
                                payload_ref,
                            };
                            request.validate()?;
                            ports.tasks.submit_task(&request)?
                        };
                        run_state.dispatched_keys.insert(key);
                        match ack.status {
                            DelegationStatus::Accepted => {
                                mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::ExternalEvent })?;
                            }
                            DelegationStatus::WaitingAdmission => {
                                mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::ResourceLease })?;
                            }
                            DelegationStatus::Rejected => {
                                mark(&mut run_state, &step_id, SubtaskState::Failed)?;
                                blockers.push(DirectorBlocker {
                                    subtask_id: step_id.clone(),
                                    outcome: "rejected".to_owned(),
                                    reason: ack.reason.clone().unwrap_or_else(|| "delegation rejected".to_owned()),
                                });
                            }
                        }
                        emit_event(
                            &mut run_state,
                            frozen,
                            Some(&step_id),
                            "workforce.step.delegated",
                            json!({
                                "candidate_id": selected.candidate_id,
                                "status": format!("{:?}", ack.status),
                                "decision_digest": binding.decision.decision_digest,
                            }),
                        )?;
                        acks.push(ack);
                    }
                    RoutingOutcome::WaitForResourceAdmission { reason } => {
                        mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::ResourceLease })?;
                        blockers.push(DirectorBlocker {
                            subtask_id: step_id.clone(),
                            outcome: "wait_for_resource_admission".to_owned(),
                            reason: reason.clone(),
                        });
                    }
                    RoutingOutcome::UserDecisionRequired { reason, .. } => {
                        mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::UserInput })?;
                        blockers.push(DirectorBlocker { subtask_id: step_id.clone(), outcome: "user_decision_required".to_owned(), reason: reason.clone() });
                    }
                    RoutingOutcome::HumanApprovalRequired { reason, .. } => {
                        let gate = HumanGateRequest {
                            gate_id: format!("gate-{}", subtask.id),
                            workplan_id: frozen.plan().workplan_id.clone(),
                            step_id: subtask.id.clone(),
                            graph_digest: frozen.graph_digest().to_owned(),
                            correlation_id: run_state.instance.correlation_id.clone(),
                            policy_version: POLICY_VERSION.to_owned(),
                            requested_by: ActorKind::Agent,
                        };
                        ports.human.register_gate(&gate)?;
                        mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::Approval })?;
                        blockers.push(DirectorBlocker { subtask_id: step_id.clone(), outcome: "human_approval_required".to_owned(), reason: reason.clone() });
                    }
                    RoutingOutcome::Blocked { reason_code, explanation } => {
                        blockers.push(DirectorBlocker {
                            subtask_id: step_id.clone(),
                            outcome: "blocked".to_owned(),
                            reason: format!("{reason_code}: {explanation}"),
                        });
                    }
                    RoutingOutcome::Escalation { .. } => {
                        mark(&mut run_state, &step_id, SubtaskState::Waiting { reason: WaitReason::UserInput })?;
                        blockers.push(DirectorBlocker {
                            subtask_id: step_id.clone(),
                            outcome: "escalation".to_owned(),
                            reason: "conflicting specialist proposals".to_owned(),
                        });
                    }
                }
            }
        }

        if !conclude(frozen, &mut run_state)? && matches!(run_state.instance.state, WorkPlanState::Running) {
            let reason = wait_reason(&run_state);
            run_state.instance.wait(reason)?;
        }

        Ok(DispatchReport { state: run_state, acks, skipped_idempotent: skipped, blockers })
    }

    /// Validates and applies a completion event fail-closed and idempotently.
    pub fn handle_completion(
        &self,
        mut run_state: DirectorRunState,
        plan_bundle: &DirectorPlanBundle,
        completion_event: &CompletionEvent,
    ) -> Result<ResumeOutcome, WorkforceError> {
        let frozen = plan_bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        frozen.plan().verify_pinned_digests()?;
        if !is_sha256_hex(&completion_event.graph_digest)
            || completion_event.graph_digest != frozen.graph_digest()
            || completion_event.graph_digest != run_state.graph_digest
        {
            return Err(WorkforceError::GraphDigestMismatch);
        }
        if completion_event.workplan_id != frozen.plan().workplan_id {
            return Err(WorkforceError::Correlation);
        }
        let applied = run_state.instance.apply_completion(
            &completion_event.event_id,
            &completion_event.correlation_id,
            &completion_event.causation_id,
            &completion_event.workplan_id,
            &completion_event.subtask_id,
        )?;
        if !applied {
            return Ok(ResumeOutcome::DuplicateIgnored { state: run_state });
        }
        find_subtask(frozen, &completion_event.subtask_id)?;
        for evidence in &completion_event.evidence_refs {
            check_text("evidence", evidence)?;
            run_state.evidence_refs.push(evidence.clone());
        }
        run_state.last_causation_id = completion_event.event_id.clone();
        if completion_event.timed_out {
            mark(&mut run_state, &completion_event.subtask_id, SubtaskState::Failed)?;
            run_state.instance.transition(WorkPlanState::RequiresReconciliation)?;
            emit_event(&mut run_state, frozen, Some(&completion_event.subtask_id), "workforce.step.timeout", json!({ "reconcile": true }))?;
            return Ok(ResumeOutcome::RequiresReconciliation { state: run_state });
        }
        if completion_event.succeeded {
            mark(&mut run_state, &completion_event.subtask_id, SubtaskState::Succeeded)?;
        } else {
            mark(&mut run_state, &completion_event.subtask_id, SubtaskState::Failed)?;
        }
        emit_event(&mut run_state, frozen, Some(&completion_event.subtask_id), "workforce.step.completed", json!({ "succeeded": completion_event.succeeded }))?;
        if conclude(frozen, &mut run_state)? {
            return Ok(if run_state.instance.state == WorkPlanState::Succeeded {
                ResumeOutcome::Completed { state: run_state }
            } else {
                ResumeOutcome::Failed { state: run_state }
            });
        }
        let next_ready = ready_steps(frozen, &run_state);
        Ok(ResumeOutcome::Resumed { state: run_state, next_ready })
    }

    /// Records the assessed validation report of a step. The report is checked against the
    /// results the run has actually received, so a report about another file is refused.
    /// `producer` is what produced the checked result.
    pub fn record_validation(
        &self,
        mut run_state: DirectorRunState,
        plan_bundle: &DirectorPlanBundle,
        step_id: &str,
        report: &[u8],
        producer: Option<&Executor>,
    ) -> Result<DirectorRunState, WorkforceError> {
        let frozen = plan_bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        find_subtask(frozen, step_id)?;
        let parsed = ValidationReport::parse_json(report)?;
        let reference = format!("sha256:{}", parsed.output.sha256);
        if !run_state.evidence_refs.contains(&reference) {
            return Err(WorkforceError::DigestMismatch("validation.output"));
        }
        let assessment = parsed.assess(producer);
        let outcome = ValidationOutcome {
            verdict: assessment.verdict,
            report_sha256: sha256_hex(report),
            output_sha256: parsed.output.sha256,
            unverified: assessment.unverified,
        };
        emit_event(
            &mut run_state,
            frozen,
            Some(step_id),
            "workforce.step.validated",
            json!({ "verdict": outcome.verdict, "report_sha256": outcome.report_sha256 }),
        )?;
        run_state.validations.insert(step_id.to_owned(), outcome);
        Ok(run_state)
    }

    /// Applies a person's decision to a step that waits for approval (R5.12: humans only).
    /// Dispatching what became ready is the caller's next call.
    pub fn apply_gate_decision(
        &self,
        mut run_state: DirectorRunState,
        plan_bundle: &DirectorPlanBundle,
        step_id: &str,
        decision: &HumanDecision,
    ) -> Result<DirectorRunState, WorkforceError> {
        let kind = satisfy_human_gate(decision)?;
        check_text("human_gate.decided_by", &decision.decided_by)?;
        let frozen = plan_bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        let subtask = find_subtask(frozen, step_id)?;
        if !matches!(run_state.subtasks.get(step_id), Some(SubtaskState::Waiting { reason: WaitReason::Approval })) {
            return Err(WorkforceError::InvalidTransition);
        }
        if matches!(run_state.instance.state, WorkPlanState::Waiting { .. }) {
            run_state.instance.transition(WorkPlanState::Running)?;
        } else if !matches!(run_state.instance.state, WorkPlanState::Running) {
            return Err(WorkforceError::InvalidTransition);
        }
        if kind != HumanDecisionKind::Approved {
            mark(&mut run_state, step_id, SubtaskState::Failed)?;
        } else if matches!(subtask.node_type, NodeType::HumanGate) {
            mark(&mut run_state, step_id, SubtaskState::Succeeded)?;
        } else {
            // approval cannot stand in for a provider the router did not select
            let selected = plan_bundle.bindings.iter().any(|b| b.subtask_id == step_id && matches!(b.decision.outcome, RoutingOutcome::Selected { .. }));
            if !selected {
                return Err(WorkforceError::Field("binding"));
            }
            run_state.approved.insert(step_id.to_owned());
            mark(&mut run_state, step_id, SubtaskState::Pending)?;
        }
        emit_event(
            &mut run_state,
            frozen,
            Some(step_id),
            "workforce.human_gate.resolved",
            json!({ "decision": kind, "decided_by": decision.decided_by, "decided_at": decision.decided_at, "policy_version": decision.policy_version }),
        )?;
        conclude(frozen, &mut run_state)?;
        Ok(run_state)
    }

    /// Resolves a registered human gate. Director/agent actors are rejected.
    pub fn resolve_human_gate(&self, ports: &mut dyn HumanApprovalPort, gate_id: &str, decision: &HumanDecision) -> Result<HumanDecisionKind, WorkforceError> {
        ports.resolve_gate(gate_id, decision)
    }

    /// Collects evidence, blockers and a structured human-readable summary.
    pub fn summarize(&self, run_state: &DirectorRunState, plan_bundle: &DirectorPlanBundle) -> DirectorSummary {
        let workplan_id = plan_bundle.frozen.as_ref().map(|f| f.plan().workplan_id.clone()).unwrap_or_else(|| "manual-bypass".to_owned());
        let mut completed = Vec::new();
        let mut waiting = Vec::new();
        for (id, state) in &run_state.subtasks {
            match state {
                SubtaskState::Succeeded => completed.push(id.clone()),
                SubtaskState::Waiting { .. } => waiting.push(id.clone()),
                _ => {}
            }
        }
        let classification = match &plan_bundle.classification {
            DelegationClass::ManualBypass => "manual_bypass",
            DelegationClass::DirectCommand { .. } => "direct_command",
            DelegationClass::SingleDomain { .. } => "single_domain",
            DelegationClass::CrossDomainWorkPlan => "cross_domain_work_plan",
        };
        let text = format!(
            "WorkPlan {workplan_id} is {:?}; {} step(s) completed, {} waiting, {} blocker(s).",
            run_state.instance.state,
            completed.len(),
            waiting.len(),
            plan_bundle.blockers.len()
        );
        DirectorSummary {
            workplan_id,
            state: format!("{:?}", run_state.instance.state),
            classification: classification.to_owned(),
            completed_steps: completed,
            waiting_steps: waiting,
            blockers: plan_bundle.blockers.clone(),
            evidence_refs: run_state.evidence_refs.clone(),
            text,
        }
    }
}

fn resolve_domains(intent: &DirectorIntent) -> Result<Vec<String>, WorkforceError> {
    let mut domains = BTreeSet::new();
    for raw in &intent.requested_domains {
        domains.insert(normalize_domain(raw)?);
    }
    for cap in &intent.requested_capabilities {
        domains.insert(domain_for_capability(cap)?);
    }
    if domains.is_empty() {
        return Err(WorkforceError::AmbiguousIntent("no domain or capability was requested".to_owned()));
    }
    if domains.contains("manual-edit") && domains.len() > 1 {
        return Err(WorkforceError::AmbiguousIntent("manual-edit cannot mix with other domains".to_owned()));
    }
    Ok(domains.into_iter().collect())
}

fn normalize_domain(raw: &str) -> Result<String, WorkforceError> {
    let mapped = match raw {
        "creative" | "creative-ai" | "creative-ai-workflow" => DOMAIN_CREATIVE,
        "mi" | "media-intelligence" => "media-intelligence",
        "audio" => "audio",
        "nle" | "editorial" => "editorial",
        "delivery" => "delivery",
        "live" | "live-studio" => "live-studio",
        "vfx" | "3d" | "vfx-3d" => "vfx-3d",
        "captions" | "localization" => "localization",
        "manual" | "manual-edit" => "manual-edit",
        other if KNOWN_DOMAINS.contains(&other) => other,
        other => return Err(WorkforceError::AmbiguousIntent(other.to_owned())),
    };
    Ok(mapped.to_owned())
}

fn domain_for_capability(cap: &str) -> Result<String, WorkforceError> {
    if cap.starts_with("creative.") {
        Ok(DOMAIN_CREATIVE.to_owned())
    } else if cap.starts_with("media.asset.") {
        Ok("media-intelligence".to_owned())
    } else if cap.starts_with("audio.") {
        Ok("audio".to_owned())
    } else if cap.starts_with("editorial.") {
        Ok("editorial".to_owned())
    } else if cap.starts_with("media.delivery") {
        Ok("delivery".to_owned())
    } else if cap.starts_with("vfx.") {
        Ok("vfx-3d".to_owned())
    } else if cap.starts_with("captions.") {
        Ok("localization".to_owned())
    } else if cap.starts_with("live.") {
        Ok("live-studio".to_owned())
    } else if cap.starts_with("engine.") || cap.starts_with("edit.") {
        Ok("manual-edit".to_owned())
    } else {
        Err(WorkforceError::AmbiguousIntent(cap.to_owned()))
    }
}

fn classify(domains: &[String]) -> DelegationClass {
    if domains.len() == 1 {
        let domain = domains.first().cloned().unwrap_or_default();
        if domain == DOMAIN_CREATIVE {
            return DelegationClass::SingleDomain { domain, target: TARGET_CREATIVE_ENGINE.to_owned() };
        }
        if domain == "manual-edit" {
            return DelegationClass::ManualBypass;
        }
        let target = domain.clone();
        return DelegationClass::DirectCommand { domain, target };
    }
    DelegationClass::CrossDomainWorkPlan
}

fn decompose(intent: &DirectorIntent, domains: &[String], classification: &DelegationClass) -> Result<WorkPlan, WorkforceError> {
    let workplan_id = workplan_id_for(intent)?;
    let mut subtasks = Vec::new();
    match classification {
        DelegationClass::ManualBypass => return Err(WorkforceError::Field("manual_bypass")),
        DelegationClass::SingleDomain { domain, .. } | DelegationClass::DirectCommand { domain, .. } => {
            subtasks.push(boundary_node("policy-boundary", domain)?);
            let cap = capability_for(intent, domain);
            let mut action = action_node("domain-step", domain, &cap, output_for(domain), vec!["policy-boundary".to_owned()])?;
            if domain == "delivery" {
                action.approval = ApprovalNeed::Required;
            }
            subtasks.push(action);
        }
        DelegationClass::CrossDomainWorkPlan => {
            subtasks.push(boundary_node("policy-boundary", "editorial")?);
            let mut previous = vec!["policy-boundary".to_owned()];
            if domains.iter().any(|d| d == "media-intelligence") {
                subtasks.push(action_node("ingest-analysis", "media-intelligence", "media.asset.analyze", "analysis.report", previous.clone())?);
                previous = vec!["ingest-analysis".to_owned()];
            }
            let mut join = previous.clone();
            if domains.iter().any(|d| d == DOMAIN_CREATIVE) {
                subtasks.push(action_node(
                    "creative-story-plan",
                    DOMAIN_CREATIVE,
                    "creative.workflow.story_and_storyboard",
                    "creative.plan",
                    previous.clone(),
                )?);
                join.push("creative-story-plan".to_owned());
            }
            if domains.iter().any(|d| d == "audio") {
                subtasks.push(action_node("audio-cleanup", "audio", "audio.cleanup", "audio.clean", previous.clone())?);
                join.push("audio-cleanup".to_owned());
            }
            if domains.iter().any(|d| d == "vfx-3d") {
                subtasks.push(action_node("vfx-plan", "vfx-3d", "vfx.pipeline.plan", "vfx.plan", previous.clone())?);
                join.push("vfx-plan".to_owned());
            }
            if domains.iter().any(|d| d == "localization") {
                subtasks.push(action_node("localization-plan", "localization", "captions.localize.plan", "localization.plan", previous.clone())?);
                join.push("localization-plan".to_owned());
            }
            if domains.iter().any(|d| d == "live-studio") {
                subtasks.push(action_node("live-prepare", "live-studio", "live.studio.prepare", "live.plan", previous.clone())?);
                join.push("live-prepare".to_owned());
            }
            join.sort();
            join.dedup();
            if domains.iter().any(|d| d == "editorial") {
                let mut editorial = action_node("editorial-plan", "editorial", "editorial.plan", "editorial.plan", join.clone())?;
                editorial.role = Some("editorial-supervisor".to_owned());
                editorial.approval = ApprovalNeed::UserReview;
                subtasks.push(editorial);
                join = vec!["editorial-plan".to_owned()];
            }
            if domains.iter().any(|d| d == "delivery") {
                subtasks.push(human_gate_node("delivery-gate", join.clone())?);
                let mut delivery = action_node("delivery", "delivery", "media.delivery", "delivery.package", vec!["delivery-gate".to_owned()])?;
                delivery.approval = ApprovalNeed::Required;
                subtasks.push(delivery);
            } else if subtasks.len() == 1 {
                // Cross-domain with only the boundary: still emit one action per remaining domain.
                for domain in domains {
                    if domain == "editorial" {
                        continue;
                    }
                    let cap = capability_for(intent, domain);
                    subtasks.push(action_node(&format!("step-{domain}"), domain, &cap, output_for(domain), vec!["policy-boundary".to_owned()])?);
                }
            }
        }
    }
    if subtasks.iter().all(|s| !matches!(s.node_type, NodeType::Action)) {
        return Err(WorkforceError::Field("subtasks"));
    }
    let template = match classification {
        DelegationClass::SingleDomain { .. } => TEMPLATE_CREATIVE,
        DelegationClass::DirectCommand { .. } => TEMPLATE_SINGLE,
        DelegationClass::CrossDomainWorkPlan => TEMPLATE_CROSS,
        DelegationClass::ManualBypass => TEMPLATE_SINGLE,
    };
    Ok(WorkPlan {
        kind: WORKPLAN_KIND.to_owned(),
        workplan_id,
        workplan_version: 1,
        graph_version: GRAPH_VERSION.to_owned(),
        graph_template_id: Some(template.to_owned()),
        graph_digest: None,
        capability_digest: None,
        policy_digest: None,
        adaptive: true,
        request: WorkPlanRequest { goal: intent.goal.clone(), project_id: intent.project_id.clone(), project_revision: intent.project_revision.clone() },
        domains: domains.to_vec(),
        subtasks,
        policy: WorkPlanPolicy {
            local_only: true,
            automatic_model_download: false,
            project_mutation: "preview_then_apply".to_owned(),
            resource_authority: "cfa4-tasks".to_owned(),
            model_authority: "cfa4-ai-model-registry".to_owned(),
            media_backend_authority: "cfa4-route".to_owned(),
        },
        limits: WorkPlanLimits { max_subtasks: 32, max_depth: 8, max_wall_time_ms: 60_000, max_steps: 100, max_tool_calls: 50, max_output_bytes: 65_536 },
    })
}

fn capability_for(intent: &DirectorIntent, domain: &str) -> String {
    for cap in &intent.requested_capabilities {
        if domain_for_capability(cap).ok().as_deref() == Some(domain) {
            return cap.clone();
        }
    }
    match domain {
        DOMAIN_CREATIVE => "creative.workflow.story_and_storyboard".to_owned(),
        "media-intelligence" => "media.asset.analyze".to_owned(),
        "audio" => "audio.cleanup".to_owned(),
        "editorial" => "editorial.plan".to_owned(),
        "delivery" => "media.delivery".to_owned(),
        "live-studio" => "live.studio.prepare".to_owned(),
        "vfx-3d" => "vfx.pipeline.plan".to_owned(),
        "localization" => "captions.localize.plan".to_owned(),
        _ => "editorial.plan".to_owned(),
    }
}

fn output_for(domain: &str) -> &'static str {
    match domain {
        DOMAIN_CREATIVE => "creative.plan",
        "media-intelligence" => "analysis.report",
        "audio" => "audio.clean",
        "delivery" => "delivery.package",
        "live-studio" => "live.plan",
        "vfx-3d" => "vfx.plan",
        "localization" => "localization.plan",
        _ => "editorial.plan",
    }
}

fn action_node(id: &str, domain: &str, capability: &str, output: &str, depends_on: Vec<String>) -> Result<Subtask, WorkforceError> {
    Ok(Subtask {
        id: id.to_owned(),
        domain: domain.to_owned(),
        capability: Some(capability.to_owned()),
        role: None,
        node_type: NodeType::Action,
        depends_on,
        inputs: Vec::new(),
        outputs: OutputContract { kind: output.to_owned(), schema_id: None },
        idempotency_key: None,
        resource: ResourceNeed::default(),
        interruptible: true,
        resumable: true,
        approval: ApprovalNeed::None,
        evidence: Vec::new(),
        provider_id: None,
        provider_version: None,
        agent_manifest_id: None,
        condition: None,
        failure_policy: FailurePolicy::Stop,
        human_only: false,
    })
}

fn boundary_node(id: &str, domain: &str) -> Result<Subtask, WorkforceError> {
    let mut node = action_node(id, domain, "policy.check", "policy.result", Vec::new())?;
    node.node_type = NodeType::Boundary;
    node.capability = Some("policy.check".to_owned());
    Ok(node)
}

fn human_gate_node(id: &str, depends_on: Vec<String>) -> Result<Subtask, WorkforceError> {
    let mut node = action_node(id, "editorial", "review.decide", "review.decision", depends_on)?;
    node.node_type = NodeType::HumanGate;
    node.capability = None;
    node.role = Some("editorial-supervisor".to_owned());
    node.approval = ApprovalNeed::Required;
    node.human_only = true;
    Ok(node)
}

fn attach_agent_manifests(plan: &mut WorkPlan, registry: &WorkforceRegistry) {
    for subtask in &mut plan.subtasks {
        if !matches!(subtask.node_type, NodeType::Action) {
            continue;
        }
        let mut manifests = BTreeSet::new();
        for candidate in registry.candidates_for_domain(&subtask.domain) {
            if let Some(id) = candidate.manifest.agent_manifest_id {
                manifests.insert(id);
            }
        }
        if manifests.len() == 1 {
            subtask.agent_manifest_id = manifests.into_iter().next();
        }
    }
}

fn assign_idempotency_keys(plan: &mut WorkPlan, intent: &DirectorIntent) -> Result<(), WorkforceError> {
    let input_digest = digest_of(&intent.goal)?;
    for subtask in &mut plan.subtasks {
        if matches!(subtask.node_type, NodeType::Action) {
            subtask.idempotency_key = Some(crate::digest::idempotency_key(&intent.parent_task_id, &subtask.id, &input_digest, &plan.graph_version));
        }
    }
    Ok(())
}

fn workplan_id_for(intent: &DirectorIntent) -> Result<String, WorkforceError> {
    let digest = digest_of(&(intent.parent_task_id.as_str(), intent.project_id.as_str(), intent.goal.as_str()))?;
    let short = digest.get(..16).ok_or(WorkforceError::Field("workplan_id"))?;
    Ok(format!("wp-{short}"))
}

fn assemble_candidates(registry: &WorkforceRegistry, snapshots: &DirectorSnapshots) -> Vec<RoutingCandidate> {
    registry
        .candidates()
        .iter()
        .map(|candidate| {
            let mut cloned = candidate.clone();
            if let Some(admission) = snapshots.admission.get(&candidate.candidate_id) {
                cloned.admission = admission.clone();
            }
            if let Some(quality) = snapshots.quality.get(&candidate.candidate_id) {
                cloned.quality = *quality;
            }
            cloned
        })
        .collect()
}

fn ready_steps(frozen: &FrozenWorkPlan, run: &DirectorRunState) -> Vec<String> {
    let mut ready = Vec::new();
    for subtask in &frozen.plan().subtasks {
        let state = run.subtasks.get(&subtask.id);
        if !matches!(state, Some(SubtaskState::Pending) | Some(SubtaskState::Ready) | None) {
            continue;
        }
        let deps_ok = subtask.depends_on.iter().all(|dep| satisfied(frozen, run, dep));
        // a reserve step starts only when a step it stands in for has failed
        let mut reserved_for = primaries(frozen, &subtask.id).peekable();
        let wanted = reserved_for.peek().is_none() || reserved_for.any(|p| matches!(run.subtasks.get(&p.id), Some(SubtaskState::Failed)));
        if deps_ok && wanted {
            ready.push(subtask.id.clone());
        }
    }
    ready
}

/// The steps that name `id` as their alternate.
fn primaries<'a>(frozen: &'a FrozenWorkPlan, id: &'a str) -> impl Iterator<Item = &'a Subtask> {
    frozen.plan().subtasks.iter().filter(move |s| matches!(&s.failure_policy, FailurePolicy::Alternate { subtask_id } if subtask_id == id))
}

/// The state of `id`, or of the alternate that took over after it failed. The hop bound ends a
/// circle of alternates.
fn effective_state<'a>(frozen: &'a FrozenWorkPlan, run: &'a DirectorRunState, id: &'a str) -> Option<&'a SubtaskState> {
    let mut current = id;
    for _ in 0..=frozen.plan().subtasks.len() {
        let state = run.subtasks.get(current);
        if !matches!(state, Some(SubtaskState::Failed)) {
            return state;
        }
        match frozen.plan().subtasks.iter().find(|s| s.id == current).map(|s| &s.failure_policy) {
            Some(FailurePolicy::Alternate { subtask_id }) => current = subtask_id,
            _ => return state,
        }
    }
    Some(&SubtaskState::Failed)
}

fn satisfied(frozen: &FrozenWorkPlan, run: &DirectorRunState, id: &str) -> bool {
    matches!(effective_state(frozen, run, id), Some(SubtaskState::Succeeded))
}

/// Evaluates a condition over the verdicts of its direct dependencies. Without a usable verdict
/// from each of them (missing, `ASK` or `SKIP`) a person has to look; nothing is assumed.
fn evaluate_condition(frozen: &FrozenWorkPlan, run: &mut DirectorRunState, subtask: &Subtask) -> Result<(), WorkforceError> {
    let condition = subtask.condition.as_ref().ok_or(WorkforceError::Field("condition"))?;
    let mut steps = serde_json::Map::new();
    let mut worst = None;
    for dep in &subtask.depends_on {
        let verdict = run.validations.get(dep).map(|o| o.verdict);
        let Some(verdict @ (ValidationVerdict::Pass | ValidationVerdict::Warn | ValidationVerdict::Fail)) = verdict else {
            worst = None;
            break;
        };
        steps.insert(dep.clone(), json!({ "verdict": verdict }));
        if worst.is_none_or(|w: ValidationVerdict| verdict.rank() > w.rank()) {
            worst = Some(verdict);
        }
    }
    let result = worst.and_then(|verdict| condition.evaluate(&json!({ "verdict": verdict, "steps": steps })).ok());
    match result {
        Some(true) => mark(run, &subtask.id, SubtaskState::Succeeded)?,
        Some(false) => {
            mark(run, &subtask.id, SubtaskState::Skipped)?;
            run.branch_skipped.insert(subtask.id.clone());
        }
        None => mark(run, &subtask.id, SubtaskState::Waiting { reason: WaitReason::UserInput })?,
    }
    emit_event(run, frozen, Some(&subtask.id), "workforce.condition.evaluated", json!({ "result": result }))
}

/// Skips what can no longer run: dependents of a final failure and reserves nobody needs.
/// Independent branches are left alone (plan 7.2).
fn settle(frozen: &FrozenWorkPlan, run: &mut DirectorRunState) {
    loop {
        let skip: Vec<(String, bool)> = frozen
            .plan()
            .subtasks
            .iter()
            .filter(|s| matches!(run.subtasks.get(&s.id), Some(SubtaskState::Pending | SubtaskState::Ready)))
            .filter_map(|s| {
                let failed = s.depends_on.iter().any(|d| match effective_state(frozen, run, d) {
                    Some(SubtaskState::Failed | SubtaskState::Cancelled) => true,
                    Some(SubtaskState::Skipped) => !run.branch_skipped.contains(d),
                    _ => false,
                });
                let not_taken = s.depends_on.iter().any(|d| run.branch_skipped.contains(d));
                let mut reserved_for = primaries(frozen, &s.id).peekable();
                let unused = reserved_for.peek().is_some()
                    && reserved_for.all(|p| matches!(run.subtasks.get(&p.id), Some(SubtaskState::Succeeded | SubtaskState::Skipped | SubtaskState::Cancelled)));
                (failed || not_taken || unused).then(|| (s.id.clone(), !failed && not_taken))
            })
            .collect();
        if skip.is_empty() {
            return;
        }
        for (id, branch) in skip {
            if branch {
                run.branch_skipped.insert(id.clone());
            }
            run.subtasks.insert(id, SubtaskState::Skipped);
        }
    }
}

/// Ends the run once no step can start, runs or waits. True when it ended.
fn conclude(frozen: &FrozenWorkPlan, run: &mut DirectorRunState) -> Result<bool, WorkforceError> {
    settle(frozen, run);
    let terminal =
        |id: &str| matches!(run.subtasks.get(id), Some(SubtaskState::Succeeded | SubtaskState::Failed | SubtaskState::Skipped | SubtaskState::Cancelled));
    // an untouched reserve behind a failed step is still to come
    if !frozen.plan().subtasks.iter().all(|s| terminal(&s.id)) {
        return Ok(false);
    }
    let succeeded = frozen.plan().subtasks.iter().all(|s| {
        satisfied(frozen, run, &s.id)
            || run.branch_skipped.contains(&s.id)
            || (matches!(run.subtasks.get(&s.id), Some(SubtaskState::Skipped))
                && primaries(frozen, &s.id).next().is_some()
                && primaries(frozen, &s.id).all(|p| run.branch_skipped.contains(&p.id) || matches!(run.subtasks.get(&p.id), Some(SubtaskState::Succeeded))))
    });
    run.instance.transition(if succeeded { WorkPlanState::Succeeded } else { WorkPlanState::Failed })?;
    Ok(true)
}

/// What the run waits for, from its steps: a person first, then resources.
fn wait_reason(run: &DirectorRunState) -> WaitReason {
    [WaitReason::Approval, WaitReason::UserInput, WaitReason::ResourceLease]
        .into_iter()
        .find(|reason| run.subtasks.values().any(|s| matches!(s, SubtaskState::Waiting { reason: r } if r == reason)))
        .unwrap_or(WaitReason::ExternalEvent)
}

fn find_subtask<'a>(frozen: &'a FrozenWorkPlan, id: &str) -> Result<&'a Subtask, WorkforceError> {
    frozen.plan().subtasks.iter().find(|s| s.id == id).ok_or_else(|| WorkforceError::MissingRef(id.to_owned()))
}

fn mark(run: &mut DirectorRunState, id: &str, state: SubtaskState) -> Result<(), WorkforceError> {
    if !run.subtasks.contains_key(id) {
        return Err(WorkforceError::MissingRef(id.to_owned()));
    }
    run.subtasks.insert(id.to_owned(), state);
    Ok(())
}

fn emit_event(
    run: &mut DirectorRunState,
    frozen: &FrozenWorkPlan,
    subtask_id: Option<&str>,
    event_type: &str,
    payload: serde_json::Value,
) -> Result<(), WorkforceError> {
    let seq = run.events.len().saturating_add(1);
    let material = format!("{}:{}:{}:{}", frozen.plan().workplan_id, event_type, subtask_id.unwrap_or("-"), seq);
    let event_id = format!("evt-{}", sha256_hex(material.as_bytes()).get(..32).unwrap_or("0"));
    let envelope = WorkforceEventEnvelope {
        event_id: event_id.clone(),
        event_type: event_type.to_owned(),
        event_version: EVENT_VERSION,
        occurred_at: "2026-12-22T00:00:00Z".to_owned(),
        published_at: None,
        producer: "cfa4-workforce".to_owned(),
        producer_instance: "director-f3a".to_owned(),
        correlation_id: run.instance.correlation_id.clone(),
        causation_id: Some(run.last_causation_id.clone()),
        trace_id: frozen.plan().workplan_id.clone(),
        schema_id: EVENT_SCHEMA_ID.to_owned(),
        schema_version: EVENT_VERSION,
        content_type: "application/json".to_owned(),
        classification: "internal".to_owned(),
        workplan_id: frozen.plan().workplan_id.clone(),
        workplan_version: frozen.plan().workplan_version,
        subtask_id: subtask_id.map(ToOwned::to_owned),
        policy_version: POLICY_VERSION.to_owned(),
        actor: "orchestration-director".to_owned(),
        task_id: None,
        job_id: None,
        payload,
        metadata: json!({}),
    };
    envelope.validate()?;
    run.last_causation_id = event_id;
    run.events.push(envelope);
    Ok(())
}

fn outcome_reason(outcome: &RoutingOutcome) -> String {
    match outcome {
        RoutingOutcome::Selected { selected } => selected.candidate_id.clone(),
        RoutingOutcome::Blocked { explanation, .. } => explanation.clone(),
        RoutingOutcome::WaitForResourceAdmission { reason }
        | RoutingOutcome::UserDecisionRequired { reason, .. }
        | RoutingOutcome::HumanApprovalRequired { reason, .. } => reason.clone(),
        RoutingOutcome::Escalation { .. } => "conflicting specialist proposals".to_owned(),
    }
}

fn is_forbidden_scope(authority: &str) -> bool {
    matches!(
        authority,
        "model_select"
            | "model_download"
            | "resource_allocate"
            | "media_backend_select"
            | "db_write"
            | "shell"
            | "toolhost_bypass"
            | "human_only"
            | "approve"
            | "project_mutate_direct"
            | "override_security"
            | "override_resource"
            | "override_licence"
            | "override_human_only"
    )
}

fn check_id(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if !is_id(value) || value.len() > MAX_ID_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}

fn check_text(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if value.is_empty() || value.chars().count() > MAX_TEXT_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}

//! Immutable `cfa4.work-plan/v1` contract, DAG validation and template pinning.

use std::collections::{HashMap, HashSet};

use cfa4_time::Tick;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::condition::Condition;
use crate::digest::{digest_of, idempotency_key, verify_digest};
use crate::error::WorkforceError;
use crate::human::FailurePolicy;
use crate::limits::{MAX_GRAPH_DEPTH, MAX_ID_CHARS, MAX_LIST, MAX_SUBTASKS, MAX_TEXT_CHARS, MAX_WORKPLAN_BYTES};
use crate::scan::{is_id, is_sha256_hex, reject_injection, scan_json};

/// Kind string of this contract.
pub const WORKPLAN_KIND: &str = "cfa4.work-plan/v1";

/// Node types of a WorkPlan graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    Action,
    Decision,
    Condition,
    Boundary,
    HumanGate,
    WaitEvent,
    Parallel,
    Aggregate,
    Retry,
    Timeout,
}

impl NodeType {
    /// F1–F4 deterministic base nodes.
    pub fn is_base(self) -> bool {
        matches!(self, Self::Action | Self::Decision | Self::Condition | Self::Boundary | Self::HumanGate | Self::WaitEvent)
    }

    /// Later-phase nodes (`parallel`, `aggregate`, `retry`, `timeout`).
    pub fn is_later_phase(self) -> bool {
        !self.is_base()
    }

    /// Stable name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Action => "action",
            Self::Decision => "decision",
            Self::Condition => "condition",
            Self::Boundary => "boundary",
            Self::HumanGate => "human_gate",
            Self::WaitEvent => "wait_event",
            Self::Parallel => "parallel",
            Self::Aggregate => "aggregate",
            Self::Retry => "retry",
            Self::Timeout => "timeout",
        }
    }
}

/// Approval requirement of a subtask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalNeed {
    None,
    Conditional,
    UserReview,
    Required,
}

/// Asset-store reference: hash and id only, never a media blob.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetRef {
    pub asset_id: String,
    pub content_sha256: String,
    #[serde(default)]
    pub media_time: Option<Tick>,
}

/// Output contract of a subtask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputContract {
    pub kind: String,
    #[serde(default)]
    pub schema_id: Option<String>,
}

/// Declared resource need. Admission stays with `cfa4-tasks`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ResourceNeed {
    #[serde(default)]
    pub cpu_milli: u64,
    #[serde(default)]
    pub ram_bytes: u64,
    #[serde(default)]
    pub vram_bytes: u64,
}

/// User request that produced the plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkPlanRequest {
    pub goal: String,
    pub project_id: String,
    pub project_revision: String,
}

/// Policy block. Authorities stay with the existing CFA4 crates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkPlanPolicy {
    pub local_only: bool,
    pub automatic_model_download: bool,
    pub project_mutation: String,
    pub resource_authority: String,
    pub model_authority: String,
    pub media_backend_authority: String,
}

/// Bound limits of one plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkPlanLimits {
    pub max_subtasks: u32,
    pub max_depth: u32,
    pub max_wall_time_ms: u64,
    pub max_steps: u32,
    pub max_tool_calls: u32,
    pub max_output_bytes: u64,
}

/// One node of the WorkPlan DAG.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subtask {
    pub id: String,
    pub domain: String,
    #[serde(default)]
    pub capability: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    pub node_type: NodeType,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<AssetRef>,
    pub outputs: OutputContract,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    #[serde(default)]
    pub resource: ResourceNeed,
    #[serde(default = "default_true")]
    pub interruptible: bool,
    #[serde(default = "default_true")]
    pub resumable: bool,
    pub approval: ApprovalNeed,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub provider_version: Option<String>,
    /// Reference to a `cfa4-ai-jobs` `AgentManifest` role id; the manifest itself is not copied.
    #[serde(default)]
    pub agent_manifest_id: Option<String>,
    #[serde(default)]
    pub condition: Option<Condition>,
    #[serde(default = "default_stop")]
    pub failure_policy: FailurePolicy,
    #[serde(default)]
    pub human_only: bool,
}

fn default_true() -> bool {
    true
}

fn default_stop() -> FailurePolicy {
    FailurePolicy::Stop
}

/// Versioned WorkPlan document. After [`FrozenWorkPlan::freeze`] the definition
/// cannot be edited in place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkPlan {
    pub kind: String,
    pub workplan_id: String,
    pub workplan_version: u32,
    pub graph_version: String,
    #[serde(default)]
    pub graph_template_id: Option<String>,
    #[serde(default)]
    pub graph_digest: Option<String>,
    #[serde(default)]
    pub capability_digest: Option<String>,
    #[serde(default)]
    pub policy_digest: Option<String>,
    #[serde(default)]
    pub adaptive: bool,
    pub request: WorkPlanRequest,
    #[serde(default)]
    pub domains: Vec<String>,
    pub subtasks: Vec<Subtask>,
    pub policy: WorkPlanPolicy,
    pub limits: WorkPlanLimits,
}

/// Graph slice hashed into `graph_digest`.
#[derive(Serialize)]
struct GraphDigestInput<'a> {
    graph_version: &'a str,
    graph_template_id: &'a Option<String>,
    subtasks: Vec<GraphNode<'a>>,
}

#[derive(Serialize)]
struct GraphNode<'a> {
    id: &'a str,
    domain: &'a str,
    node_type: NodeType,
    depends_on: &'a [String],
    capability: &'a Option<String>,
    role: &'a Option<String>,
}

#[derive(Serialize)]
struct CapabilityDigestInput<'a> {
    capabilities: Vec<&'a str>,
    roles: Vec<&'a str>,
}

/// Immutable, digest-pinned WorkPlan.
#[derive(Clone, Debug, PartialEq)]
pub struct FrozenWorkPlan {
    plan: WorkPlan,
    graph_digest: String,
    capability_digest: String,
    policy_digest: String,
}

impl WorkPlan {
    /// Parses JSON with a size bound. Truncated or oversized input is refused.
    pub fn parse_json(text: &str) -> Result<Self, WorkforceError> {
        if text.len() > MAX_WORKPLAN_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        if text.trim().is_empty() {
            return Err(WorkforceError::Truncated);
        }
        let value: Value = serde_json::from_str(text).map_err(|e| if e.is_eof() { WorkforceError::Truncated } else { WorkforceError::Parse(e.to_string()) })?;
        scan_json(&value, text.len(), MAX_WORKPLAN_BYTES)?;
        serde_json::from_value(value).map_err(|e| {
            let msg = e.to_string();
            if let Some(field) = unknown_field(&msg) { WorkforceError::UnknownField(field) } else { WorkforceError::Parse(msg) }
        })
    }

    /// Validates kind, ids, DAG, node phases, conditions, secrets and policy.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        if self.kind != WORKPLAN_KIND {
            return Err(WorkforceError::Version(self.kind.clone()));
        }
        check_id("workplan_id", &self.workplan_id)?;
        check_id("graph_version", &self.graph_version)?;
        if self.workplan_version == 0 {
            return Err(WorkforceError::Field("workplan_version"));
        }
        check_text("goal", &self.request.goal)?;
        check_id("project_id", &self.request.project_id)?;
        check_id("project_revision", &self.request.project_revision)?;
        if self.domains.len() > MAX_LIST {
            return Err(WorkforceError::Limit("domains"));
        }
        for domain in &self.domains {
            check_id("domain", domain)?;
        }
        self.validate_policy()?;
        self.validate_limits()?;
        if self.subtasks.is_empty() {
            return Err(WorkforceError::Field("subtasks"));
        }
        if self.subtasks.len() > MAX_SUBTASKS || self.subtasks.len() > self.limits.max_subtasks as usize {
            return Err(WorkforceError::Limit("subtasks"));
        }
        let mut ids = HashSet::new();
        for subtask in &self.subtasks {
            subtask.validate()?;
            if !ids.insert(subtask.id.clone()) {
                return Err(WorkforceError::DuplicateId(subtask.id.clone()));
            }
        }
        validate_dag(&self.subtasks, self.limits.max_depth as usize)?;
        if self.adaptive {
            self.require_template_pin()?;
        }
        Ok(())
    }

    fn validate_policy(&self) -> Result<(), WorkforceError> {
        if !self.policy.local_only {
            return Err(WorkforceError::Field("policy.local_only"));
        }
        if self.policy.automatic_model_download {
            return Err(WorkforceError::Field("policy.automatic_model_download"));
        }
        if self.policy.project_mutation != "preview_then_apply" {
            return Err(WorkforceError::Field("policy.project_mutation"));
        }
        if self.policy.resource_authority != "cfa4-tasks" {
            return Err(WorkforceError::Field("policy.resource_authority"));
        }
        if self.policy.model_authority != "cfa4-ai-model-registry" {
            return Err(WorkforceError::Field("policy.model_authority"));
        }
        if self.policy.media_backend_authority != "cfa4-route" {
            return Err(WorkforceError::Field("policy.media_backend_authority"));
        }
        Ok(())
    }

    fn validate_limits(&self) -> Result<(), WorkforceError> {
        if self.limits.max_subtasks == 0 || self.limits.max_subtasks as usize > MAX_SUBTASKS {
            return Err(WorkforceError::Limit("max_subtasks"));
        }
        if self.limits.max_depth == 0 || self.limits.max_depth as usize > MAX_GRAPH_DEPTH {
            return Err(WorkforceError::Limit("max_depth"));
        }
        if self.limits.max_wall_time_ms == 0 || self.limits.max_steps == 0 || self.limits.max_tool_calls == 0 {
            return Err(WorkforceError::Limit("runtime"));
        }
        if self.limits.max_output_bytes == 0 {
            return Err(WorkforceError::Limit("max_output_bytes"));
        }
        Ok(())
    }

    fn require_template_pin(&self) -> Result<(), WorkforceError> {
        let Some(template) = self.graph_template_id.as_deref() else {
            return Err(WorkforceError::TemplateUnpinned);
        };
        check_id("graph_template_id", template)?;
        match (&self.graph_digest, &self.capability_digest, &self.policy_digest) {
            (Some(g), Some(c), Some(p)) if is_sha256_hex(g) && is_sha256_hex(c) && is_sha256_hex(p) => Ok(()),
            _ => Err(WorkforceError::TemplateUnpinned),
        }
    }

    /// Canonical `graph_digest`.
    pub fn compute_graph_digest(&self) -> Result<String, WorkforceError> {
        let input = GraphDigestInput {
            graph_version: &self.graph_version,
            graph_template_id: &self.graph_template_id,
            subtasks: self
                .subtasks
                .iter()
                .map(|s| GraphNode {
                    id: &s.id,
                    domain: &s.domain,
                    node_type: s.node_type,
                    depends_on: &s.depends_on,
                    capability: &s.capability,
                    role: &s.role,
                })
                .collect(),
        };
        digest_of(&input)
    }

    /// Canonical `capability_digest`.
    pub fn compute_capability_digest(&self) -> Result<String, WorkforceError> {
        let mut capabilities = Vec::new();
        let mut roles = Vec::new();
        for subtask in &self.subtasks {
            if let Some(cap) = subtask.capability.as_deref() {
                capabilities.push(cap);
            }
            if let Some(role) = subtask.role.as_deref() {
                roles.push(role);
            }
        }
        capabilities.sort_unstable();
        roles.sort_unstable();
        digest_of(&CapabilityDigestInput { capabilities, roles })
    }

    /// Canonical `policy_digest`.
    pub fn compute_policy_digest(&self) -> Result<String, WorkforceError> {
        digest_of(&self.policy)
    }

    /// Fills the three digests from the current definition.
    pub fn pin_digests(&mut self) -> Result<(), WorkforceError> {
        self.graph_digest = Some(self.compute_graph_digest()?);
        self.capability_digest = Some(self.compute_capability_digest()?);
        self.policy_digest = Some(self.compute_policy_digest()?);
        Ok(())
    }

    /// Fail-closed digest verification against the pinned values.
    pub fn verify_pinned_digests(&self) -> Result<(), WorkforceError> {
        let graph = self.compute_graph_digest()?;
        let capability = self.compute_capability_digest()?;
        let policy = self.compute_policy_digest()?;
        let pinned_graph = self.graph_digest.as_deref().ok_or(WorkforceError::DigestMismatch("graph_digest"))?;
        let pinned_cap = self.capability_digest.as_deref().ok_or(WorkforceError::DigestMismatch("capability_digest"))?;
        let pinned_pol = self.policy_digest.as_deref().ok_or(WorkforceError::DigestMismatch("policy_digest"))?;
        verify_digest("graph_digest", pinned_graph, &graph)?;
        verify_digest("capability_digest", pinned_cap, &capability)?;
        verify_digest("policy_digest", pinned_pol, &policy)?;
        Ok(())
    }
}

impl Subtask {
    fn validate(&self) -> Result<(), WorkforceError> {
        check_id("subtask.id", &self.id)?;
        check_id("subtask.domain", &self.domain)?;
        if self.node_type.is_later_phase() {
            return Err(WorkforceError::NodePhase(self.node_type.name().to_owned()));
        }
        if matches!(self.node_type, NodeType::HumanGate) && !self.human_only {
            return Err(WorkforceError::HumanOnly("human_gate".to_owned()));
        }
        if matches!(self.node_type, NodeType::Condition) && self.condition.is_none() {
            return Err(WorkforceError::Field("condition"));
        }
        if let Some(cap) = &self.capability {
            check_id("capability", cap)?;
        }
        if let Some(role) = &self.role {
            check_id("role", role)?;
        }
        if self.capability.is_none() && self.role.is_none() && matches!(self.node_type, NodeType::Action) {
            return Err(WorkforceError::Field("capability"));
        }
        if self.depends_on.len() > MAX_LIST {
            return Err(WorkforceError::Limit("depends_on"));
        }
        for dep in &self.depends_on {
            check_id("depends_on", dep)?;
        }
        if self.inputs.len() > MAX_LIST {
            return Err(WorkforceError::Limit("inputs"));
        }
        for input in &self.inputs {
            check_id("asset_id", &input.asset_id)?;
            if !is_sha256_hex(&input.content_sha256) {
                return Err(WorkforceError::Field("content_sha256"));
            }
        }
        check_id("outputs.kind", &self.outputs.kind)?;
        if let Some(schema) = &self.outputs.schema_id {
            check_id("schema_id", schema)?;
        }
        if let Some(provider) = &self.provider_id {
            check_id("provider_id", provider)?;
        }
        if let Some(version) = &self.provider_version {
            check_id("provider_version", version)?;
        }
        if let Some(manifest) = &self.agent_manifest_id {
            check_id("agent_manifest_id", manifest)?;
        }
        if let Some(condition) = &self.condition {
            condition.validate()?;
        }
        if self.evidence.len() > MAX_LIST {
            return Err(WorkforceError::Limit("evidence"));
        }
        for item in &self.evidence {
            check_text("evidence", item)?;
        }
        if let FailurePolicy::Alternate { subtask_id } = &self.failure_policy {
            check_id("failure_policy.subtask_id", subtask_id)?;
        }
        if let Some(key) = &self.idempotency_key
            && !is_sha256_hex(key)
        {
            return Err(WorkforceError::Idempotency);
        }
        Ok(())
    }
}

impl FrozenWorkPlan {
    /// Validates, pins digests if missing, verifies them fail-closed, and freezes.
    pub fn freeze(mut plan: WorkPlan) -> Result<Self, WorkforceError> {
        plan.validate()?;
        if plan.graph_digest.is_none() || plan.capability_digest.is_none() || plan.policy_digest.is_none() {
            if plan.adaptive {
                return Err(WorkforceError::TemplateUnpinned);
            }
            plan.pin_digests()?;
        }
        plan.verify_pinned_digests()?;
        let graph_digest = plan.graph_digest.clone().ok_or(WorkforceError::DigestMismatch("graph_digest"))?;
        let capability_digest = plan.capability_digest.clone().ok_or(WorkforceError::DigestMismatch("capability_digest"))?;
        let policy_digest = plan.policy_digest.clone().ok_or(WorkforceError::DigestMismatch("policy_digest"))?;
        Ok(Self { plan, graph_digest, capability_digest, policy_digest })
    }

    /// The frozen definition.
    pub fn plan(&self) -> &WorkPlan {
        &self.plan
    }

    pub fn graph_digest(&self) -> &str {
        &self.graph_digest
    }

    pub fn capability_digest(&self) -> &str {
        &self.capability_digest
    }

    pub fn policy_digest(&self) -> &str {
        &self.policy_digest
    }

    /// A definition change is a new version; the frozen instance stays unchanged.
    pub fn revise(&self, mut next: WorkPlan) -> Result<FrozenWorkPlan, WorkforceError> {
        if next.workplan_id != self.plan.workplan_id {
            return Err(WorkforceError::Field("workplan_id"));
        }
        if next.workplan_version <= self.plan.workplan_version {
            return Err(WorkforceError::Field("workplan_version"));
        }
        next.graph_digest = None;
        next.capability_digest = None;
        next.policy_digest = None;
        FrozenWorkPlan::freeze(next)
    }

    /// Deterministic idempotency key for one subtask.
    pub fn subtask_idempotency_key(&self, parent_task_id: &str, subtask_id: &str, input_digest: &str) -> Result<String, WorkforceError> {
        if !is_id(parent_task_id) || !is_id(subtask_id) || !is_sha256_hex(input_digest) {
            return Err(WorkforceError::Idempotency);
        }
        Ok(idempotency_key(parent_task_id, subtask_id, input_digest, &self.plan.graph_version))
    }
}

fn validate_dag(subtasks: &[Subtask], max_depth: usize) -> Result<(), WorkforceError> {
    let mut index = HashMap::new();
    for (i, subtask) in subtasks.iter().enumerate() {
        index.insert(subtask.id.as_str(), i);
    }
    for subtask in subtasks {
        for dep in &subtask.depends_on {
            if !index.contains_key(dep.as_str()) {
                return Err(WorkforceError::MissingRef(dep.clone()));
            }
        }
        if let FailurePolicy::Alternate { subtask_id } = &subtask.failure_policy
            && !index.contains_key(subtask_id.as_str())
        {
            return Err(WorkforceError::MissingRef(subtask_id.clone()));
        }
    }
    let n = subtasks.len();
    let mut color = vec![0u8; n];
    let mut depth = vec![0usize; n];
    for start in 0..n {
        if color.get(start).copied().unwrap_or(0) == 0 {
            dfs(start, subtasks, &index, &mut color, &mut depth, max_depth)?;
        }
    }
    Ok(())
}

fn dfs(
    node: usize,
    subtasks: &[Subtask],
    index: &HashMap<&str, usize>,
    color: &mut [u8],
    depth: &mut [usize],
    max_depth: usize,
) -> Result<usize, WorkforceError> {
    match color.get(node).copied() {
        Some(1) => return Err(WorkforceError::Cycle),
        Some(2) => return Ok(depth.get(node).copied().unwrap_or(0)),
        Some(_) => {}
        None => return Err(WorkforceError::Field("subtask")),
    }
    if let Some(slot) = color.get_mut(node) {
        *slot = 1;
    }
    let Some(subtask) = subtasks.get(node) else {
        return Err(WorkforceError::Field("subtask"));
    };
    let mut best = 1usize;
    for dep in &subtask.depends_on {
        let Some(&next) = index.get(dep.as_str()) else {
            return Err(WorkforceError::MissingRef(dep.clone()));
        };
        let child = dfs(next, subtasks, index, color, depth, max_depth)?;
        best = best.max(child.saturating_add(1));
    }
    if best > max_depth || best > MAX_GRAPH_DEPTH {
        return Err(WorkforceError::Limit("graph_depth"));
    }
    if let Some(slot) = color.get_mut(node) {
        *slot = 2;
    }
    if let Some(slot) = depth.get_mut(node) {
        *slot = best;
    }
    Ok(best)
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

fn unknown_field(message: &str) -> Option<String> {
    let rest = message.split_once("unknown field")?.1.trim_start();
    let rest = rest.strip_prefix('`')?;
    let (name, _) = rest.split_once('`')?;
    Some(name.to_owned())
}

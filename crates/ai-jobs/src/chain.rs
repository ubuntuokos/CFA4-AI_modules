//! The AI task plan: the chain Analysis → Proposal → Preview → Apply, chunking and dependencies
//! (J9; CFA4-AI-UTEMTERV 12.5; ADR-0008 §4 and §5; AC-17…AC-19).
//!
//! The AI never writes into the project directly: every node before Apply produces an **asset**
//! (a reference the engine owns), and only the single Apply node puts the result onto the
//! timeline. The crate keeps no asset store and links no engine (D-I): [`NodeExecutor`] runs one
//! node and returns the asset reference it produced, [`ApplyPort`] is the engine's project side.
//!
//! - [`AiPlan`] is the dependency graph. [`AiPlan::validate`] refuses a cycle, an unknown or
//!   self dependency, a dependency on a later stage, more than one Apply, a Preview without a
//!   Proposal before it, an Apply without a Preview before it, and hostile sizes.
//! - [`run_plan`] walks the graph in a fixed order (Apply last), one audit event per node and one
//!   for the Apply (AC-17), and skips the nodes a resumed run already finished.
//! - **Apply** checks the project version first (AC-18): when the project changed since the plan
//!   started, nothing is written. Without an approval port the run ends as
//!   [`PlanOutcome::Stale`] (recompute); with one, a person decides through the approval ledger.
//!   Apply is one undoable step: the engine reports `undo_steps` and the crate refuses anything
//!   other than 1 (AC-19, `AIJOB_APPLY_UNDO_STEPS`).

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use crate::approval::{ApprovalDecision, ApprovalPort, ApprovalRequest, ApprovalStatus};
use crate::audit::AuditChain;
use crate::error::AiJobsError;
use crate::job::{MAX_CAPABILITY, valid_name};
use crate::store::JobJournal;

/// Most nodes one plan may have (hostile input bound).
pub const MAX_PLAN_NODES: usize = 256;
/// Most chunks one chunked node may be split into.
pub const MAX_CHUNKS: u32 = 1024;
/// Longest node id.
pub const MAX_NODE_ID: usize = 64;
/// Most dependencies one node may have.
pub const MAX_DEPENDENCIES: usize = 64;
/// Longest asset reference.
pub const MAX_ASSET_REF: usize = 256;
/// Largest plan document accepted by [`AiPlan::from_json`], in bytes.
pub const MAX_PLAN_BYTES: usize = 256 * 1024;

/// The stage of a plan node, in running order. A node may depend only on nodes of its own stage
/// or an earlier one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChainStage {
    /// Reads the media and produces analysis assets (the render only reads them).
    Analysis,
    /// Turns the analysis into a proposal asset; nothing is applied.
    Proposal,
    /// Makes the proposal visible to the person (a preview asset); nothing is applied.
    Preview,
    /// Puts the previewed result onto the timeline as one undoable step.
    Apply,
}

impl ChainStage {
    /// The stage name used in the audit chain and the logs.
    pub fn name(self) -> &'static str {
        match self {
            Self::Analysis => "analysis",
            Self::Proposal => "proposal",
            Self::Preview => "preview",
            Self::Apply => "apply",
        }
    }
}

/// One chunk of a node that is split to fit the resources: chunk `index` of `count`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Chunk {
    /// The chunk number, from 0.
    pub index: u32,
    /// How many chunks the node is split into.
    pub count: u32,
}

/// One node of the plan: one capability run at one stage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanNode {
    /// The node's name, unique in the plan.
    pub id: String,
    /// The capability the node runs, for example `align.english`.
    pub capability: String,
    /// The stage of the node.
    pub stage: ChainStage,
    /// The nodes whose assets this node reads.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// The chunk this node is, when the work is split.
    #[serde(default)]
    pub chunk: Option<Chunk>,
}

/// The dependency graph of one AI task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiPlan {
    /// The nodes, in the order the plan lists them.
    pub nodes: Vec<PlanNode>,
}

impl AiPlan {
    /// Reads a plan from JSON; the document is bounded and unknown fields are refused.
    pub fn from_json(text: &str) -> Result<Self, AiJobsError> {
        if text.len() > MAX_PLAN_BYTES {
            return Err(AiJobsError::PlanTooLarge);
        }
        let plan: Self = serde_json::from_str(text).map_err(|e| AiJobsError::PlanParse(e.to_string()))?;
        plan.validate()?;
        Ok(plan)
    }

    /// Every problem with the plan; `Ok(())` when it can run.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        if self.nodes.is_empty() {
            return Err(AiJobsError::PlanInvalid("the plan has no nodes"));
        }
        if self.nodes.len() > MAX_PLAN_NODES {
            return Err(AiJobsError::PlanTooLarge);
        }
        let mut stages: BTreeMap<&str, ChainStage> = BTreeMap::new();
        for node in &self.nodes {
            if !valid_name(&node.id, MAX_NODE_ID) {
                return Err(AiJobsError::PlanInvalid("a node id is empty, too long or not a valid name"));
            }
            if !valid_name(&node.capability, MAX_CAPABILITY) {
                return Err(AiJobsError::PlanInvalid("a node capability is empty, too long or not a valid name"));
            }
            if stages.insert(node.id.as_str(), node.stage).is_some() {
                return Err(AiJobsError::PlanInvalid("two nodes have the same id"));
            }
        }
        let mut applies = 0usize;
        for node in &self.nodes {
            if node.depends_on.len() > MAX_DEPENDENCIES {
                return Err(AiJobsError::PlanInvalid("a node has too many dependencies"));
            }
            let mut seen = BTreeSet::new();
            let mut proposal_before = false;
            let mut preview_before = false;
            for dep in &node.depends_on {
                if dep == &node.id {
                    return Err(AiJobsError::PlanInvalid("a node depends on itself"));
                }
                if !seen.insert(dep.as_str()) {
                    return Err(AiJobsError::PlanInvalid("a node names the same dependency twice"));
                }
                let Some(&dep_stage) = stages.get(dep.as_str()) else {
                    return Err(AiJobsError::PlanInvalid("a node depends on an unknown node"));
                };
                if dep_stage > node.stage {
                    return Err(AiJobsError::PlanInvalid("a node depends on a node of a later stage"));
                }
                proposal_before |= dep_stage == ChainStage::Proposal;
                preview_before |= dep_stage == ChainStage::Preview;
            }
            if let Some(chunk) = node.chunk
                && (chunk.count == 0 || chunk.count > MAX_CHUNKS || chunk.index >= chunk.count || node.stage == ChainStage::Apply)
            {
                return Err(AiJobsError::PlanInvalid("a chunk is out of range, or the Apply node is chunked"));
            }
            match node.stage {
                ChainStage::Preview if !proposal_before => {
                    return Err(AiJobsError::PlanInvalid("a Preview node needs a Proposal node before it"));
                }
                ChainStage::Apply => {
                    applies += 1;
                    if !preview_before {
                        return Err(AiJobsError::PlanInvalid("the Apply node needs a Preview node before it"));
                    }
                }
                _ => {}
            }
        }
        if applies > 1 {
            return Err(AiJobsError::PlanInvalid("the plan has more than one Apply node"));
        }
        self.order().map(|_| ())
    }

    /// The running order: dependencies first, ties by the plan's own order, the Apply node last.
    /// A cycle is `AIJOB_PLAN_CYCLE`.
    pub fn order(&self) -> Result<Vec<usize>, AiJobsError> {
        let index: BTreeMap<&str, usize> = self.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
        let mut done = vec![false; self.nodes.len()];
        let mut order = Vec::with_capacity(self.nodes.len());
        while order.len() < self.nodes.len() {
            let next = self.nodes.iter().enumerate().find(|(i, node)| {
                !done.get(*i).copied().unwrap_or(true)
                    && node.stage != ChainStage::Apply
                    && node.depends_on.iter().all(|d| index.get(d.as_str()).is_some_and(|&j| done.get(j).copied().unwrap_or(false)))
            });
            match next {
                Some((i, _)) => {
                    if let Some(slot) = done.get_mut(i) {
                        *slot = true;
                    }
                    order.push(i);
                }
                None => break,
            }
        }
        let applies: Vec<usize> = self.nodes.iter().enumerate().filter(|(_, n)| n.stage == ChainStage::Apply).map(|(i, _)| i).collect();
        if order.len().saturating_add(applies.len()) != self.nodes.len() {
            return Err(AiJobsError::PlanCycle);
        }
        order.extend(applies);
        Ok(order)
    }
}

/// The engine side of one node: runs the capability and returns the asset reference it produced
/// (the result is stored by the engine, never inside this crate).
#[async_trait]
pub trait NodeExecutor: Send + Sync {
    /// Runs `node`. `inputs` maps each dependency's node id to the asset reference it produced.
    async fn run(&self, node: &PlanNode, inputs: &BTreeMap<String, String>) -> Result<String, AiJobsError>;
}

/// What the engine reports after the Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplyOutcome {
    /// How many undo steps the Apply made on the project. It must be exactly 1 (AC-19).
    pub undo_steps: u32,
}

/// The engine's project side of the Apply.
#[async_trait]
pub trait ApplyPort: Send + Sync {
    /// The project's current version.
    async fn project_version(&self) -> Result<u64, AiJobsError>;

    /// Puts the previewed assets onto the timeline as one undoable step. The engine refuses
    /// (an error) when the project is not at `expected_version`; the crate never calls this
    /// without having read the version first (AC-18).
    async fn apply(&self, inputs: &BTreeMap<String, String>, expected_version: u64) -> Result<ApplyOutcome, AiJobsError>;
}

/// What one plan run needs besides the plan, the ports and the journal.
pub struct PlanRunInput<'a> {
    /// The job's task id.
    pub task_id: &'a str,
    /// The nodes an earlier run already finished (node id → asset reference); they are not run again.
    pub done: BTreeMap<String, String>,
    /// The project version the plan was made on; `None` reads it from the port when the run starts.
    pub base_version: Option<u64>,
    /// When an approval of a changed project expires (the caller's clock, UTC ms).
    pub deadline_ms: u64,
}

/// How a plan run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanOutcome {
    /// Every node ran; `applied` says whether the Apply node put the result onto the timeline.
    Completed {
        /// The asset reference of every node.
        assets: BTreeMap<String, String>,
        /// True when the Apply node ran.
        applied: bool,
        /// The project version the plan was made on.
        base_version: u64,
    },
    /// The project changed since the plan was made, and nobody approved applying onto it: nothing
    /// was written (AC-18). The caller recomputes the plan.
    Stale {
        /// The asset reference of every node before the Apply.
        assets: BTreeMap<String, String>,
        /// The project version the plan was made on.
        base_version: u64,
        /// The project version found at the Apply.
        current_version: u64,
    },
    /// The run was cancelled before the Apply; `finished` counts the nodes that completed.
    Cancelled {
        /// The nodes finished, including the ones taken from `done`.
        finished: usize,
    },
}

pub(crate) fn asset_ref_ok(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_ASSET_REF && text.chars().all(|c| !c.is_control())
}

fn fields(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

pub(crate) fn emit(chain: &mut AuditChain, journal: &mut dyn JobJournal, action: &str, value: Value) -> Result<(), AiJobsError> {
    let event = chain.next(action, fields(value))?;
    journal.audit(&event);
    Ok(())
}

/// Runs `plan` (J9). One audit event per finished node, one per Apply (AC-17); a node that fails
/// ends the run with its error after a `ai.job.node.failed` event; nothing before the Apply
/// writes into the project.
pub async fn run_plan(
    plan: &AiPlan,
    input: PlanRunInput<'_>,
    executor: &dyn NodeExecutor,
    apply: &dyn ApplyPort,
    approval: Option<&dyn ApprovalPort>,
    journal: &mut dyn JobJournal,
    chain: &mut AuditChain,
    cancel: &CancellationToken,
) -> Result<PlanOutcome, AiJobsError> {
    plan.validate()?;
    let order = plan.order()?;
    let base_version = match input.base_version {
        Some(version) => version,
        None => apply.project_version().await?,
    };
    let mut assets: BTreeMap<String, String> = BTreeMap::new();
    for (id, reference) in &input.done {
        if !asset_ref_ok(reference) {
            return Err(AiJobsError::AssetRef);
        }
        assets.insert(id.clone(), reference.clone());
    }
    let mut finished = assets.len();
    for (position, &i) in order.iter().enumerate() {
        let Some(node) = plan.nodes.get(i) else { continue };
        if cancel.is_cancelled() {
            return Ok(PlanOutcome::Cancelled { finished });
        }
        let mut inputs = BTreeMap::new();
        for dep in &node.depends_on {
            if let Some(reference) = assets.get(dep) {
                inputs.insert(dep.clone(), reference.clone());
            }
        }
        if node.stage == ChainStage::Apply {
            return run_apply(plan, node, position, input, base_version, assets, inputs, apply, approval, journal, chain, cancel).await;
        }
        if assets.contains_key(&node.id) {
            continue;
        }
        let reference = match executor.run(node, &inputs).await {
            Ok(reference) if asset_ref_ok(&reference) => reference,
            Ok(_) => {
                emit(chain, journal, "ai.job.node.failed", json!({"task_id": input.task_id, "node": node.id, "code": AiJobsError::AssetRef.code()}))?;
                return Err(AiJobsError::AssetRef);
            }
            Err(error) => {
                emit(chain, journal, "ai.job.node.failed", json!({"task_id": input.task_id, "node": node.id, "code": error.code()}))?;
                return Err(error);
            }
        };
        let (chunk_index, chunk_count) = node.chunk.map_or((0, 0), |c| (c.index, c.count));
        emit(
            chain,
            journal,
            "ai.job.node",
            json!({
                "task_id": input.task_id,
                "node": node.id,
                "capability": node.capability,
                "stage": node.stage.name(),
                "position": position,
                "chunk_index": chunk_index,
                "chunk_count": chunk_count,
                "asset": reference,
            }),
        )?;
        assets.insert(node.id.clone(), reference);
        finished = finished.saturating_add(1);
    }
    Ok(PlanOutcome::Completed { assets, applied: false, base_version })
}

#[allow(clippy::too_many_arguments)]
async fn run_apply(
    plan: &AiPlan,
    node: &PlanNode,
    position: usize,
    input: PlanRunInput<'_>,
    base_version: u64,
    assets: BTreeMap<String, String>,
    inputs: BTreeMap<String, String>,
    apply: &dyn ApplyPort,
    approval: Option<&dyn ApprovalPort>,
    journal: &mut dyn JobJournal,
    chain: &mut AuditChain,
    cancel: &CancellationToken,
) -> Result<PlanOutcome, AiJobsError> {
    let finished = assets.len();
    let current = apply.project_version().await?;
    let mut expected = base_version;
    if current != base_version {
        // the project changed since the plan was made: nothing is written without a person (AC-18)
        let Some(port) = approval else {
            emit(
                chain,
                journal,
                "ai.job.apply.stale",
                json!({"task_id": input.task_id, "node": node.id, "base_version": base_version, "current_version": current}),
            )?;
            return Ok(PlanOutcome::Stale { assets, base_version, current_version: current });
        };
        let version = u32::try_from(position.saturating_add(1)).unwrap_or(u32::MAX);
        let request = ApprovalRequest {
            task_id: input.task_id.to_owned(),
            version,
            tool: "ai.apply".to_owned(),
            input: json!({"baseVersion": base_version, "currentVersion": current, "plan": plan.nodes.len()}),
        };
        let decision = match port.request_review(&request).await? {
            ApprovalStatus::Approved => ApprovalDecision::Approved,
            _ => port.decision(input.task_id, version, input.deadline_ms, cancel).await,
        };
        emit(
            chain,
            journal,
            "ai.job.apply.approval",
            json!({"task_id": input.task_id, "node": node.id, "decision": decision.name(), "base_version": base_version, "current_version": current}),
        )?;
        match decision {
            ApprovalDecision::Approved => expected = current,
            ApprovalDecision::Rejected => return Err(AiJobsError::ApprovalRejected),
            ApprovalDecision::Expired => return Err(AiJobsError::ApprovalExpired),
            ApprovalDecision::Cancelled => return Ok(PlanOutcome::Cancelled { finished }),
        }
    }
    if cancel.is_cancelled() {
        return Ok(PlanOutcome::Cancelled { finished });
    }
    let outcome = match apply.apply(&inputs, expected).await {
        Ok(outcome) => outcome,
        Err(error) => {
            emit(chain, journal, "ai.job.node.failed", json!({"task_id": input.task_id, "node": node.id, "code": error.code()}))?;
            return Err(error);
        }
    };
    if outcome.undo_steps != 1 {
        emit(
            chain,
            journal,
            "ai.job.node.failed",
            json!({"task_id": input.task_id, "node": node.id, "code": AiJobsError::ApplyUndoSteps(outcome.undo_steps).code()}),
        )?;
        return Err(AiJobsError::ApplyUndoSteps(outcome.undo_steps));
    }
    emit(
        chain,
        journal,
        "ai.job.apply",
        json!({"task_id": input.task_id, "node": node.id, "stage": "apply", "position": position, "base_version": base_version, "applied_on_version": expected, "undo_steps": 1}),
    )?;
    Ok(PlanOutcome::Completed { assets, applied: true, base_version })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

    use crate::step::Step;
    use crate::store::Checkpoint;

    #[derive(Default)]
    struct Journal {
        audit: Vec<Value>,
    }

    impl JobJournal for Journal {
        fn checkpoint(&mut self, _checkpoint: &Checkpoint) {}
        fn step(&mut self, _step: &Step) {}
        fn audit(&mut self, event: &Value) {
            self.audit.push(event.clone());
        }
    }

    #[derive(Default)]
    struct Executor {
        ran: Mutex<Vec<String>>,
        fail_on: Option<&'static str>,
        bad_ref_on: Option<&'static str>,
    }

    #[async_trait]
    impl NodeExecutor for Executor {
        async fn run(&self, node: &PlanNode, _inputs: &BTreeMap<String, String>) -> Result<String, AiJobsError> {
            if let Ok(mut ran) = self.ran.lock() {
                ran.push(node.id.clone());
            }
            if self.fail_on == Some(node.id.as_str()) {
                return Err(AiJobsError::Audit("boom".into()));
            }
            if self.bad_ref_on == Some(node.id.as_str()) {
                return Ok(String::new());
            }
            Ok(format!("asset:{}", node.id))
        }
    }

    struct Apply {
        version: AtomicU64,
        undo_steps: u32,
        calls: AtomicU32,
        expected: Mutex<Vec<u64>>,
    }

    impl Apply {
        fn at(version: u64) -> Self {
            Self { version: AtomicU64::new(version), undo_steps: 1, calls: AtomicU32::new(0), expected: Mutex::new(Vec::new()) }
        }
    }

    #[async_trait]
    impl ApplyPort for Apply {
        async fn project_version(&self) -> Result<u64, AiJobsError> {
            Ok(self.version.load(Ordering::SeqCst))
        }
        async fn apply(&self, _inputs: &BTreeMap<String, String>, expected_version: u64) -> Result<ApplyOutcome, AiJobsError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut expected) = self.expected.lock() {
                expected.push(expected_version);
            }
            Ok(ApplyOutcome { undo_steps: self.undo_steps })
        }
    }

    struct Approval {
        decision: ApprovalDecision,
        requests: Mutex<Vec<ApprovalRequest>>,
    }

    #[async_trait]
    impl ApprovalPort for Approval {
        async fn request_review(&self, request: &ApprovalRequest) -> Result<ApprovalStatus, AiJobsError> {
            if let Ok(mut requests) = self.requests.lock() {
                requests.push(request.clone());
            }
            Ok(ApprovalStatus::PendingReview)
        }
        async fn decision(&self, _task_id: &str, _version: u32, _deadline_ms: u64, _cancel: &CancellationToken) -> ApprovalDecision {
            self.decision
        }
    }

    fn node(id: &str, stage: ChainStage, deps: &[&str]) -> PlanNode {
        PlanNode { id: id.into(), capability: "align.english".into(), stage, depends_on: deps.iter().map(|d| (*d).to_owned()).collect(), chunk: None }
    }

    fn full_plan() -> AiPlan {
        AiPlan {
            nodes: vec![
                node("a", ChainStage::Analysis, &[]),
                node("p", ChainStage::Proposal, &["a"]),
                node("v", ChainStage::Preview, &["p"]),
                node("x", ChainStage::Apply, &["v"]),
            ],
        }
    }

    fn input(base: Option<u64>) -> PlanRunInput<'static> {
        PlanRunInput { task_id: "task-1", done: BTreeMap::new(), base_version: base, deadline_ms: 1_000 }
    }

    async fn run(
        plan: &AiPlan,
        input: PlanRunInput<'_>,
        executor: &Executor,
        apply: &Apply,
        approval: Option<&dyn ApprovalPort>,
    ) -> (Result<PlanOutcome, AiJobsError>, Journal) {
        let mut journal = Journal::default();
        let mut chain = AuditChain::new();
        let cancel = CancellationToken::new();
        let result = run_plan(plan, input, executor, apply, approval, &mut journal, &mut chain, &cancel).await;
        (result, journal)
    }

    fn actions(journal: &Journal) -> Vec<String> {
        journal.audit.iter().filter_map(|e| e.get("action").and_then(Value::as_str).map(str::to_owned)).collect()
    }

    fn code(result: Result<PlanOutcome, AiJobsError>) -> &'static str {
        result.err().map_or("OK", |e| e.code())
    }

    // AC-17: every chain step is an audit event, and the events form a hash chain.
    #[tokio::test]
    async fn every_node_and_the_apply_is_an_audit_event_in_a_hash_chain() {
        let executor = Executor::default();
        let apply = Apply::at(7);
        let (result, journal) = run(&full_plan(), input(Some(7)), &executor, &apply, None).await;
        let Ok(PlanOutcome::Completed { assets, applied, base_version }) = result else { panic!("not completed") };
        assert!(applied);
        assert_eq!(base_version, 7);
        assert_eq!(assets.len(), 3);
        assert_eq!(actions(&journal), ["ai.job.node", "ai.job.node", "ai.job.node", "ai.job.apply"]);
        let mut prev = cfa4_audit::to_hex(&cfa4_audit::GENESIS_PREV_HASH);
        for event in &journal.audit {
            assert_eq!(event.get("prev_hash").and_then(Value::as_str), Some(prev.as_str()));
            prev = event.get("hash").and_then(Value::as_str).unwrap().to_owned();
        }
        assert_eq!(apply.calls.load(Ordering::SeqCst), 1);
    }

    // AC-18: a project that changed since the plan was made is never written.
    #[tokio::test]
    async fn a_changed_project_without_approval_is_stale_and_nothing_is_written() {
        let executor = Executor::default();
        let apply = Apply::at(8);
        let (result, journal) = run(&full_plan(), input(Some(7)), &executor, &apply, None).await;
        let Ok(PlanOutcome::Stale { base_version, current_version, assets }) = result else { panic!("not stale") };
        assert_eq!((base_version, current_version, assets.len()), (7, 8, 3));
        assert_eq!(apply.calls.load(Ordering::SeqCst), 0);
        assert_eq!(actions(&journal).last().map(String::as_str), Some("ai.job.apply.stale"));
    }

    #[tokio::test]
    async fn a_changed_project_applies_only_after_a_person_approves() {
        let executor = Executor::default();
        let apply = Apply::at(8);
        let approval = Approval { decision: ApprovalDecision::Approved, requests: Mutex::new(Vec::new()) };
        let (result, journal) = run(&full_plan(), input(Some(7)), &executor, &apply, Some(&approval)).await;
        assert!(matches!(result, Ok(PlanOutcome::Completed { applied: true, .. })));
        assert_eq!(apply.expected.lock().unwrap().as_slice(), [8]);
        assert_eq!(approval.requests.lock().unwrap().first().map(|r| r.tool.as_str()), Some("ai.apply"));
        assert!(actions(&journal).contains(&"ai.job.apply.approval".to_owned()));
    }

    #[tokio::test]
    async fn a_rejected_or_expired_approval_writes_nothing() {
        for (decision, expected) in [(ApprovalDecision::Rejected, "AIJOB_APPROVAL_REJECTED"), (ApprovalDecision::Expired, "AIJOB_APPROVAL_EXPIRED")] {
            let executor = Executor::default();
            let apply = Apply::at(8);
            let approval = Approval { decision, requests: Mutex::new(Vec::new()) };
            let (result, _) = run(&full_plan(), input(Some(7)), &executor, &apply, Some(&approval)).await;
            assert_eq!(code(result), expected);
            assert_eq!(apply.calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn a_cancelled_approval_ends_cancelled_without_writing() {
        let executor = Executor::default();
        let apply = Apply::at(8);
        let approval = Approval { decision: ApprovalDecision::Cancelled, requests: Mutex::new(Vec::new()) };
        let (result, _) = run(&full_plan(), input(Some(7)), &executor, &apply, Some(&approval)).await;
        assert!(matches!(result, Ok(PlanOutcome::Cancelled { finished: 3 })));
        assert_eq!(apply.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_base_version_is_read_from_the_port_when_not_given() {
        let executor = Executor::default();
        let apply = Apply::at(5);
        let (result, _) = run(&full_plan(), input(None), &executor, &apply, None).await;
        assert!(matches!(result, Ok(PlanOutcome::Completed { applied: true, base_version: 5, .. })));
        assert_eq!(apply.expected.lock().unwrap().as_slice(), [5]);
    }

    // AC-19: the Apply is exactly one undo step.
    #[tokio::test]
    async fn the_apply_must_be_exactly_one_undo_step() {
        for steps in [0u32, 2] {
            let executor = Executor::default();
            let mut apply = Apply::at(1);
            apply.undo_steps = steps;
            let (result, journal) = run(&full_plan(), input(Some(1)), &executor, &apply, None).await;
            assert_eq!(code(result), "AIJOB_APPLY_UNDO_STEPS");
            assert!(!actions(&journal).contains(&"ai.job.apply".to_owned()));
        }
    }

    #[tokio::test]
    async fn a_plan_without_an_apply_node_completes_without_applying() {
        let plan = AiPlan { nodes: full_plan().nodes.into_iter().filter(|n| n.stage != ChainStage::Apply).collect() };
        let executor = Executor::default();
        let apply = Apply::at(1);
        let (result, _) = run(&plan, input(Some(1)), &executor, &apply, None).await;
        assert!(matches!(result, Ok(PlanOutcome::Completed { applied: false, .. })));
        assert_eq!(apply.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_resumed_run_skips_the_finished_nodes() {
        let executor = Executor::default();
        let apply = Apply::at(1);
        let mut input = input(Some(1));
        input.done.insert("a".into(), "asset:a".into());
        let (result, _) = run(&full_plan(), input, &executor, &apply, None).await;
        assert!(result.is_ok());
        assert_eq!(executor.ran.lock().unwrap().as_slice(), ["p", "v"]);
    }

    #[tokio::test]
    async fn a_failed_node_ends_the_run_before_the_apply() {
        let executor = Executor { fail_on: Some("p"), ..Executor::default() };
        let apply = Apply::at(1);
        let (result, journal) = run(&full_plan(), input(Some(1)), &executor, &apply, None).await;
        assert!(result.is_err());
        assert_eq!(apply.calls.load(Ordering::SeqCst), 0);
        assert_eq!(actions(&journal), ["ai.job.node", "ai.job.node.failed"]);
    }

    #[tokio::test]
    async fn a_hostile_asset_reference_is_refused() {
        let executor = Executor { bad_ref_on: Some("a"), ..Executor::default() };
        let apply = Apply::at(1);
        let (result, _) = run(&full_plan(), input(Some(1)), &executor, &apply, None).await;
        assert_eq!(code(result), "AIJOB_ASSET_REF");
        let mut resumed = input(Some(1));
        resumed.done.insert("a".into(), "bad\nref".into());
        let (result, _) = run(&full_plan(), resumed, &Executor::default(), &apply, None).await;
        assert_eq!(code(result), "AIJOB_ASSET_REF");
    }

    #[tokio::test]
    async fn a_cancelled_run_stops_before_the_next_node() {
        let executor = Executor::default();
        let apply = Apply::at(1);
        let mut journal = Journal::default();
        let mut chain = AuditChain::new();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let result = run_plan(&full_plan(), input(Some(1)), &executor, &apply, None, &mut journal, &mut chain, &cancel).await;
        assert!(matches!(result, Ok(PlanOutcome::Cancelled { finished: 0 })));
        assert!(executor.ran.lock().unwrap().is_empty());
    }

    #[test]
    fn the_order_follows_the_dependencies_and_puts_the_apply_last() {
        let plan = AiPlan {
            nodes: vec![
                node("x", ChainStage::Apply, &["v"]),
                node("v", ChainStage::Preview, &["p"]),
                node("p", ChainStage::Proposal, &["a", "b"]),
                node("b", ChainStage::Analysis, &[]),
                node("a", ChainStage::Analysis, &[]),
            ],
        };
        let ids: Vec<&str> = plan.order().unwrap().into_iter().map(|i| plan.nodes[i].id.as_str()).collect();
        assert_eq!(ids, ["b", "a", "p", "v", "x"]);
    }

    fn invalid(plan: &AiPlan) -> &'static str {
        plan.validate().err().map_or("OK", |e| e.code())
    }

    #[test]
    fn a_valid_plan_validates() {
        assert!(full_plan().validate().is_ok());
    }

    #[test]
    fn bad_plans_are_refused() {
        let mut cycle = full_plan();
        cycle.nodes[0].depends_on = vec!["p".into()];
        assert_eq!(invalid(&cycle), "AIJOB_PLAN_INVALID"); // dependency on a later stage

        let mut same_stage_cycle = AiPlan { nodes: vec![node("a", ChainStage::Analysis, &["b"]), node("b", ChainStage::Analysis, &["a"])] };
        assert_eq!(invalid(&same_stage_cycle), "AIJOB_PLAN_CYCLE");
        same_stage_cycle.nodes[1].depends_on.clear();
        assert_eq!(invalid(&same_stage_cycle), "OK");

        assert_eq!(invalid(&AiPlan { nodes: vec![] }), "AIJOB_PLAN_INVALID");
        assert_eq!(invalid(&AiPlan { nodes: vec![node("a", ChainStage::Analysis, &["a"])] }), "AIJOB_PLAN_INVALID");
        assert_eq!(invalid(&AiPlan { nodes: vec![node("a", ChainStage::Analysis, &["zz"])] }), "AIJOB_PLAN_INVALID");
        assert_eq!(invalid(&AiPlan { nodes: vec![node("a", ChainStage::Analysis, &[]), node("a", ChainStage::Analysis, &[])] }), "AIJOB_PLAN_INVALID");
        assert_eq!(invalid(&AiPlan { nodes: vec![node("a", ChainStage::Analysis, &[]), node("b", ChainStage::Analysis, &["a", "a"])] }), "AIJOB_PLAN_INVALID");
        assert_eq!(invalid(&AiPlan { nodes: vec![node("", ChainStage::Analysis, &[])] }), "AIJOB_PLAN_INVALID");

        let mut two_applies = full_plan();
        two_applies.nodes.push(node("y", ChainStage::Apply, &["v"]));
        assert_eq!(invalid(&two_applies), "AIJOB_PLAN_INVALID");

        let preview_without_proposal = AiPlan { nodes: vec![node("a", ChainStage::Analysis, &[]), node("v", ChainStage::Preview, &["a"])] };
        assert_eq!(invalid(&preview_without_proposal), "AIJOB_PLAN_INVALID");

        let apply_without_preview =
            AiPlan { nodes: vec![node("a", ChainStage::Analysis, &[]), node("p", ChainStage::Proposal, &["a"]), node("x", ChainStage::Apply, &["p"])] };
        assert_eq!(invalid(&apply_without_preview), "AIJOB_PLAN_INVALID");
    }

    #[test]
    fn chunks_are_bounded_and_the_apply_is_never_chunked() {
        for (index, count) in [(0, 0), (1, 1), (0, MAX_CHUNKS + 1)] {
            let mut plan = full_plan();
            plan.nodes[0].chunk = Some(Chunk { index, count });
            assert_eq!(invalid(&plan), "AIJOB_PLAN_INVALID");
        }
        let mut plan = full_plan();
        plan.nodes[0].chunk = Some(Chunk { index: 1, count: 3 });
        assert_eq!(invalid(&plan), "OK");
        plan.nodes[3].chunk = Some(Chunk { index: 0, count: 1 });
        assert_eq!(invalid(&plan), "AIJOB_PLAN_INVALID");
    }

    #[test]
    fn hostile_sizes_are_refused() {
        let nodes: Vec<PlanNode> = (0..=MAX_PLAN_NODES).map(|i| node(&format!("n{i}"), ChainStage::Analysis, &[])).collect();
        assert_eq!(invalid(&AiPlan { nodes }), "AIJOB_PLAN_TOO_LARGE");
        let many: Vec<String> = (0..=MAX_DEPENDENCIES).map(|i| format!("d{i}")).collect();
        let mut nodes: Vec<PlanNode> = many.iter().map(|id| node(id, ChainStage::Analysis, &[])).collect();
        nodes.push(PlanNode { depends_on: many, ..node("z", ChainStage::Analysis, &[]) });
        assert_eq!(invalid(&AiPlan { nodes }), "AIJOB_PLAN_INVALID");
        let big = " ".repeat(MAX_PLAN_BYTES + 1);
        assert_eq!(AiPlan::from_json(&big).err().map(|e| e.code()), Some("AIJOB_PLAN_TOO_LARGE"));
    }

    #[test]
    fn json_plans_are_parsed_strictly() {
        let text = r#"{"nodes":[{"id":"a","capability":"align.english","stage":"analysis"},{"id":"p","capability":"align.english","stage":"proposal","dependsOn":["a"],"chunk":{"index":0,"count":2}}]}"#;
        assert!(AiPlan::from_json(text).is_ok());
        for bad in [
            "",
            "[]",
            r#"{"nodes":[],"extra":1}"#,
            r#"{"nodes":[{"id":"a","capability":"x","stage":"nope"}]}"#,
            r#"{"nodes":[{"id":"a","capability":"x","stage":"analysis","unknown":1}]}"#,
        ] {
            assert!(AiPlan::from_json(bad).is_err(), "{bad}");
        }
    }
}

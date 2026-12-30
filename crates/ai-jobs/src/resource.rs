//! Resources of an AI job: the out-of-memory ladder, the device, the CPU path (J12;
//! CFA4-AI-UTEMTERV 12.5; ADR-0008 §3; OpenSet-LLM-002 4.8; AC-23, AC-24).
//!
//! The crate invents no resource manager: the VRAM bookkeeping per GPU is the `cfa4-tasks`
//! `Manager`'s. This module only names the device in the request ([`gpu_request`]) and decides
//! what to do when a run does not fit or the GPU is busy. **Nothing here changes silently.**
//!
//! - [`OomLadder`] / [`run_with_ladder`]: when an attempt runs out of memory, the next step of the
//!   ladder is tried. Steps that do not change the result (smaller batch, tiling with overlap,
//!   chunking, offloading part of the model to RAM) are **automatic**; steps that change the result
//!   (lower precision, lower resolution, another runner or model) **ask a person** through the
//!   approval port (AC-23). Every applied step is an audit event; a ladder that runs out ends with
//!   `AIJOB_OOM_EXHAUSTED`.
//!   Every step is a **fallback decision** (CFA4-NVIDIA-ADAPTIVE-INFERENCE-001 NAI-1, G10): the new
//!   plan is evaluated again before the step is offered or applied ([`LadderRunner::replan`]), a
//!   step whose plan cannot run is skipped with its reason, and the audit event says what changes,
//!   why, whether the result changes, who decided and which plan is now valid.
//! - [`decide_cpu_path`]: when the GPU is busy and the manifest proves a CPU path, the job waits
//!   silently up to a threshold (2 minutes, configurable), then a card is shown or, if the person
//!   allowed it for this capability, the switch is made **with a notice**. No decision switches
//!   without a notice (AC-24); the CPU run is a separate process, started by the caller.

use std::time::Duration;

use async_trait::async_trait;
use cfa4_tasks::GpuRequest;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::approval::{ApprovalDecision, ApprovalPort, ApprovalRequest, ApprovalStatus};
use crate::audit::AuditChain;
use crate::chain::emit;
use crate::class::JobProfile;
use crate::error::AiJobsError;
use crate::store::JobJournal;

/// Longest device id.
pub const MAX_DEVICE_ID: usize = 64;
/// Most steps one ladder may have.
pub const MAX_LADDER_STEPS: usize = 16;
/// Default wait for a busy GPU before the CPU path is offered (OpenSet-LLM-002 4.8).
pub const DEFAULT_GPU_WAIT: Duration = Duration::from_secs(120);
/// Longest configurable wait.
pub const MAX_GPU_WAIT: Duration = Duration::from_secs(3600);

/// One step of the out-of-memory ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LadderStep {
    /// A smaller batch. The result is the same.
    SmallerBatch,
    /// Tiles with overlap. The result is the same.
    TileWithOverlap,
    /// The work split in time (see the plan chunks). The result is the same.
    Chunk,
    /// Part of the model offloaded to RAM. The result is the same, only slower.
    OffloadToRam,
    /// A lower numeric precision. **Changes the result.**
    LowerPrecision,
    /// A lower resolution. **Changes the result.**
    LowerResolution,
    /// Another runner. **Changes the result.**
    OtherRunner,
    /// Another model. **Changes the result.**
    OtherModel,
}

impl LadderStep {
    /// True for a step that changes the result: it needs a person's approval (AC-23).
    pub fn needs_approval(self) -> bool {
        matches!(self, Self::LowerPrecision | Self::LowerResolution | Self::OtherRunner | Self::OtherModel)
    }

    /// The stable name in the audit chain.
    pub fn name(self) -> &'static str {
        match self {
            Self::SmallerBatch => "smaller_batch",
            Self::TileWithOverlap => "tile_with_overlap",
            Self::Chunk => "chunk",
            Self::OffloadToRam => "offload_to_ram",
            Self::LowerPrecision => "lower_precision",
            Self::LowerResolution => "lower_resolution",
            Self::OtherRunner => "other_runner",
            Self::OtherModel => "other_model",
        }
    }
}

/// The steps of one job's ladder, in the order they are tried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OomLadder {
    steps: Vec<LadderStep>,
}

impl OomLadder {
    /// The default ladder: the automatic steps first, then the ones that ask.
    pub fn standard() -> Self {
        Self {
            steps: vec![
                LadderStep::SmallerBatch,
                LadderStep::TileWithOverlap,
                LadderStep::Chunk,
                LadderStep::OffloadToRam,
                LadderStep::LowerPrecision,
                LadderStep::LowerResolution,
                LadderStep::OtherRunner,
                LadderStep::OtherModel,
            ],
        }
    }

    /// A custom ladder. Refused: too many steps, a repeated step, or a step that asks placed
    /// before one that does not (the result-preserving steps always come first).
    pub fn new(steps: Vec<LadderStep>) -> Result<Self, AiJobsError> {
        if steps.len() > MAX_LADDER_STEPS {
            return Err(AiJobsError::ResourceSetting("the ladder has too many steps"));
        }
        let mut asked = false;
        for (i, step) in steps.iter().enumerate() {
            if steps.iter().take(i).any(|s| s == step) {
                return Err(AiJobsError::ResourceSetting("a ladder step is repeated"));
            }
            if step.needs_approval() {
                asked = true;
            } else if asked {
                return Err(AiJobsError::ResourceSetting("an automatic step comes after a step that asks"));
            }
        }
        Ok(Self { steps })
    }

    /// The steps, in order.
    pub fn steps(&self) -> &[LadderStep] {
        &self.steps
    }
}

/// How one attempt ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attempt {
    /// The attempt finished; the asset reference it produced.
    Done(String),
    /// The attempt ran out of memory (VRAM or RAM).
    OutOfMemory,
}

/// Longest plan id and longest reason a [`Replan`] may carry.
pub const MAX_PLAN_TEXT: usize = 256;

/// The evaluation of the plan a fallback would lead to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replan {
    /// The new plan can run; `plan` identifies it.
    Ready {
        /// The id of the evaluated execution plan.
        plan: String,
    },
    /// The new plan cannot run (not compatible, not validated, not installed …).
    Unavailable {
        /// Why, for the audit chain and the person.
        reason: String,
    },
}

/// One applied fallback: what changed, why, and which plan is now valid.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackDecision {
    /// What changes.
    pub step: LadderStep,
    /// True when the result differs from the original plan's.
    pub changes_result: bool,
    /// True when a person had to agree (and did).
    pub approval_required: bool,
    /// The evaluated plan that is valid after this step.
    pub plan: String,
}

/// Runs one attempt with the ladder steps applied so far.
#[async_trait]
pub trait LadderRunner: Send + Sync {
    /// Runs the job with `applied` steps in effect. A failure other than out-of-memory is an
    /// error and ends the run.
    async fn attempt(&self, applied: &[LadderStep]) -> Result<Attempt, AiJobsError>;

    /// Evaluates the plan with `applied` in effect (compatibility, licence, validation, memory),
    /// without running it. Called before every step, so a fallback is never applied unchecked.
    async fn replan(&self, applied: &[LadderStep]) -> Result<Replan, AiJobsError>;
}

/// How a ladder run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LadderOutcome {
    /// The job finished, with these steps applied.
    Done {
        /// The asset reference.
        asset: String,
        /// The steps applied, in order.
        applied: Vec<LadderStep>,
        /// The decision behind each applied step, in the same order.
        decisions: Vec<FallbackDecision>,
    },
    /// The run was cancelled (before an attempt, or while a person was deciding).
    Cancelled {
        /// The steps applied before the cancel.
        applied: Vec<LadderStep>,
    },
}

/// Runs the job, climbing the ladder on every out-of-memory result.
///
/// A step that changes the result is applied only after a person approves it through `approval`
/// (AC-23); without an approval port such a step is `AIJOB_APPROVAL_REQUIRED`. Every applied step
/// is an `ai.job.ladder` audit event. `deadline_ms` bounds a person's decision.
#[allow(clippy::too_many_arguments)]
pub async fn run_with_ladder(
    ladder: &OomLadder,
    task_id: &str,
    runner: &dyn LadderRunner,
    approval: Option<&dyn ApprovalPort>,
    deadline_ms: u64,
    journal: &mut dyn JobJournal,
    chain: &mut AuditChain,
    cancel: &CancellationToken,
) -> Result<LadderOutcome, AiJobsError> {
    let mut applied: Vec<LadderStep> = Vec::new();
    let mut decisions: Vec<FallbackDecision> = Vec::new();
    let mut next = 0usize;
    loop {
        if cancel.is_cancelled() {
            return Ok(LadderOutcome::Cancelled { applied });
        }
        match runner.attempt(&applied).await? {
            Attempt::Done(asset) => return Ok(LadderOutcome::Done { asset, applied, decisions }),
            Attempt::OutOfMemory => {}
        }
        // The next step whose new plan can run; the others are skipped with their reason.
        let (step, version, plan) = loop {
            let Some(&step) = ladder.steps.get(next) else {
                emit(chain, journal, "ai.job.ladder.exhausted", json!({"task_id": task_id, "steps": applied.len()}))?;
                return Err(AiJobsError::OomExhausted);
            };
            next = next.saturating_add(1);
            let mut candidate = applied.clone();
            candidate.push(step);
            match runner.replan(&candidate).await? {
                Replan::Ready { plan } => break (step, u32::try_from(next).unwrap_or(u32::MAX), checked_text(plan, "a plan id")?),
                Replan::Unavailable { reason } => {
                    let reason = checked_text(reason, "a fallback reason")?;
                    emit(chain, journal, "ai.job.ladder.unavailable", json!({"task_id": task_id, "step": step.name(), "reason": reason}))?;
                }
            }
        };
        let mut decision = "automatic";
        if step.needs_approval() {
            let Some(port) = approval else {
                emit(chain, journal, "ai.job.ladder.refused", json!({"task_id": task_id, "step": step.name(), "reason": "no_approval_port"}))?;
                return Err(AiJobsError::ApprovalRequired(format!("the ladder step {} changes the result", step.name())));
            };
            let request = ApprovalRequest {
                task_id: format!("{task_id}-ladder"),
                version,
                tool: "ai.ladder".to_owned(),
                input: json!({"step": step.name(), "plan": plan, "applied": applied.iter().map(|s| s.name()).collect::<Vec<_>>()}),
            };
            let answer = match port.request_review(&request).await? {
                ApprovalStatus::Approved => ApprovalDecision::Approved,
                _ => port.decision(&request.task_id, version, deadline_ms, cancel).await,
            };
            decision = answer.name();
            emit(chain, journal, "ai.job.ladder.approval", json!({"task_id": task_id, "step": step.name(), "decision": answer.name()}))?;
            match answer {
                ApprovalDecision::Approved => {}
                ApprovalDecision::Rejected => return Err(AiJobsError::ApprovalRejected),
                ApprovalDecision::Expired => return Err(AiJobsError::ApprovalExpired),
                ApprovalDecision::Cancelled => return Ok(LadderOutcome::Cancelled { applied }),
            }
        }
        let fallback = FallbackDecision { step, changes_result: step.needs_approval(), approval_required: step.needs_approval(), plan };
        emit(
            chain,
            journal,
            "ai.job.ladder",
            json!({
                "task_id": task_id, "step": step.name(), "position": version.saturating_sub(1), "decision": decision,
                "cause": "out_of_memory", "changes_result": fallback.changes_result, "plan": fallback.plan,
            }),
        )?;
        applied.push(step);
        decisions.push(fallback);
    }
}

/// A plan id or reason from the runner: not empty, bounded, no control characters.
fn checked_text(text: String, what: &'static str) -> Result<String, AiJobsError> {
    if text.trim().is_empty() || text.len() > MAX_PLAN_TEXT || text.chars().any(char::is_control) {
        return Err(AiJobsError::ResourceSetting(what));
    }
    Ok(text)
}

/// A GPU the job is bound to (the render node or device id, as `cfa4-tasks` names it).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(String);

impl DeviceId {
    /// A valid device id, or `AIJOB_RESOURCE_SETTING`.
    pub fn new(id: &str) -> Result<Self, AiJobsError> {
        if !id.is_empty() && id.len() <= MAX_DEVICE_ID && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':')) {
            Ok(Self(id.to_owned()))
        } else {
            Err(AiJobsError::ResourceSetting("the device id is empty, too long or not a valid name"))
        }
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The GPU request of `profile`, bound to `device`: the `cfa4-tasks` `Manager` keeps the VRAM
/// ledger per GPU, this only names the device in the request. `None` for a CPU-only profile.
pub fn gpu_request(profile: &JobProfile, device: Option<&DeviceId>) -> Option<GpuRequest> {
    profile.vram_bytes.map(|vram_bytes| GpuRequest { vram_bytes, node: device.map(|d| d.as_str().to_owned()), vendor: profile.vendor, exclusive: false })
}

/// What the person set for one capability when the GPU is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuSetting {
    /// Ask with a card once the wait is over (the default).
    Ask,
    /// The person allowed the CPU path for this capability: switch after the wait, with a notice.
    Allow,
    /// Never use the CPU path: keep waiting for the GPU.
    Never,
}

/// The CPU-path policy of one capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuPolicy {
    /// What the person set.
    pub setting: CpuSetting,
    /// How long a busy GPU is waited for before the card or the switch.
    pub wait: Duration,
}

impl CpuPolicy {
    /// A policy; the wait is at most [`MAX_GPU_WAIT`].
    pub fn new(setting: CpuSetting, wait: Duration) -> Result<Self, AiJobsError> {
        if wait > MAX_GPU_WAIT {
            return Err(AiJobsError::ResourceSetting("the GPU wait is longer than one hour"));
        }
        Ok(Self { setting, wait })
    }
}

impl Default for CpuPolicy {
    fn default() -> Self {
        Self { setting: CpuSetting::Ask, wait: DEFAULT_GPU_WAIT }
    }
}

/// What to do with a job whose GPU is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuDecision {
    /// The GPU is free: run on it.
    UseGpu,
    /// Wait for the GPU, silently: inside the wait, or the person never wants the CPU path.
    KeepWaiting,
    /// The wait is over and the manifest proves a CPU path: show the card, switch only if the
    /// person agrees.
    AskPerson,
    /// The person allowed the CPU path: switch, **and tell the person** (a notice, an audit event).
    SwitchWithNotice,
    /// The manifest does not prove a CPU path for this capability: there is none to offer.
    NoCpuPath,
}

/// Decides what to do with a job when the GPU has been busy for `busy_for`. `cpu_path_verified` is
/// true only when the manifest proves a CPU path. The switch is never silent: the only decision
/// that switches without asking is [`CpuDecision::SwitchWithNotice`].
pub fn decide_cpu_path(policy: CpuPolicy, cpu_path_verified: bool, gpu_busy: bool, busy_for: Duration) -> CpuDecision {
    if !gpu_busy {
        return CpuDecision::UseGpu;
    }
    if !cpu_path_verified {
        return CpuDecision::NoCpuPath;
    }
    if busy_for < policy.wait {
        return CpuDecision::KeepWaiting;
    }
    match policy.setting {
        CpuSetting::Ask => CpuDecision::AskPerson,
        CpuSetting::Allow => CpuDecision::SwitchWithNotice,
        CpuSetting::Never => CpuDecision::KeepWaiting,
    }
}

/// Puts a CPU-path decision in the audit chain. Every decision that asks or switches is recorded
/// (AC-24); the caller shows the card or the notice.
pub fn record_cpu_decision(
    decision: CpuDecision,
    task_id: &str,
    capability: &str,
    journal: &mut dyn JobJournal,
    chain: &mut AuditChain,
) -> Result<(), AiJobsError> {
    let action = match decision {
        CpuDecision::AskPerson => "ai.job.cpu_path.ask",
        CpuDecision::SwitchWithNotice => "ai.job.cpu_path.switch",
        CpuDecision::NoCpuPath => "ai.job.cpu_path.none",
        CpuDecision::UseGpu | CpuDecision::KeepWaiting => return Ok(()),
    };
    emit(chain, journal, action, json!({"task_id": task_id, "capability": capability}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use serde_json::Value;

    use crate::class::JobClass;
    use crate::step::Step;
    use crate::store::Checkpoint;

    #[derive(Default)]
    struct Journal {
        audit: Vec<Value>,
    }

    impl JobJournal for Journal {
        fn checkpoint(&mut self, _c: &Checkpoint) {}
        fn step(&mut self, _s: &Step) {}
        fn audit(&mut self, event: &Value) {
            self.audit.push(event.clone());
        }
    }

    fn actions(j: &Journal) -> Vec<String> {
        j.audit.iter().filter_map(|e| e.get("action").and_then(Value::as_str).map(str::to_owned)).collect()
    }

    /// Runs out of memory until `fits_after` steps are applied.
    struct Runner {
        fits_after: usize,
        seen: Mutex<Vec<Vec<LadderStep>>>,
        unavailable: Vec<LadderStep>,
    }

    #[async_trait]
    impl LadderRunner for Runner {
        async fn attempt(&self, applied: &[LadderStep]) -> Result<Attempt, AiJobsError> {
            self.seen.lock().unwrap().push(applied.to_vec());
            if applied.len() >= self.fits_after { Ok(Attempt::Done("asset:x".into())) } else { Ok(Attempt::OutOfMemory) }
        }
        async fn replan(&self, applied: &[LadderStep]) -> Result<Replan, AiJobsError> {
            Ok(match applied.last() {
                Some(s) if self.unavailable.contains(s) => Replan::Unavailable { reason: "not validated".into() },
                _ => Replan::Ready { plan: format!("plan-{}", applied.len()) },
            })
        }
    }

    struct Approval {
        decision: ApprovalDecision,
        asked: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl ApprovalPort for Approval {
        async fn request_review(&self, request: &ApprovalRequest) -> Result<ApprovalStatus, AiJobsError> {
            self.asked.lock().unwrap().push(request.input.get("step").and_then(Value::as_str).unwrap_or("").to_owned());
            Ok(ApprovalStatus::PendingReview)
        }
        async fn decision(&self, _t: &str, _v: u32, _d: u64, _c: &CancellationToken) -> ApprovalDecision {
            self.decision
        }
    }

    async fn climb(fits_after: usize, approval: Option<&dyn ApprovalPort>) -> (Result<LadderOutcome, AiJobsError>, Journal, Runner) {
        let runner = Runner { fits_after, seen: Mutex::new(Vec::new()), unavailable: Vec::new() };
        let mut journal = Journal::default();
        let mut chain = AuditChain::new();
        let result = run_with_ladder(&OomLadder::standard(), "t1", &runner, approval, 1000, &mut journal, &mut chain, &CancellationToken::new()).await;
        (result, journal, runner)
    }

    #[tokio::test]
    async fn the_automatic_steps_need_no_person_and_are_audited() {
        let (result, journal, _) = climb(2, None).await;
        let Ok(LadderOutcome::Done { applied, .. }) = result else { panic!("not done") };
        assert_eq!(applied, [LadderStep::SmallerBatch, LadderStep::TileWithOverlap]);
        assert_eq!(actions(&journal), ["ai.job.ladder", "ai.job.ladder"]);
    }

    // AC-23: a result-changing step is never applied without approval.
    #[tokio::test]
    async fn a_result_changing_step_is_never_applied_without_approval() {
        let (result, journal, runner) = climb(5, None).await;
        assert_eq!(result.unwrap_err().code(), "AIJOB_APPROVAL_REQUIRED");
        assert!(runner.seen.lock().unwrap().iter().all(|applied| !applied.iter().any(|s| s.needs_approval())));
        assert_eq!(actions(&journal).last().map(String::as_str), Some("ai.job.ladder.refused"));
    }

    #[tokio::test]
    async fn an_approved_step_is_applied_and_a_rejected_one_is_not() {
        let yes = Approval { decision: ApprovalDecision::Approved, asked: Mutex::new(Vec::new()) };
        let (result, journal, _) = climb(5, Some(&yes)).await;
        let Ok(LadderOutcome::Done { applied, .. }) = result else { panic!("not done") };
        assert_eq!(applied.last(), Some(&LadderStep::LowerPrecision));
        assert_eq!(yes.asked.lock().unwrap().as_slice(), ["lower_precision"]);
        assert!(actions(&journal).contains(&"ai.job.ladder.approval".to_owned()));

        for (decision, code) in [(ApprovalDecision::Rejected, "AIJOB_APPROVAL_REJECTED"), (ApprovalDecision::Expired, "AIJOB_APPROVAL_EXPIRED")] {
            let no = Approval { decision, asked: Mutex::new(Vec::new()) };
            let (result, _, runner) = climb(5, Some(&no)).await;
            assert_eq!(result.unwrap_err().code(), code);
            assert!(runner.seen.lock().unwrap().iter().all(|a| !a.contains(&LadderStep::LowerPrecision)));
        }
        let cancelled = Approval { decision: ApprovalDecision::Cancelled, asked: Mutex::new(Vec::new()) };
        let (result, _, _) = climb(5, Some(&cancelled)).await;
        assert!(matches!(result, Ok(LadderOutcome::Cancelled { .. })));
    }

    #[tokio::test]
    async fn a_ladder_that_runs_out_ends_exhausted_and_a_fit_needs_no_step() {
        let yes = Approval { decision: ApprovalDecision::Approved, asked: Mutex::new(Vec::new()) };
        let (result, journal, _) = climb(99, Some(&yes)).await;
        assert_eq!(result.unwrap_err().code(), "AIJOB_OOM_EXHAUSTED");
        assert_eq!(actions(&journal).last().map(String::as_str), Some("ai.job.ladder.exhausted"));
        let (result, journal, _) = climb(0, None).await;
        assert!(matches!(result, Ok(LadderOutcome::Done { ref applied, .. }) if applied.is_empty()));
        assert!(journal.audit.is_empty());
    }

    // G10: every fallback is evaluated again, and says what changed and which plan is valid.
    #[tokio::test]
    async fn a_step_whose_plan_cannot_run_is_skipped_and_never_offered() {
        let yes = Approval { decision: ApprovalDecision::Approved, asked: Mutex::new(Vec::new()) };
        let runner = Runner { fits_after: 5, seen: Mutex::new(Vec::new()), unavailable: vec![LadderStep::TileWithOverlap, LadderStep::LowerPrecision] };
        let (mut journal, mut chain) = (Journal::default(), AuditChain::new());
        let result = run_with_ladder(&OomLadder::standard(), "t", &runner, Some(&yes), 1, &mut journal, &mut chain, &CancellationToken::new()).await;
        let Ok(LadderOutcome::Done { applied, decisions, .. }) = result else { panic!("not done") };
        assert_eq!(applied, [LadderStep::SmallerBatch, LadderStep::Chunk, LadderStep::OffloadToRam, LadderStep::LowerResolution, LadderStep::OtherRunner]);
        assert_eq!(yes.asked.lock().unwrap().as_slice(), ["lower_resolution", "other_runner"]);
        assert_eq!(actions(&journal).iter().filter(|a| *a == "ai.job.ladder.unavailable").count(), 2);
        let steps: Vec<_> = decisions.iter().map(|d| d.step).collect();
        assert_eq!(steps, applied);
        let last = decisions.last().unwrap();
        assert!(last.changes_result && last.approval_required && last.plan == "plan-5");
        assert!(!decisions[0].changes_result);
    }

    #[test]
    fn a_runner_text_is_bounded() {
        assert!(checked_text("plan-1".into(), "a plan id").is_ok());
        for bad in [String::new(), " ".into(), "a\nb".into(), "x".repeat(MAX_PLAN_TEXT + 1)] {
            assert!(checked_text(bad, "a plan id").is_err());
        }
    }

    #[tokio::test]
    async fn a_cancel_stops_before_the_next_attempt() {
        let runner = Runner { fits_after: 9, seen: Mutex::new(Vec::new()), unavailable: Vec::new() };
        let (mut journal, mut chain, cancel) = (Journal::default(), AuditChain::new(), CancellationToken::new());
        cancel.cancel();
        let result = run_with_ladder(&OomLadder::standard(), "t", &runner, None, 1, &mut journal, &mut chain, &cancel).await;
        assert!(matches!(result, Ok(LadderOutcome::Cancelled { .. })));
        assert!(runner.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn the_ladder_order_is_checked() {
        assert!(OomLadder::new(vec![LadderStep::Chunk, LadderStep::LowerPrecision]).is_ok());
        assert_eq!(OomLadder::new(vec![LadderStep::LowerPrecision, LadderStep::Chunk]).unwrap_err().code(), "AIJOB_RESOURCE_SETTING");
        assert_eq!(OomLadder::new(vec![LadderStep::Chunk, LadderStep::Chunk]).unwrap_err().code(), "AIJOB_RESOURCE_SETTING");
        let many = vec![LadderStep::Chunk; MAX_LADDER_STEPS + 1];
        assert_eq!(OomLadder::new(many).unwrap_err().code(), "AIJOB_RESOURCE_SETTING");
        let steps = OomLadder::standard();
        assert_eq!(steps.steps().iter().filter(|s| s.needs_approval()).count(), 4);
    }

    fn profile(vram: Option<u64>) -> JobProfile {
        JobProfile {
            capability: "audio.align.en".into(),
            implementation: "w".into(),
            class: JobClass::Final,
            seed: 1,
            params: serde_json::json!({}),
            model_sha256: "a".repeat(64),
            input_sha256: "b".repeat(64),
            ram_bytes: 1 << 30,
            cpu_milli: 1000,
            vram_bytes: vram,
            vendor: None,
        }
    }

    #[test]
    fn the_device_is_named_in_the_gpu_request() {
        let device = DeviceId::new("renderD129").unwrap();
        let request = gpu_request(&profile(Some(1 << 30)), Some(&device)).unwrap();
        assert_eq!((request.vram_bytes, request.node.as_deref()), (1 << 30, Some("renderD129")));
        assert_eq!(gpu_request(&profile(Some(1 << 30)), None).unwrap().node, None);
        assert!(gpu_request(&profile(None), Some(&device)).is_none());
        for bad in ["", "a b", "x\n", &"d".repeat(MAX_DEVICE_ID + 1)] {
            assert_eq!(DeviceId::new(bad).unwrap_err().code(), "AIJOB_RESOURCE_SETTING", "{bad:?}");
        }
    }

    const MIN: Duration = Duration::from_secs(60);

    // AC-24: the switch to the CPU path is never silent.
    #[test]
    fn the_cpu_path_waits_then_asks_and_never_switches_silently() {
        let ask = CpuPolicy::default();
        assert_eq!(decide_cpu_path(ask, true, false, MIN * 10), CpuDecision::UseGpu);
        assert_eq!(decide_cpu_path(ask, true, true, MIN), CpuDecision::KeepWaiting);
        assert_eq!(decide_cpu_path(ask, true, true, MIN * 2), CpuDecision::AskPerson);
        assert_eq!(decide_cpu_path(ask, false, true, MIN * 10), CpuDecision::NoCpuPath);
        let allow = CpuPolicy::new(CpuSetting::Allow, DEFAULT_GPU_WAIT).unwrap();
        assert_eq!(decide_cpu_path(allow, true, true, MIN), CpuDecision::KeepWaiting);
        assert_eq!(decide_cpu_path(allow, true, true, MIN * 3), CpuDecision::SwitchWithNotice);
        let never = CpuPolicy::new(CpuSetting::Never, DEFAULT_GPU_WAIT).unwrap();
        assert_eq!(decide_cpu_path(never, true, true, MIN * 60), CpuDecision::KeepWaiting);
    }

    #[test]
    fn the_wait_is_configurable_but_bounded() {
        assert!(CpuPolicy::new(CpuSetting::Ask, Duration::ZERO).is_ok());
        assert_eq!(CpuPolicy::new(CpuSetting::Ask, MAX_GPU_WAIT + Duration::from_secs(1)).unwrap_err().code(), "AIJOB_RESOURCE_SETTING");
        let short = CpuPolicy::new(CpuSetting::Ask, Duration::from_secs(10)).unwrap();
        assert_eq!(decide_cpu_path(short, true, true, Duration::from_secs(10)), CpuDecision::AskPerson);
    }

    #[test]
    fn every_asking_or_switching_decision_is_audited() {
        let (mut journal, mut chain) = (Journal::default(), AuditChain::new());
        for decision in [CpuDecision::AskPerson, CpuDecision::SwitchWithNotice, CpuDecision::NoCpuPath, CpuDecision::UseGpu, CpuDecision::KeepWaiting] {
            record_cpu_decision(decision, "t1", "audio.align.en", &mut journal, &mut chain).unwrap();
        }
        assert_eq!(actions(&journal), ["ai.job.cpu_path.ask", "ai.job.cpu_path.switch", "ai.job.cpu_path.none"]);
    }
}

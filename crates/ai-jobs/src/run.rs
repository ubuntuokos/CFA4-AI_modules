//! The decision loop (WP3; plan 5. and 10. pont): observation → model answer → tool call → result,
//! over `InferenceRuntime::submit` / `submit_stream` / `cancel_job`, with the limits enforced and
//! every finished step written to the journal.
//!
//! - **Stages:** `preparing_model`, `loading`, `planning` each checkpoint in order, then every
//!   finished step checkpoints [`AgentStage::Step`] with the step count, and `finalizing` closes
//!   the run (the step count goes to `tasks.checkpoint` through the journal, AC-05, AC-13).
//! - **Limits (AC-02):** each limit stops the run with a typed error and a stable code:
//!   `AIJOB_STEP_LIMIT`, `AIJOB_WALL_TIME`, `AIJOB_TOOL_BUDGET`, `AIJOB_OUTPUT_BUDGET`. A hostile
//!   number (huge usage, saturated clock) never wraps around and never panics.
//! - **Cancellation (AC-05):** the cancellation token is checked at every step boundary; a step
//!   that was interrupted writes no checkpoint, so the run resumes from the last finished step.
//!   When the token fires while a request is in flight, the loop tells the runtime with
//!   `cancel_job`.
//! - **Audit (AC-03, AC-12):** one event per finished step on the `cfa4-audit` hash chain; no
//!   clock in the event, so the same scripted answers give byte-identical events.
//! - **Step approval (WP5, D-G):** a writing tool call (`ToolHost::needs_approval`) goes through
//!   the [`ApprovalPort`] first: `PENDING_REVIEW`, then the person's decision. Only `Approved`
//!   lets the call run (`approved = true`); rejection or expiry ends the run with a stable code
//!   and writes the decision into the audit chain.
//! - **Time:** the caller gives the clock (`start_ms` and `now_ms`, UTC milliseconds), as
//!   `cfa4-tasks` does everywhere; the loop never reads a clock itself.

use cfa4_ai_runtime_api::{
    ChatMessage, DevicePreference, FinishReason, InferenceInput, InferenceOptions, InferenceOutput, InferenceRequest, InferenceResponse, InferenceRuntime,
    InferenceTask, ResourcePolicy, RuntimeError, collect_stream,
};
use tokio_util::sync::CancellationToken;

use crate::agent::{AgentManifest, AgentStage};
use crate::approval::{ApprovalDecision, ApprovalPort, ApprovalRequest, ApprovalStatus};
use crate::audit::AuditChain;
use crate::cpu_policy::{Admission, CpuDecision, TaskClassPolicy};
use crate::error::AiJobsError;
use crate::job::AiJobSpec;
use crate::step::{Step, ToolCall, ToolResult};
use crate::store::{Checkpoint, JobJournal};
use crate::tool::ToolHost;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Largest assembled stream text accepted (hostile engine output bound).
pub const MAX_STREAM_TEXT_BYTES: usize = 1024 * 1024;

/// What one run needs besides the runtime, the tools and the journal.
#[derive(Clone)]
pub struct RunInput<'a> {
    /// The job (`task_id` is the runtime job id and the audit subject).
    pub job: &'a AiJobSpec,
    /// The validated agent manifest (model, instruction, allowed tools, limits).
    pub manifest: &'a AgentManifest,
    /// The first observation the model sees.
    pub observation: &'a str,
    /// Stream the model answer (`submit_stream`) instead of one response (`submit`).
    pub stream: bool,
    /// UTC milliseconds when the run started (the caller's clock).
    pub start_ms: u64,
    /// The approval port for writing tool calls (WP5, D-G). `None`: no writing tool call runs
    /// (`AIJOB_APPROVAL_REQUIRED`).
    pub approval: Option<&'a dyn ApprovalPort>,
}

/// How a run ended without a limit or runtime error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "outcome")]
pub enum RunOutcome {
    /// The model finished; `steps` steps ran and `output` is the final answer.
    Finished { steps: u64, output: InferenceOutput },
    /// Cancelled at a step boundary; the last finished step's checkpoint stays.
    Cancelled { steps: u64 },
    /// GPU-bound operation class without an eligible accelerator (AC-08): the job waits in the
    /// queue, nothing ran and no checkpoint was written. `reason` names the class.
    Queued { reason: String },
}

/// Runs one AI job to its end (or to its limit or cancellation), writing every finished step,
/// checkpoint and audit event to `journal`, under the default class policy (text is allowed on
/// the CPU: D4). `now_ms` is the caller's clock in UTC milliseconds; `start_ms` came from the
/// same clock.
pub async fn run_job(
    runtime: &dyn InferenceRuntime,
    tools: &dyn ToolHost,
    journal: &mut dyn JobJournal,
    input: RunInput<'_>,
    cancel: CancellationToken,
    now_ms: &(dyn Fn() -> u64 + Send + Sync),
) -> Result<RunOutcome, AiJobsError> {
    run_job_with_policy(runtime, &TaskClassPolicy::default_policy(), tools, journal, input, true, cancel, now_ms).await
}

/// Runs one AI job under `policy` (CFA4-MODEL-RUNTIME-MANAGER-001 MR-04, AC-08). The CPU-policy
/// gate runs before any checkpoint and before any runtime submit:
/// - [`Admission::Queued`]: the job waits in the queue ([`RunOutcome::Queued`] with the reason),
///   no checkpoint is written and nothing is submitted,
/// - refusal: [`AiJobsError::CpuProhibited`] (`AIJOB_CPU_PROHIBITED`), nothing is submitted,
/// - CPU decision: the requests go with `DevicePreference::CpuOnly`; accelerator: as given.
///
/// `now_ms` is the caller's clock in UTC milliseconds; `start_ms` came from the same clock.
pub async fn run_job_with_policy(
    runtime: &dyn InferenceRuntime,
    policy: &TaskClassPolicy,
    tools: &dyn ToolHost,
    journal: &mut dyn JobJournal,
    input: RunInput<'_>,
    queue_allowed: bool,
    cancel: CancellationToken,
    now_ms: &(dyn Fn() -> u64 + Send + Sync),
) -> Result<RunOutcome, AiJobsError> {
    if cancel.is_cancelled() {
        return Ok(RunOutcome::Cancelled { steps: 0 });
    }
    let device_preference = match policy.admit(runtime, &InferenceTask::ChatCompletion, queue_allowed).await? {
        Admission::Queued { reason } => return Ok(RunOutcome::Queued { reason }),
        Admission::Run { decision: CpuDecision::Cpu { .. } } => DevicePreference::CpuOnly,
        Admission::Run { .. } => DevicePreference::Auto,
    };
    let task_id = input.job.task_id.as_str();
    let manifest = input.manifest;
    let limits = &manifest.limits;
    let deadline = input.start_ms.saturating_add(limits.wall_time_ms);
    let mut chain = AuditChain::new();
    let mut steps: u64 = 0;
    let mut tool_calls: u64 = 0;
    let mut spent_tokens: u64 = 0;
    let mut observation = input.observation.to_owned();

    // The stages before the loop: preparing the model, loading it, planning the steps.
    for stage in [AgentStage::PreparingModel, AgentStage::Loading, AgentStage::Planning] {
        if cancel.is_cancelled() {
            return Ok(RunOutcome::Cancelled { steps });
        }
        if now_ms() >= deadline {
            return Err(AiJobsError::WallTime);
        }
        journal.checkpoint(&Checkpoint { task_id: task_id.to_owned(), stage, step: steps });
    }

    loop {
        if cancel.is_cancelled() {
            return Ok(RunOutcome::Cancelled { steps });
        }
        if now_ms() >= deadline {
            return Err(AiJobsError::WallTime);
        }
        let step_no = steps.saturating_add(1);
        if step_no > limits.max_steps {
            return Err(AiJobsError::StepLimit);
        }
        let remaining = limits.max_output_tokens.saturating_sub(spent_tokens);
        if remaining == 0 {
            return Err(AiJobsError::OutputBudget);
        }
        let request = inference_request(task_id, manifest, &observation, input.stream, remaining, deadline, device_preference.clone());
        let response = match call_runtime(runtime, request, input.stream, &cancel).await {
            Ok(response) => response,
            Err(_) if cancel.is_cancelled() => return Ok(RunOutcome::Cancelled { steps }),
            Err(RuntimeError::Cancelled) => return Ok(RunOutcome::Cancelled { steps }),
            Err(error) => return Err(AiJobsError::Runtime(error.to_string())),
        };
        // Cancellation may fire while the response is in flight: the partial step writes no
        // checkpoint and the runtime is told to drop the job.
        if cancel.is_cancelled() {
            let _ = runtime.cancel_job(&task_id.to_owned()).await;
            return Ok(RunOutcome::Cancelled { steps });
        }
        if now_ms() >= deadline {
            return Err(AiJobsError::WallTime);
        }
        let used_tokens = response.usage.as_ref().and_then(|u| u.output_tokens);
        if let Some(tokens) = used_tokens {
            spent_tokens = spent_tokens.saturating_add(tokens);
            if spent_tokens > limits.max_output_tokens {
                return Err(AiJobsError::OutputBudget);
            }
        }
        let finish = finish_name(response.finish_reason);
        let tool_call = tool_call_of(&response.output);
        let mut next_observation: Option<String> = None;
        let mut final_output: Option<InferenceOutput> = None;
        let mut tool_result: Option<ToolResult> = None;
        let mut approval: Option<ApprovalDecision> = None;

        match tool_call.clone() {
            Some(call) => {
                if !manifest.tools.iter().any(|allowed| allowed == &call.tool) {
                    return Err(AiJobsError::ToolDenied(call.tool));
                }
                if tool_calls >= limits.max_tool_calls {
                    return Err(AiJobsError::ToolBudget);
                }
                tool_calls = tool_calls.saturating_add(1);
                let mut approved = false;
                if tools.needs_approval(&call.tool) {
                    let Some(port) = input.approval else {
                        return Err(AiJobsError::ApprovalRequired(call.tool));
                    };
                    let version = u32::try_from(step_no).unwrap_or(u32::MAX);
                    let request = ApprovalRequest { task_id: task_id.to_owned(), version, tool: call.tool.clone(), input: call.input.clone() };
                    let status = port.request_review(&request).await?;
                    let decision = match status {
                        ApprovalStatus::Approved => ApprovalDecision::Approved,
                        ApprovalStatus::PendingReview => port.decision(task_id, version, deadline, &cancel).await,
                        other => return Err(AiJobsError::Approval(format!("the ledger holds `{}` in {}", call.tool, other.name()))),
                    };
                    match decision {
                        ApprovalDecision::Approved => {
                            approved = true;
                            approval = Some(decision);
                        }
                        ApprovalDecision::Cancelled => return Ok(RunOutcome::Cancelled { steps }),
                        ApprovalDecision::Rejected | ApprovalDecision::Expired => {
                            // The decision goes to the audit chain; the refused step writes no step checkpoint.
                            let event = chain.next("ai.job.approval", approval_fields(task_id, step_no, &call.tool, decision))?;
                            journal.audit(&event);
                            let error = if decision == ApprovalDecision::Rejected { AiJobsError::ApprovalRejected } else { AiJobsError::ApprovalExpired };
                            return Err(error);
                        }
                    }
                }
                let result = tools.call(&call.tool, &call.input, approved).await;
                next_observation = Some(tool_observation(&call.tool, &result));
                tool_result = Some(result);
            }
            None if response.finish_reason == FinishReason::Completed => {
                final_output = Some(response.output.clone());
            }
            None => next_observation = Some(output_text(&response.output)),
        }

        let step = Step { number: step_no, observation: observation.clone(), response: Some(response), tool_call: tool_call.clone(), tool_result };
        journal.step(&step);
        let event = chain.next("ai.job.step", step_fields(task_id, step_no, finish, used_tokens, tool_call.as_ref(), approval))?;
        journal.audit(&event);
        steps = step_no;
        journal.checkpoint(&Checkpoint { task_id: task_id.to_owned(), stage: AgentStage::Step, step: steps });

        if let Some(output) = final_output {
            journal.checkpoint(&Checkpoint { task_id: task_id.to_owned(), stage: AgentStage::Finalizing, step: steps });
            return Ok(RunOutcome::Finished { steps, output });
        }
        observation = next_observation.unwrap_or_default();
    }
}

fn inference_request(
    task_id: &str,
    manifest: &AgentManifest,
    observation: &str,
    stream: bool,
    remaining_tokens: u64,
    deadline: u64,
    device_preference: DevicePreference,
) -> InferenceRequest {
    InferenceRequest {
        job_id: task_id.to_owned(),
        model_id: manifest.model.clone(),
        task: InferenceTask::ChatCompletion,
        input: InferenceInput::Chat {
            messages: vec![
                ChatMessage { role: "system".into(), content: manifest.instruction.clone() },
                ChatMessage { role: "user".into(), content: observation.to_owned() },
            ],
        },
        options: InferenceOptions {
            max_output_tokens: Some(u32::try_from(remaining_tokens).unwrap_or(u32::MAX)),
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: Vec::new(),
            stream,
            structured_output_schema: None,
        },
        device_preference,
        resource_policy: ResourcePolicy::Background,
        deadline_ms: Some(deadline),
        trace_id: task_id.to_owned(),
    }
}

async fn call_runtime(
    runtime: &dyn InferenceRuntime,
    request: InferenceRequest,
    stream: bool,
    cancel: &CancellationToken,
) -> Result<InferenceResponse, RuntimeError> {
    if stream {
        let job_id = request.job_id.clone();
        let stream = runtime.submit_stream(request, cancel.clone()).await?;
        collect_stream(job_id, stream, MAX_STREAM_TEXT_BYTES).await
    } else {
        runtime.submit(request, cancel.clone()).await
    }
}

/// The tool call a model answer asks for: a JSON output with the `{ "tool", "input" }` shape.
fn tool_call_of(output: &InferenceOutput) -> Option<ToolCall> {
    match output {
        InferenceOutput::Json { value } => serde_json::from_value::<ToolCall>(value.clone()).ok(),
        _ => None,
    }
}

fn output_text(output: &InferenceOutput) -> String {
    match output {
        InferenceOutput::Text { content } => content.clone(),
        InferenceOutput::Json { value } => serde_json::to_string(value).unwrap_or_default(),
        InferenceOutput::Mixed { text: Some(text), .. } => text.clone(),
        InferenceOutput::Embeddings { .. } | InferenceOutput::Files { .. } | InferenceOutput::Mixed { text: None, .. } => String::new(),
    }
}

fn tool_observation(tool: &str, result: &ToolResult) -> String {
    if result.ok {
        format!("tool {tool} result: {}", serde_json::to_string(&result.output).unwrap_or_default())
    } else {
        format!("tool {tool} failed: {}", result.error.as_deref().unwrap_or("unknown error"))
    }
}

fn finish_name(reason: FinishReason) -> &'static str {
    match reason {
        FinishReason::Completed => "completed",
        FinishReason::Cancelled => "cancelled",
        FinishReason::LengthLimit => "length_limit",
        FinishReason::ToolOrWorkflowBoundary => "tool_or_workflow_boundary",
        FinishReason::RuntimeError => "runtime_error",
    }
}

fn step_fields(
    task_id: &str,
    step: u64,
    finish: &'static str,
    output_tokens: Option<u64>,
    tool_call: Option<&ToolCall>,
    approval: Option<ApprovalDecision>,
) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("task_id".into(), Value::String(task_id.to_owned()));
    fields.insert("step".into(), Value::from(step));
    fields.insert("finish_reason".into(), Value::String(finish.to_owned()));
    fields.insert("output_tokens".into(), output_tokens.map_or(Value::Null, Value::from));
    fields.insert("tool".into(), tool_call.map_or(Value::Null, |call| Value::String(call.tool.clone())));
    fields.insert("approval".into(), approval.map_or(Value::Null, |decision| Value::String(decision.name().to_owned())));
    fields
}

/// The fields of a refused (rejected or expired) approval decision: the writing call never ran.
fn approval_fields(task_id: &str, step: u64, tool: &str, decision: ApprovalDecision) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("task_id".into(), Value::String(task_id.to_owned()));
    fields.insert("step".into(), Value::from(step));
    fields.insert("tool".into(), Value::String(tool.to_owned()));
    fields.insert("decision".into(), Value::String(decision.name().to_owned()));
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use async_trait::async_trait;
    use cfa4_ai_runtime_api::{
        DeviceDescriptor, InferenceChunk, InferenceStream, InferenceUsage, JobId, ModelId, ModelStatus, RuntimeConfig, RuntimeHealth, RuntimeState,
        RuntimeVersion,
    };

    use crate::agent::Limits;

    const TOOLS: &[&str] = &["tasks.list", "tasks.check"];

    struct Clock(AtomicU64);

    impl Clock {
        fn fixed(at: u64) -> Self {
            Self(AtomicU64::new(at))
        }
        fn now(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    fn response(finish_reason: FinishReason, output: InferenceOutput, output_tokens: Option<u64>) -> InferenceResponse {
        InferenceResponse {
            job_id: "job".into(),
            output,
            finish_reason,
            usage: output_tokens.map(|tokens| InferenceUsage {
                input_tokens: Some(1),
                output_tokens: Some(tokens),
                elapsed_ms: 1,
                peak_ram_bytes: None,
                peak_vram_bytes: None,
            }),
            device_used: Some("cpu0".into()),
            device_requested: None,
            warnings: Vec::new(),
        }
    }

    fn text(content: &str, finish_reason: FinishReason, tokens: Option<u64>) -> InferenceResponse {
        response(finish_reason, InferenceOutput::Text { content: content.into() }, tokens)
    }

    fn tool_call_response(tool: &str, tokens: Option<u64>) -> InferenceResponse {
        response(FinishReason::ToolOrWorkflowBoundary, InferenceOutput::Json { value: serde_json::json!({"tool": tool, "input": {"limit": 1}}) }, tokens)
    }

    struct ScriptRuntime {
        script: Mutex<VecDeque<Result<InferenceResponse, RuntimeError>>>,
        submits: AtomicUsize,
        streams: AtomicUsize,
        preferences: Mutex<Vec<DevicePreference>>,
        cancelled_jobs: Mutex<Vec<JobId>>,
        cancel_during_submit: Option<CancellationToken>,
        cancel_after: usize,
        fired: AtomicBool,
    }

    impl ScriptRuntime {
        fn new(script: Vec<Result<InferenceResponse, RuntimeError>>) -> Self {
            Self {
                script: Mutex::new(script.into()),
                submits: AtomicUsize::new(0),
                streams: AtomicUsize::new(0),
                preferences: Mutex::new(Vec::new()),
                cancelled_jobs: Mutex::new(Vec::new()),
                cancel_during_submit: None,
                cancel_after: 1,
                fired: AtomicBool::new(false),
            }
        }

        fn next(&self, stream: bool, request: &InferenceRequest) -> Result<InferenceResponse, RuntimeError> {
            if let Ok(mut preferences) = self.preferences.lock() {
                preferences.push(request.device_preference.clone());
            }
            if stream {
                self.streams.fetch_add(1, Ordering::SeqCst);
            } else {
                self.submits.fetch_add(1, Ordering::SeqCst);
            }
            let calls = self.submits.load(Ordering::SeqCst) + self.streams.load(Ordering::SeqCst);
            if calls == self.cancel_after
                && let Some(token) = &self.cancel_during_submit
                && !self.fired.swap(true, Ordering::SeqCst)
            {
                token.cancel();
            }
            self.script
                .lock()
                .map(|mut s| s.pop_front().unwrap_or_else(|| Ok(text("exhausted", FinishReason::Completed, None))))
                .unwrap_or_else(|_| Ok(text("exhausted", FinishReason::Completed, None)))
        }
    }

    fn health() -> RuntimeHealth {
        RuntimeHealth {
            state: RuntimeState::Ready,
            version: RuntimeVersion {
                cfa4_adapter_version: "test".into(),
                upstream_magnitude_revision: "none".into(),
                engine_abi: None,
                build_profile: "test".into(),
            },
            active_jobs: 0,
            resident_models: 0,
            available_devices: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[async_trait]
    impl InferenceRuntime for ScriptRuntime {
        async fn start(&self, _config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
            Ok(health())
        }
        async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
            Ok(health())
        }
        async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
            Ok(Vec::new())
        }
        async fn load_model(&self, _model_id: &ModelId, _device: Option<String>, _cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
            Err(RuntimeError::ModelIncompatible("script runtime has no model".into()))
        }
        async fn unload_model(&self, _model_id: &ModelId) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn submit(&self, request: InferenceRequest, _cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
            self.next(false, &request)
        }
        async fn submit_stream(&self, request: InferenceRequest, _cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            match self.next(true, &request) {
                Ok(response) => {
                    let content = output_text(&response.output);
                    let _ = tx.try_send(Ok(InferenceChunk::Text { delta: content }));
                    let _ = tx.try_send(Ok(InferenceChunk::Final {
                        finish_reason: response.finish_reason,
                        usage: response.usage,
                        device_used: response.device_used,
                        warnings: response.warnings,
                    }));
                }
                Err(error) => {
                    let _ = tx.try_send(Err(error));
                }
            }
            Ok(rx)
        }
        async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError> {
            if let Ok(mut jobs) = self.cancelled_jobs.lock() {
                jobs.push(job_id.clone());
            }
            Ok(())
        }
        async fn shutdown(&self) -> Result<(), RuntimeError> {
            Ok(())
        }
    }

    struct FakeTools {
        result: ToolResult,
        calls: Mutex<Vec<String>>,
        approvals: Mutex<Vec<bool>>,
        writes: bool,
    }

    impl FakeTools {
        fn ok() -> Self {
            Self {
                result: ToolResult { ok: true, output: serde_json::json!({"tasks": []}), error: None },
                calls: Mutex::new(Vec::new()),
                approvals: Mutex::new(Vec::new()),
                writes: false,
            }
        }

        /// A host whose tools are writing commands: each call needs a person's approval.
        fn writing() -> Self {
            Self { writes: true, ..Self::ok() }
        }
    }

    #[async_trait]
    impl ToolHost for FakeTools {
        fn needs_approval(&self, _tool: &str) -> bool {
            self.writes
        }

        async fn call(&self, tool: &str, _input: &Value, approved: bool) -> ToolResult {
            if let Ok(mut calls) = self.calls.lock() {
                calls.push(tool.to_owned());
            }
            if let Ok(mut approvals) = self.approvals.lock() {
                approvals.push(approved);
            }
            self.result.clone()
        }
    }

    /// A scripted approval port: records each request and returns the scripted decisions.
    struct ScriptApproval {
        decisions: Mutex<VecDeque<ApprovalDecision>>,
        requests: Mutex<Vec<ApprovalRequest>>,
        status: ApprovalStatus,
    }

    impl ScriptApproval {
        fn new(decisions: Vec<ApprovalDecision>) -> Self {
            Self { decisions: Mutex::new(decisions.into()), requests: Mutex::new(Vec::new()), status: ApprovalStatus::PendingReview }
        }

        fn already_approved() -> Self {
            Self { status: ApprovalStatus::Approved, ..Self::new(Vec::new()) }
        }

        fn requested(&self) -> Vec<ApprovalRequest> {
            self.requests.lock().map(|r| r.clone()).unwrap_or_default()
        }
    }

    #[async_trait]
    impl ApprovalPort for ScriptApproval {
        async fn request_review(&self, request: &ApprovalRequest) -> Result<ApprovalStatus, AiJobsError> {
            if let Ok(mut requests) = self.requests.lock() {
                requests.push(request.clone());
            }
            Ok(self.status)
        }

        async fn decision(&self, _task_id: &str, _version: u32, _deadline_ms: u64, _cancel: &CancellationToken) -> ApprovalDecision {
            self.decisions.lock().map(|mut d| d.pop_front().unwrap_or(ApprovalDecision::Rejected)).unwrap_or(ApprovalDecision::Rejected)
        }
    }

    #[derive(Default)]
    struct RecordingJournal {
        checkpoints: Vec<Checkpoint>,
        steps: Vec<Step>,
        events: Vec<Value>,
    }

    impl JobJournal for RecordingJournal {
        fn checkpoint(&mut self, checkpoint: &Checkpoint) {
            self.checkpoints.push(checkpoint.clone());
        }
        fn step(&mut self, step: &Step) {
            self.steps.push(step.clone());
        }
        fn audit(&mut self, event: &Value) {
            self.events.push(event.clone());
        }
    }

    fn make_manifest(tools: &[&str], max_steps: u64, wall_time_ms: u64, max_tool_calls: u64, max_output_tokens: u64) -> AgentManifest {
        AgentManifest {
            version: crate::MANIFEST_VERSION,
            role: "assistant".into(),
            instruction: "Summarise the selected clips.".into(),
            model: "local-llm-7b".into(),
            tools: tools.iter().map(|t| (*t).to_owned()).collect(),
            limits: Limits { max_steps, wall_time_ms, max_tool_calls, max_output_tokens },
        }
    }

    fn job() -> AiJobSpec {
        AiJobSpec::new(
            "media.summary",
            "local-llm",
            &AiJobSpec::make_task_id("ai-job", "0190a000-0000-7000-8000-000000000001", 1).unwrap(),
            serde_json::json!({}),
        )
        .unwrap()
    }

    fn input<'a>(job: &'a AiJobSpec, manifest: &'a AgentManifest, stream: bool) -> RunInput<'a> {
        RunInput { job, manifest, observation: "the timeline has 3 clips", stream, start_ms: 1_000, approval: None }
    }

    async fn run(
        rt: &ScriptRuntime,
        tools: &FakeTools,
        journal: &mut RecordingJournal,
        job: &AiJobSpec,
        manifest: &AgentManifest,
        stream: bool,
        cancel: CancellationToken,
        now: &(dyn Fn() -> u64 + Send + Sync),
    ) -> Result<RunOutcome, AiJobsError> {
        run_job(rt, tools, journal, input(job, manifest, stream), cancel, now).await
    }

    #[tokio::test]
    async fn a_finished_run_writes_the_step_count_to_the_checkpoint() {
        let rt = ScriptRuntime::new(vec![Ok(text("done", FinishReason::Completed, Some(10)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(&[], 5, 60_000, 0, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let outcome = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap();
        assert_eq!(outcome, RunOutcome::Finished { steps: 1, output: InferenceOutput::Text { content: "done".into() } });
        let stages: Vec<(AgentStage, u64)> = journal.checkpoints.iter().map(|c| (c.stage, c.step)).collect();
        assert_eq!(
            stages,
            vec![(AgentStage::PreparingModel, 0), (AgentStage::Loading, 0), (AgentStage::Planning, 0), (AgentStage::Step, 1), (AgentStage::Finalizing, 1)]
        );
        assert_eq!(journal.steps.len(), 1);
        assert_eq!((journal.steps[0].number, journal.steps[0].observation.as_str()), (1, "the timeline has 3 clips"));
        assert_eq!(journal.events.len(), 1);
        assert_eq!(rt.submits.load(Ordering::SeqCst), 1);
        assert_eq!(rt.streams.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_step_limit_stops_the_run() {
        let rt = ScriptRuntime::new(vec![
            Ok(text("more", FinishReason::LengthLimit, Some(1))),
            Ok(text("more", FinishReason::LengthLimit, Some(1))),
            Ok(text("more", FinishReason::LengthLimit, Some(1))),
        ]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(&[], 2, 60_000, 0, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_STEP_LIMIT");
        assert_eq!(journal.steps.len(), 2);
        let step_checkpoints: Vec<u64> = journal.checkpoints.iter().filter(|c| c.stage == AgentStage::Step).map(|c| c.step).collect();
        assert_eq!(step_checkpoints, vec![1, 2], "the step count goes to the checkpoint");
    }

    #[tokio::test]
    async fn the_wall_time_limit_stops_the_run() {
        let rt = ScriptRuntime::new(vec![Ok(text("done", FinishReason::Completed, Some(1)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(&[], 5, 3_000, 0, 1_000);
        // each clock read advances by 1000 ms: the third stage sees 3000 ms = the wall limit
        let reads = AtomicU64::new(0);
        let now = || reads.fetch_add(1_000, Ordering::SeqCst) + 1_000;
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_WALL_TIME");
        assert_eq!(rt.submits.load(Ordering::SeqCst), 0);
        assert_eq!(journal.steps.len(), 0);
    }

    #[tokio::test]
    async fn the_output_budget_stops_the_run() {
        let rt = ScriptRuntime::new(vec![Ok(text("long", FinishReason::Completed, Some(150)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(&[], 5, 60_000, 0, 100);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_OUTPUT_BUDGET");
        assert_eq!(journal.steps.len(), 0, "a step over the budget is not checkpointed");
    }

    #[tokio::test]
    async fn the_tool_budget_and_tool_denied_stop_the_run() {
        let job = job();
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        // one tool call is allowed; the second exceeds max_tool_calls
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.list", Some(1))), Ok(tool_call_response("tasks.check", Some(1)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let manifest = make_manifest(TOOLS, 5, 60_000, 1, 1_000);
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_TOOL_BUDGET");
        assert_eq!(journal.steps.len(), 1);
        assert_eq!(journal.steps[0].tool_call.as_ref().map(|c| c.tool.as_str()), Some("tasks.list"));
        assert!(journal.steps[0].tool_result.as_ref().is_some_and(|r| r.ok));
        assert_eq!(tools.calls.lock().unwrap_or_else(|e| e.into_inner()).len(), 1);
        // a tool outside the manifest is denied
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("shell.exec", Some(1)))]);
        let mut journal = RecordingJournal::default();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_TOOL_DENIED");
        assert_eq!(journal.steps.len(), 0);
        assert_eq!(tools.calls.lock().unwrap_or_else(|e| e.into_inner()).len(), 1, "a denied tool is never called");
    }

    #[tokio::test]
    async fn a_tool_result_is_the_next_observation() {
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.list", Some(1))), Ok(text("done", FinishReason::Completed, Some(1)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let outcome = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap();
        assert!(matches!(outcome, RunOutcome::Finished { steps: 2, .. }), "{outcome:?}");
        assert_eq!(journal.steps.len(), 2);
        assert_eq!(journal.steps[1].observation, "tool tasks.list result: {\"tasks\":[]}");
    }

    #[tokio::test]
    async fn cancellation_stops_at_the_step_boundary_and_keeps_the_checkpoint() {
        let job = job();
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        // the token fires while the second response is in flight: the runtime is told and the
        // finished first step's checkpoint stays, the interrupted second step writes none
        let mut rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.list", Some(1))), Ok(text("done", FinishReason::Completed, Some(1)))]);
        let cancel = CancellationToken::new();
        rt.cancel_during_submit = Some(cancel.clone());
        rt.cancel_after = 2;
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let outcome = run(&rt, &tools, &mut journal, &job, &manifest, false, cancel, &now).await.unwrap();
        assert_eq!(outcome, RunOutcome::Cancelled { steps: 1 });
        let step_checkpoints: Vec<u64> = journal.checkpoints.iter().filter(|c| c.stage == AgentStage::Step).map(|c| c.step).collect();
        assert_eq!(step_checkpoints, vec![1], "the partial step wrote no checkpoint");
        assert_eq!(journal.steps.len(), 1);
        assert_eq!(*rt.cancelled_jobs.lock().unwrap_or_else(|e| e.into_inner()), vec![job.task_id.clone()], "the runtime was told with cancel_job");
        // an already cancelled token stops before any stage or runtime call
        let rt = ScriptRuntime::new(vec![Ok(text("done", FinishReason::Completed, Some(1)))]);
        let mut journal = RecordingJournal::default();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let outcome = run(&rt, &tools, &mut journal, &job, &manifest, false, cancel, &now).await.unwrap();
        assert_eq!(outcome, RunOutcome::Cancelled { steps: 0 });
        assert!(journal.checkpoints.is_empty());
        assert_eq!(rt.submits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn stream_mode_uses_submit_stream() {
        let rt = ScriptRuntime::new(vec![Ok(text("streamed", FinishReason::Completed, Some(5)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(&[], 5, 60_000, 0, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let outcome = run(&rt, &tools, &mut journal, &job, &manifest, true, CancellationToken::new(), &now).await.unwrap();
        assert_eq!(outcome, RunOutcome::Finished { steps: 1, output: InferenceOutput::Text { content: "streamed".into() } });
        assert_eq!((rt.streams.load(Ordering::SeqCst), rt.submits.load(Ordering::SeqCst)), (1, 0));
    }

    #[tokio::test]
    async fn same_scripted_responses_give_the_same_audit_events() {
        let job = job();
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let script = || vec![Ok(tool_call_response("tasks.list", Some(3))), Ok(text("done", FinishReason::Completed, Some(12)))];
        let mut journals = Vec::new();
        for _ in 0..2 {
            let rt = ScriptRuntime::new(script());
            let tools = FakeTools::ok();
            let mut journal = RecordingJournal::default();
            let outcome = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap();
            assert_eq!(outcome, RunOutcome::Finished { steps: 2, output: InferenceOutput::Text { content: "done".into() } });
            journals.push(journal);
        }
        assert_eq!(journals.len(), 2);
        let mut journals = journals.into_iter();
        let (a, b) = match (journals.next(), journals.next()) {
            (Some(a), Some(b)) => (a, b),
            _ => return,
        };
        assert_eq!(a.events, b.events, "same scripted answers, same audit events");
        assert_eq!(a.events.len(), 2, "one audit event per step");
        assert_eq!(a.events[0]["seq"], Value::from(1));
        assert_eq!(a.events[1]["seq"], Value::from(2));
        assert_eq!(a.events[1]["prev_hash"], a.events[0]["hash"]);
        assert_eq!(a.events[0]["prev_hash"], Value::String(cfa4_audit::to_hex(&cfa4_audit::GENESIS_PREV_HASH)));
        for event in &a.events {
            let hash = cfa4_audit::event_hash(event).unwrap();
            assert_eq!(event["hash"], Value::String(cfa4_audit::to_hex(&hash)));
        }
        assert_eq!(a.events[0]["action"], Value::String("ai.job.step".into()));
        assert_eq!(a.events[0]["tool"], Value::String("tasks.list".into()));
        assert_eq!(a.events[1]["output_tokens"], Value::from(12));
    }

    #[tokio::test]
    async fn a_runtime_failure_is_a_typed_error() {
        let rt = ScriptRuntime::new(vec![Err(RuntimeError::EngineCrashed("boom".into()))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(&[], 5, 60_000, 0, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_RUNTIME");
        assert_eq!(journal.steps.len(), 0);
    }

    async fn run_approved(
        rt: &ScriptRuntime,
        tools: &FakeTools,
        journal: &mut RecordingJournal,
        job: &AiJobSpec,
        manifest: &AgentManifest,
        approval: &dyn ApprovalPort,
        now: &(dyn Fn() -> u64 + Send + Sync),
    ) -> Result<RunOutcome, AiJobsError> {
        let mut input = input(job, manifest, false);
        input.approval = Some(approval);
        run_job(rt, tools, journal, input, CancellationToken::new(), now).await
    }

    #[tokio::test]
    async fn a_writing_tool_runs_only_after_a_person_approves_it() {
        let job = job();
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let mut events = Vec::new();
        for _ in 0..2 {
            let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.check", Some(1))), Ok(text("done", FinishReason::Completed, Some(1)))]);
            let tools = FakeTools::writing();
            let mut journal = RecordingJournal::default();
            let approval = ScriptApproval::new(vec![ApprovalDecision::Approved]);
            let outcome = run_approved(&rt, &tools, &mut journal, &job, &manifest, &approval, &now).await.unwrap();
            assert!(matches!(outcome, RunOutcome::Finished { steps: 2, .. }), "{outcome:?}");
            assert_eq!(
                approval.requested(),
                vec![ApprovalRequest { task_id: job.task_id.clone(), version: 1, tool: "tasks.check".into(), input: serde_json::json!({"limit": 1}) }],
                "the step review asks for the step's writing call"
            );
            assert_eq!(*tools.approvals.lock().unwrap_or_else(|e| e.into_inner()), vec![true], "only the approved call got `approved = true`");
            assert_eq!(journal.events.len(), 2, "one audit event per finished step");
            assert_eq!(journal.events[0]["action"], Value::String("ai.job.step".into()));
            assert_eq!(journal.events[0]["approval"], Value::String("APPROVED".into()), "the decision is in the audit chain");
            assert_eq!(journal.events[1]["approval"], Value::Null, "a query needs no approval");
            events.push(journal.events);
        }
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], events[1], "same scripted answers and decision, same audit events");
    }

    #[tokio::test]
    async fn a_rejected_or_expired_review_ends_the_run_and_audits_the_decision() {
        let job = job();
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        for (decision, code, name) in
            [(ApprovalDecision::Rejected, "AIJOB_APPROVAL_REJECTED", "REJECTED"), (ApprovalDecision::Expired, "AIJOB_APPROVAL_EXPIRED", "EXPIRED")]
        {
            let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.check", Some(1)))]);
            let tools = FakeTools::writing();
            let mut journal = RecordingJournal::default();
            let approval = ScriptApproval::new(vec![decision]);
            let error = run_approved(&rt, &tools, &mut journal, &job, &manifest, &approval, &now).await.unwrap_err();
            assert_eq!(error.code(), code);
            assert!(tools.calls.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "a refused write never runs");
            assert!(journal.steps.is_empty(), "a refused step finishes nothing");
            assert_eq!(journal.checkpoints.iter().filter(|c| c.stage == AgentStage::Step).count(), 0);
            assert_eq!(journal.events.len(), 1);
            let event = &journal.events[0];
            assert_eq!(event["action"], Value::String("ai.job.approval".into()));
            assert_eq!(event["decision"], Value::String(name.into()));
            assert_eq!(event["tool"], Value::String("tasks.check".into()));
            assert_eq!(event["step"], Value::from(1));
            let hash = cfa4_audit::event_hash(event).unwrap();
            assert_eq!(event["hash"], Value::String(cfa4_audit::to_hex(&hash)));
        }
    }

    #[tokio::test]
    async fn a_writing_tool_without_an_approval_port_is_refused() {
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.check", Some(1)))]);
        let tools = FakeTools::writing();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let error = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_APPROVAL_REQUIRED");
        assert!(tools.calls.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "no writing command runs without approval");
        assert!(journal.events.is_empty());
    }

    #[tokio::test]
    async fn cancellation_while_waiting_for_approval_stops_at_the_step_boundary() {
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.check", Some(1)))]);
        let tools = FakeTools::writing();
        let mut journal = RecordingJournal::default();
        let job = job();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let approval = ScriptApproval::new(vec![ApprovalDecision::Cancelled]);
        let outcome = run_approved(&rt, &tools, &mut journal, &job, &manifest, &approval, &now).await.unwrap();
        assert_eq!(outcome, RunOutcome::Cancelled { steps: 0 });
        assert!(tools.calls.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
        assert!(journal.events.is_empty());
    }

    /// AC-08 on the run_job path: a class prohibited from CPU use, with a CPU-only runtime
    /// (ScriptRuntime reports no accelerator), is queued or refused and never submits anything.
    #[tokio::test]
    async fn a_prohibited_class_is_queued_or_refused_on_the_run_job_path() {
        use crate::cpu_policy::{CpuInference, OperationClass};
        let job = job();
        let manifest = make_manifest(&[], 5, 60_000, 0, 1_000);
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let mut policy = TaskClassPolicy::default_policy();
        policy.set(OperationClass::Text, CpuInference::Prohibited);
        // Background job: it waits in the queue, no checkpoint, nothing submitted.
        let rt = ScriptRuntime::new(vec![Ok(text("done", FinishReason::Completed, Some(1)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let outcome =
            run_job_with_policy(&rt, &policy, &tools, &mut journal, input(&job, &manifest, false), true, CancellationToken::new(), &now).await.unwrap();
        match outcome {
            RunOutcome::Queued { reason } => assert!(reason.contains("text") && reason.contains("GPU-bound"), "{reason}"),
            other => panic!("expected queued, got {other:?}"),
        }
        assert!(journal.checkpoints.is_empty(), "a queued job writes no checkpoint");
        assert!(journal.steps.is_empty());
        assert_eq!(rt.submits.load(Ordering::SeqCst), 0, "nothing was submitted");
        // Not allowed to wait: refused with the stable code, nothing submitted, no checkpoint.
        let rt = ScriptRuntime::new(vec![Ok(text("done", FinishReason::Completed, Some(1)))]);
        let mut journal = RecordingJournal::default();
        let error =
            run_job_with_policy(&rt, &policy, &tools, &mut journal, input(&job, &manifest, false), false, CancellationToken::new(), &now).await.unwrap_err();
        assert_eq!(error.code(), "AIJOB_CPU_PROHIBITED", "{error}");
        assert!(error.to_string().contains("text"), "{error}");
        assert!(journal.checkpoints.is_empty());
        assert_eq!(rt.submits.load(Ordering::SeqCst), 0);
        // Default policy: the text class is allowed on the CPU, the request asks for CpuOnly.
        let rt = ScriptRuntime::new(vec![Ok(text("done", FinishReason::Completed, Some(1)))]);
        let mut journal = RecordingJournal::default();
        let outcome = run(&rt, &tools, &mut journal, &job, &manifest, false, CancellationToken::new(), &now).await.unwrap();
        assert!(matches!(outcome, RunOutcome::Finished { steps: 1, .. }), "{outcome:?}");
        assert_eq!(*rt.preferences.lock().unwrap_or_else(|e| e.into_inner()), vec![DevicePreference::CpuOnly]);
    }

    #[tokio::test]
    async fn a_query_needs_no_approval_and_an_already_approved_review_does_not_wait() {
        let job = job();
        let clock = Clock::fixed(1_000);
        let now = || clock.now();
        let manifest = make_manifest(TOOLS, 5, 60_000, 5, 1_000);
        // a query: the host says it needs no approval, the port is not asked
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.list", Some(1))), Ok(text("done", FinishReason::Completed, Some(1)))]);
        let tools = FakeTools::ok();
        let mut journal = RecordingJournal::default();
        let approval = ScriptApproval::new(vec![ApprovalDecision::Rejected]);
        let outcome = run_approved(&rt, &tools, &mut journal, &job, &manifest, &approval, &now).await.unwrap();
        assert!(matches!(outcome, RunOutcome::Finished { steps: 2, .. }), "{outcome:?}");
        assert!(approval.requested().is_empty(), "a query asks no person");
        assert_eq!(*tools.approvals.lock().unwrap_or_else(|e| e.into_inner()), vec![false]);
        // the ledger already holds APPROVED for the same review: the loop does not wait again
        // (the scripted decision would be Rejected)
        let rt = ScriptRuntime::new(vec![Ok(tool_call_response("tasks.check", Some(1))), Ok(text("done", FinishReason::Completed, Some(1)))]);
        let tools = FakeTools::writing();
        let mut journal = RecordingJournal::default();
        let approval = ScriptApproval::already_approved();
        let outcome = run_approved(&rt, &tools, &mut journal, &job, &manifest, &approval, &now).await.unwrap();
        assert!(matches!(outcome, RunOutcome::Finished { steps: 2, .. }), "{outcome:?}");
        assert_eq!(journal.events[0]["approval"], Value::String("APPROVED".into()));
    }
}

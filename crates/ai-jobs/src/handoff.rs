//! Handoff of a job to a second agent (WP6; plan 4., 6. and 10.2 pont; D3, AC-07).
//!
//! The handoff is **one level** (D3): a first run hands its state to a second run, and the second
//! run gives responsibility back; it does not hand off again. The payload carries the three
//! things the plan names: the `state` passed on, the `responsibility` (the implementation that
//! takes over) and the `return_to` (the implementation that gets responsibility back).
//!
//! The crate is L2 and does not depend on `cfa4-store` (D-I), so `run_history` is a port here:
//! [`RunRecord`] mirrors the `cfa4_store::tasks::RunRecord` fields (same names and bounds) and
//! [`RunHistory`] is bound to `TaskStore::record_run` in WP7. [`handoff_run`] runs the first
//! job, records its run, closes its audit chain with one `ai.job.handoff` event that follows
//! the last step event on the chain, then runs the second job with the handoff state as its
//! observation and records its run (AC-07). Each run keeps its own audit chain; the first one
//! is closed by the handoff event, and the second run starts its own chain.
//!
//! A cancelled first run is recorded, but no handoff event is written and the second run does
//! not start: there is no handoff to close.

use async_trait::async_trait;
use cfa4_ai_runtime_api::InferenceRuntime;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use crate::audit::AuditChain;
use crate::error::AiJobsError;
use crate::job::{AiJobSpec, MAX_IMPLEMENTATION, valid_name};
use crate::run::{RunInput, RunOutcome, run_job};
use crate::step::Step;
use crate::store::{Checkpoint, JobJournal};
use crate::tool::ToolHost;

/// Largest handoff state accepted (hostile input bound), in bytes.
pub const MAX_HANDOFF_STATE_BYTES: usize = 64 * 1024;

/// The handoff payload: state, responsibility, return (plan 10.2). One level (D3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Handoff {
    /// The state passed to the second agent; it becomes the second run's first observation.
    pub state: String,
    /// The implementation that takes responsibility after the handoff (for example `local-llm`).
    pub responsibility: String,
    /// The implementation that gets responsibility back when the second run returns.
    pub return_to: String,
}

impl Handoff {
    /// A handoff payload; every field is checked (see [`Handoff::validate`]).
    pub fn new(state: &str, responsibility: &str, return_to: &str) -> Result<Self, AiJobsError> {
        let handoff = Self { state: state.to_owned(), responsibility: responsibility.to_owned(), return_to: return_to.to_owned() };
        handoff.validate()?;
        Ok(handoff)
    }

    /// Every problem with this handoff; `Ok(())` when it is usable.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        if self.state.is_empty() || self.state.len() > MAX_HANDOFF_STATE_BYTES {
            return Err(AiJobsError::HandoffField("state"));
        }
        if !valid_name(&self.responsibility, MAX_IMPLEMENTATION) {
            return Err(AiJobsError::HandoffField("responsibility"));
        }
        if !valid_name(&self.return_to, MAX_IMPLEMENTATION) {
            return Err(AiJobsError::HandoffField("returnTo"));
        }
        Ok(())
    }
}

/// One finished run, as `tasks.run_history` keeps it. It mirrors
/// `cfa4_store::tasks::RunRecord` with the same field names and bounds; the L2 crate cannot depend
/// on `cfa4-store` (D-I), and the WP7 adapter maps this value to the store type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunRecord {
    /// The job's task id (`<prefix>-<uuid>-<n>`, at most 256 bytes).
    pub task_id: String,
    /// The implementation that ran (at most 128 bytes).
    pub implementation: String,
    /// The execution path that ran (at most 128 bytes).
    pub path: String,
    /// The hardware fingerprint (at most 256 bytes).
    pub hardware: String,
    /// The input size in bytes.
    pub input_bytes: u64,
    /// How long the run took, in milliseconds.
    pub duration_ms: u64,
    /// Peak RAM in bytes; 0 when the run measured none.
    pub peak_ram_bytes: u64,
    /// Peak VRAM in bytes; 0 when the run measured none.
    pub peak_vram_bytes: u64,
}

impl RunRecord {
    /// Every problem with this record; `Ok(())` when it fits `tasks.run_history` (the same
    /// bounds `TaskStore::record_run` checks).
    pub fn validate(&self) -> Result<(), AiJobsError> {
        if self.task_id.is_empty() || self.task_id.len() > 256 {
            return Err(AiJobsError::RunRecordField("taskId"));
        }
        if self.implementation.is_empty() || self.implementation.len() > 128 {
            return Err(AiJobsError::RunRecordField("implementation"));
        }
        if self.path.len() > 128 {
            return Err(AiJobsError::RunRecordField("path"));
        }
        if self.hardware.len() > 256 {
            return Err(AiJobsError::RunRecordField("hardware"));
        }
        Ok(())
    }
}

/// The port to `tasks.run_history` (D6: bound to `TaskStore::record_run` in WP7). Unlike
/// `JobJournal`, a refused record is an error: AC-07 requires both runs to be in `run_history`.
#[async_trait]
pub trait RunHistory: Send + Sync {
    /// Append one finished run to `tasks.run_history`.
    async fn record_run(&self, run: &RunRecord) -> Result<(), AiJobsError>;
}

/// What the two runs of a handoff need: the first run, the second run (its `observation` is
/// replaced by the handoff state) and the `run_history` fields that come from the caller.
pub struct HandoffRuns<'a> {
    /// The first run (the agent that hands off).
    pub first: RunInput<'a>,
    /// The second run (the agent that takes responsibility); its `observation` is ignored, the
    /// handoff state becomes its first observation.
    pub second: RunInput<'a>,
    /// The execution path that ran (reference or a result-preserving switch).
    pub path: &'a str,
    /// A fingerprint of the hardware the runs ran on.
    pub hardware: &'a str,
}

/// What [`handoff_run`] produced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffOutcome {
    /// The first run's outcome.
    pub first: RunOutcome,
    /// The second run's outcome; `None` when the first run was cancelled and no handoff happened.
    pub second: Option<RunOutcome>,
}

/// Runs the handoff: the first run, its `run_history` record, the closing event of its audit
/// chain (`ai.job.handoff`), then the second run with the handoff state as its observation and
/// its own `run_history` record (AC-07, D3).
///
/// The two runs share `cancel` and the caller's clock (`now_ms`, UTC milliseconds). A cancelled
/// first run is recorded, but writes no handoff event and starts no second run. The crate
/// measures no hardware: `input_bytes` is the observation size, `duration_ms` comes from the
/// caller's clock, and the peak RAM/VRAM values stay 0.
pub async fn handoff_run(
    runtime: &dyn InferenceRuntime,
    tools: &dyn ToolHost,
    journal: &mut dyn JobJournal,
    history: &dyn RunHistory,
    runs: HandoffRuns<'_>,
    handoff: &Handoff,
    cancel: CancellationToken,
    now_ms: &(dyn Fn() -> u64 + Send + Sync),
) -> Result<HandoffOutcome, AiJobsError> {
    handoff.validate()?;
    let first_job = runs.first.job;
    let first_observation_bytes = u64::try_from(runs.first.observation.len()).unwrap_or(u64::MAX);
    let first_start = runs.first.start_ms;
    let (first_outcome, last_audit) = {
        let mut probe = ChainProbe { inner: &mut *journal, last_audit: None };
        let outcome = run_job(runtime, tools, &mut probe, runs.first.clone(), cancel.clone(), now_ms).await?;
        (outcome, probe.last_audit.take())
    };
    let first_record = run_record(first_job, first_observation_bytes, runs.path, runs.hardware, first_start, now_ms());
    first_record.validate()?;
    history.record_run(&first_record).await?;

    let RunOutcome::Finished { .. } = &first_outcome else {
        // The first run was cancelled at a step boundary: no handoff, no closing event.
        return Ok(HandoffOutcome { first: first_outcome, second: None });
    };

    // Close the first run's audit chain: one `ai.job.handoff` event after the last step event.
    let mut chain = match &last_audit {
        Some(last) => AuditChain::continue_after(last)?,
        None => AuditChain::new(),
    };
    let event = chain.next("ai.job.handoff", handoff_fields(&first_job.task_id, handoff))?;
    journal.audit(&event);

    // The second run starts from the handoff state and is recorded in `run_history` too.
    let second_job = runs.second.job;
    let second_start = runs.second.start_ms;
    let second_observation_bytes = u64::try_from(handoff.state.len()).unwrap_or(u64::MAX);
    let second_input = RunInput { observation: &handoff.state, ..runs.second.clone() };
    let second_outcome = run_job(runtime, tools, &mut *journal, second_input, cancel, now_ms).await?;
    let second_record = run_record(second_job, second_observation_bytes, runs.path, runs.hardware, second_start, now_ms());
    second_record.validate()?;
    history.record_run(&second_record).await?;

    Ok(HandoffOutcome { first: first_outcome, second: Some(second_outcome) })
}

/// A journal wrapper that remembers the last audit event of the run, so the handoff can append
/// the closing event to the same chain.
struct ChainProbe<'a> {
    inner: &'a mut dyn JobJournal,
    last_audit: Option<Value>,
}

impl JobJournal for ChainProbe<'_> {
    fn checkpoint(&mut self, checkpoint: &Checkpoint) {
        self.inner.checkpoint(checkpoint);
    }
    fn step(&mut self, step: &Step) {
        self.inner.step(step);
    }
    fn audit(&mut self, event: &Value) {
        self.last_audit = Some(event.clone());
        self.inner.audit(event);
    }
}

fn run_record(job: &AiJobSpec, input_bytes: u64, path: &str, hardware: &str, start_ms: u64, end_ms: u64) -> RunRecord {
    RunRecord {
        task_id: job.task_id.clone(),
        implementation: job.implementation.clone(),
        path: path.to_owned(),
        hardware: hardware.to_owned(),
        input_bytes,
        duration_ms: end_ms.saturating_sub(start_ms),
        peak_ram_bytes: 0,
        peak_vram_bytes: 0,
    }
}

fn handoff_fields(task_id: &str, handoff: &Handoff) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("task_id".into(), Value::String(task_id.to_owned()));
    fields.insert("state".into(), Value::String(handoff.state.clone()));
    fields.insert("responsibility".into(), Value::String(handoff.responsibility.clone()));
    fields.insert("return_to".into(), Value::String(handoff.return_to.clone()));
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use cfa4_ai_runtime_api::{
        DeviceDescriptor, FinishReason, InferenceOutput, InferenceRequest, InferenceResponse, InferenceStream, InferenceUsage, JobId, ModelId, ModelStatus,
        RuntimeConfig, RuntimeError, RuntimeHealth, RuntimeState, RuntimeVersion,
    };
    use serde_json::json;

    use crate::agent::{AgentManifest, Limits};
    use crate::step::ToolResult;

    struct ScriptRuntime {
        script: Mutex<VecDeque<InferenceResponse>>,
        submits: Mutex<usize>,
    }

    impl ScriptRuntime {
        fn new(texts: &[&str]) -> Self {
            let script = texts
                .iter()
                .map(|content| InferenceResponse {
                    job_id: "job".into(),
                    output: InferenceOutput::Text { content: (*content).to_owned() },
                    finish_reason: FinishReason::Completed,
                    usage: Some(InferenceUsage { input_tokens: Some(1), output_tokens: Some(1), elapsed_ms: 1, peak_ram_bytes: None, peak_vram_bytes: None }),
                    device_used: Some("cpu0".into()),
                    device_requested: None,
                    warnings: Vec::new(),
                })
                .collect();
            Self { script: Mutex::new(script), submits: Mutex::new(0) }
        }

        fn submits(&self) -> usize {
            self.submits.lock().map(|s| *s).unwrap_or(0)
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
        async fn submit(&self, _request: InferenceRequest, _cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
            if let Ok(mut submits) = self.submits.lock() {
                *submits += 1;
            }
            let popped = self.script.lock().map(|mut s| s.pop_front()).unwrap_or_else(|_| None);
            popped.ok_or_else(|| RuntimeError::EngineCrashed("script exhausted".into()))
        }
        async fn submit_stream(&self, _request: InferenceRequest, _cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
            Err(RuntimeError::EngineCrashed("stream not scripted".into()))
        }
        async fn cancel_job(&self, _job_id: &JobId) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn shutdown(&self) -> Result<(), RuntimeError> {
            Ok(())
        }
    }

    struct NoTools;

    #[async_trait]
    impl ToolHost for NoTools {
        fn needs_approval(&self, _tool: &str) -> bool {
            false
        }
        async fn call(&self, tool: &str, _input: &Value, _approved: bool) -> ToolResult {
            ToolResult { ok: false, output: Value::Null, error: Some(format!("no tool `{tool}`")) }
        }
    }

    #[derive(Default)]
    struct RecordingJournal {
        steps: Vec<Step>,
        events: Vec<Value>,
    }

    impl JobJournal for RecordingJournal {
        fn checkpoint(&mut self, _checkpoint: &Checkpoint) {}
        fn step(&mut self, step: &Step) {
            self.steps.push(step.clone());
        }
        fn audit(&mut self, event: &Value) {
            self.events.push(event.clone());
        }
    }

    #[derive(Default)]
    struct RecordingHistory {
        runs: Mutex<Vec<RunRecord>>,
        fail: bool,
    }

    impl RecordingHistory {
        fn runs(&self) -> Vec<RunRecord> {
            self.runs.lock().map(|r| r.clone()).unwrap_or_default()
        }
    }

    #[async_trait]
    impl RunHistory for RecordingHistory {
        async fn record_run(&self, run: &RunRecord) -> Result<(), AiJobsError> {
            if self.fail {
                return Err(AiJobsError::History("the store refused the record".into()));
            }
            if let Ok(mut runs) = self.runs.lock() {
                runs.push(run.clone());
            }
            Ok(())
        }
    }

    fn manifest() -> AgentManifest {
        AgentManifest {
            version: crate::MANIFEST_VERSION,
            role: "assistant".into(),
            instruction: "Solve the job.".into(),
            model: "local-llm-7b".into(),
            tools: Vec::new(),
            limits: Limits { max_steps: 3, wall_time_ms: 60_000, max_tool_calls: 0, max_output_tokens: 1_000 },
        }
    }

    fn job(asset: &str, implementation: &str) -> AiJobSpec {
        AiJobSpec::new("media.summary", implementation, &AiJobSpec::make_task_id("ai-job", asset, 1).unwrap(), json!({})).unwrap()
    }

    const ASSET_A: &str = "0190a000-0000-7000-8000-000000000001";
    const ASSET_B: &str = "0190a000-0000-7000-8000-000000000002";

    fn run_input<'a>(job: &'a AiJobSpec, manifest: &'a AgentManifest, observation: &'a str, start_ms: u64) -> RunInput<'a> {
        RunInput { job, manifest, observation, stream: false, start_ms, approval: None }
    }

    fn handoff() -> Handoff {
        Handoff::new("first answer: the timeline has 3 clips", "remote-llm", "local-llm").unwrap()
    }

    #[tokio::test]
    async fn a_handoff_records_both_runs_and_closes_the_first_audit_chain() {
        let rt = ScriptRuntime::new(&["first done", "second done"]);
        let tools = NoTools;
        let mut journal = RecordingJournal::default();
        let history = RecordingHistory::default();
        let first_job = job(ASSET_A, "local-llm");
        let second_job = job(ASSET_B, "remote-llm");
        let manifest = manifest();
        let handoff = handoff();
        let now = || 2_000u64;
        let runs = HandoffRuns {
            first: run_input(&first_job, &manifest, "the timeline has 3 clips", 1_000),
            second: run_input(&second_job, &manifest, "", 1_500),
            path: "reference",
            hardware: "cpu0-16gb",
        };

        let outcome = handoff_run(&rt, &tools, &mut journal, &history, runs, &handoff, CancellationToken::new(), &now).await.unwrap();

        assert!(matches!(outcome.first, RunOutcome::Finished { steps: 1, .. }), "{outcome:?}");
        assert!(matches!(outcome.second, Some(RunOutcome::Finished { steps: 1, .. })), "{outcome:?}");
        assert_eq!(rt.submits(), 2, "both runs asked the model once");

        // AC-07: both runs are in run_history
        let runs = history.runs();
        assert_eq!(runs.len(), 2);
        assert_eq!((runs[0].task_id.as_str(), runs[0].implementation.as_str()), (first_job.task_id.as_str(), "local-llm"));
        assert_eq!((runs[1].task_id.as_str(), runs[1].implementation.as_str()), (second_job.task_id.as_str(), "remote-llm"));
        assert_eq!((runs[0].path.as_str(), runs[0].hardware.as_str()), ("reference", "cpu0-16gb"));
        assert_eq!((runs[0].input_bytes, runs[0].duration_ms), ("the timeline has 3 clips".len() as u64, 1_000));
        assert_eq!((runs[1].input_bytes, runs[1].duration_ms), (handoff.state.len() as u64, 500));

        // the second run starts from the handoff state
        assert_eq!(journal.steps.len(), 2);
        assert_eq!(journal.steps[0].observation, "the timeline has 3 clips");
        assert_eq!(journal.steps[1].observation, handoff.state);

        // the first run's audit chain is closed by the handoff event
        let actions: Vec<&str> = journal.events.iter().filter_map(|e| e["action"].as_str()).collect();
        assert_eq!(actions, vec!["ai.job.step", "ai.job.handoff", "ai.job.step"]);
        let handoff_event = &journal.events[1];
        assert_eq!(handoff_event["seq"], json!(2));
        assert_eq!(handoff_event["prev_hash"], journal.events[0]["hash"]);
        assert_eq!(handoff_event["task_id"], json!(first_job.task_id));
        assert_eq!(handoff_event["state"], json!(handoff.state));
        assert_eq!(handoff_event["responsibility"], json!("remote-llm"));
        assert_eq!(handoff_event["return_to"], json!("local-llm"));
        let hash = cfa4_audit::event_hash(handoff_event).unwrap();
        assert_eq!(handoff_event["hash"], json!(cfa4_audit::to_hex(&hash)));
        // the second run starts its own chain
        assert_eq!(journal.events[2]["seq"], json!(1));
        assert_eq!(journal.events[2]["prev_hash"], json!("0".repeat(64)));
    }

    #[tokio::test]
    async fn same_scripted_handoff_gives_the_same_events_and_records() {
        let manifest = manifest();
        let first_job = job(ASSET_A, "local-llm");
        let second_job = job(ASSET_B, "remote-llm");
        let now = || 2_000u64;
        let mut seen = Vec::new();
        for _ in 0..2 {
            let rt = ScriptRuntime::new(&["first done", "second done"]);
            let tools = NoTools;
            let mut journal = RecordingJournal::default();
            let history = RecordingHistory::default();
            let runs = HandoffRuns {
                first: run_input(&first_job, &manifest, "the timeline has 3 clips", 1_000),
                second: run_input(&second_job, &manifest, "", 1_500),
                path: "reference",
                hardware: "cpu0-16gb",
            };
            handoff_run(&rt, &tools, &mut journal, &history, runs, &handoff(), CancellationToken::new(), &now).await.unwrap();
            seen.push((journal.events, history.runs()));
        }
        assert_eq!(seen[0], seen[1], "same scripted answers, same audit events and records");
    }

    #[tokio::test]
    async fn a_cancelled_first_run_is_recorded_but_does_not_hand_off() {
        let rt = ScriptRuntime::new(&["never"]);
        let tools = NoTools;
        let mut journal = RecordingJournal::default();
        let history = RecordingHistory::default();
        let first_job = job(ASSET_A, "local-llm");
        let second_job = job(ASSET_B, "remote-llm");
        let manifest = manifest();
        let now = || 2_000u64;
        let cancel = CancellationToken::new();
        cancel.cancel();
        let runs = HandoffRuns {
            first: run_input(&first_job, &manifest, "the timeline has 3 clips", 1_000),
            second: run_input(&second_job, &manifest, "ignored", 1_500),
            path: "reference",
            hardware: "cpu0-16gb",
        };

        let outcome = handoff_run(&rt, &tools, &mut journal, &history, runs, &handoff(), cancel, &now).await.unwrap();

        assert_eq!(outcome.first, RunOutcome::Cancelled { steps: 0 });
        assert_eq!(outcome.second, None);
        assert_eq!(rt.submits(), 0, "no second run started");
        assert!(journal.events.is_empty(), "no handoff event");
        assert_eq!(history.runs().len(), 1, "the first run is still in run_history");
        assert_eq!(history.runs()[0].task_id, first_job.task_id);
    }

    #[test]
    fn bad_handoff_or_record_fields_get_stable_codes() {
        let bad = Handoff::new("", "remote-llm", "local-llm").unwrap_err();
        assert_eq!(bad.code(), "AIJOB_HANDOFF_FIELD");
        let bad = Handoff::new("state", "Remote-LLM", "local-llm").unwrap_err();
        assert_eq!(bad.code(), "AIJOB_HANDOFF_FIELD");
        let bad = Handoff::new("state", "remote-llm", "").unwrap_err();
        assert_eq!(bad.code(), "AIJOB_HANDOFF_FIELD");
        let bad = Handoff::new(&"x".repeat(MAX_HANDOFF_STATE_BYTES + 1), "remote-llm", "local-llm").unwrap_err();
        assert_eq!(bad.code(), "AIJOB_HANDOFF_FIELD");
        let hostile = r#"{"state":"s","responsibility":"a","returnTo":"b","extra":1}"#;
        assert!(serde_json::from_str::<Handoff>(hostile).is_err());

        let mut record = RunRecord {
            task_id: "t".into(),
            implementation: "impl".into(),
            path: "reference".into(),
            hardware: "cpu0".into(),
            input_bytes: 1,
            duration_ms: 1,
            peak_ram_bytes: 0,
            peak_vram_bytes: 0,
        };
        assert_eq!(record.validate(), Ok(()));
        record.task_id = String::new();
        assert_eq!(record.validate().unwrap_err().code(), "AIJOB_RUN_RECORD");
        record.task_id = "t".into();
        record.implementation = "x".repeat(129);
        assert_eq!(record.validate().unwrap_err().code(), "AIJOB_RUN_RECORD");
        record.implementation = "impl".into();
        record.path = "p".repeat(129);
        assert_eq!(record.validate().unwrap_err().code(), "AIJOB_RUN_RECORD");
        record.path = "reference".into();
        record.hardware = "h".repeat(257);
        assert_eq!(record.validate().unwrap_err().code(), "AIJOB_RUN_RECORD");
    }

    #[tokio::test]
    async fn a_refused_history_record_stops_the_handoff() {
        let rt = ScriptRuntime::new(&["first done", "second done"]);
        let tools = NoTools;
        let mut journal = RecordingJournal::default();
        let history = RecordingHistory { fail: true, ..RecordingHistory::default() };
        let first_job = job(ASSET_A, "local-llm");
        let second_job = job(ASSET_B, "remote-llm");
        let manifest = manifest();
        let now = || 2_000u64;
        let runs = HandoffRuns {
            first: run_input(&first_job, &manifest, "the timeline has 3 clips", 1_000),
            second: run_input(&second_job, &manifest, "", 1_500),
            path: "reference",
            hardware: "cpu0-16gb",
        };

        let error = handoff_run(&rt, &tools, &mut journal, &history, runs, &handoff(), CancellationToken::new(), &now).await.unwrap_err();

        assert_eq!(error.code(), "AIJOB_HISTORY");
        assert_eq!(rt.submits(), 1, "the second run did not start without the first record");
        assert!(journal.events.iter().all(|e| e["action"] != json!("ai.job.handoff")), "no handoff event");
    }
}

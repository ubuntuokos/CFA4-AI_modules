//! What the interface sees of an AI job (J13; CFA4-AI-UTEMTERV 12.5; ADR-0008 §6 and §9; AC-25).
//!
//! - [`ResumeRecord`]: a paused job continues from its checkpoint. The record keeps the asset of
//!   every finished node; [`ResumeRecord::done_for`] checks it against the plan and gives the
//!   `done` map of [`crate::chain::PlanRunInput`], so finished nodes are not run again. A finished
//!   Apply is never in it: a job that applied is not resumed, it is done.
//! - [`ProgressCaps`] / [`offer_progress`]: progress and preview are offered only when the worker's
//!   handshake says it can give them; nothing is invented.
//! - [`OutlookReport`]: the time as a **range** and a category (the user's two thresholds), the
//!   execution path and whether it is not the reference path, from the `cfa4-tasks` [`Plan`].
//! - [`MarkedResult`]: the result asset carries the "AI-modified" mark (`watermarked`, EU AI Act
//!   Art. 50). The mark cannot be built off and a document with `aiModified: false` is refused, so
//!   it cannot be removed through this crate (AC-25).
//! - [`JobErrorCode`]: the worker error codes of the SDK host report, stable (AC-25).
//! - [`Diagnostics`] / [`record_diagnostics`]: the VRAM peak and the worker's error in the audit log.
//! - [`JobView`]: the fields the interface reads from `tasks.list`.

use std::collections::BTreeMap;

use cfa4_tasks::{Estimate, ExecutionPath, Outlook, OutlookSettings, Plan};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::json;

use crate::audit::AuditChain;
use crate::chain::{AiPlan, ChainStage, asset_ref_ok, emit};
use crate::class::{FailureKind, JobPhase};
use crate::error::AiJobsError;
use crate::store::JobJournal;

/// Longest worker error text kept in the log.
pub const MAX_DIAG_TEXT: usize = 512;

/// The assets of the nodes a paused job had finished.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResumeRecord {
    /// Node id → the asset reference it produced.
    pub assets: BTreeMap<String, String>,
}

impl ResumeRecord {
    /// The `done` map for a resumed run of `plan`. Refused: a node that is not in the plan, the
    /// Apply node (an applied job is done, not paused), a bad asset reference.
    pub fn done_for(&self, plan: &AiPlan) -> Result<BTreeMap<String, String>, AiJobsError> {
        for (id, reference) in &self.assets {
            let Some(node) = plan.nodes.iter().find(|n| &n.id == id) else {
                return Err(AiJobsError::Report("the resume record names a node the plan does not have"));
            };
            if node.stage == ChainStage::Apply {
                return Err(AiJobsError::Report("the Apply node is never resumed: an applied job is done"));
            }
            if !asset_ref_ok(reference) {
                return Err(AiJobsError::AssetRef);
            }
        }
        Ok(self.assets.clone())
    }
}

/// What the worker's handshake says it can give.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressCaps {
    /// The worker reports progress.
    pub progress: bool,
    /// The worker gives a preview.
    pub preview: bool,
}

/// One update from the worker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressUpdate {
    /// Progress in thousandths (0..=1000), if the worker sent it.
    pub permille: Option<u16>,
    /// A preview asset, if the worker sent one.
    pub preview: Option<String>,
}

/// What the interface may show: only what the worker can give.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressInfo {
    /// Progress in thousandths, clamped to 1000.
    pub permille: Option<u16>,
    /// A preview asset reference.
    pub preview: Option<String>,
}

/// Keeps from `update` only what `caps` says the worker can give; a bad preview reference is dropped.
pub fn offer_progress(caps: ProgressCaps, update: &ProgressUpdate) -> ProgressInfo {
    ProgressInfo {
        permille: if caps.progress { update.permille.map(|p| p.min(1000)) } else { None },
        preview: if caps.preview { update.preview.clone().filter(|p| asset_ref_ok(p)) } else { None },
    }
}

/// The time and the path the person is told before a task starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookReport {
    /// The category by the person's two thresholds; `None` when the time is unknown.
    pub category: Option<Outlook>,
    /// The lower end of the estimate in seconds; never a single promised number.
    pub min_s: Option<u64>,
    /// The upper end of the estimate in seconds.
    pub max_s: Option<u64>,
    /// The path the decision names; `None` when none can run.
    pub path: Option<String>,
    /// True when that path is not the reference path (the result may differ within its tolerance).
    pub not_reference: bool,
}

impl OutlookReport {
    /// The report of `plan` for `paths` and the person's thresholds.
    pub fn of(plan: &Plan, paths: &[ExecutionPath], settings: &OutlookSettings) -> Self {
        let estimate: Option<Estimate> = plan.estimate();
        let path = plan.path().map(str::to_owned);
        let not_reference = path.as_deref().is_some_and(|id| paths.iter().any(|p| p.id == id && !p.reference));
        Self { category: plan.outlook(settings), min_s: estimate.map(|e| e.min_s), max_s: estimate.map(|e| e.max_s), path, not_reference }
    }
}

/// The "AI-modified" mark: always `true`. It cannot be made `false`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiModified;

impl Serialize for AiModified {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for AiModified {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if bool::deserialize(deserializer)? { Ok(Self) } else { Err(D::Error::custom("the AI-modified mark cannot be removed")) }
    }
}

/// A result asset with its mark.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MarkedResult {
    /// The asset reference.
    pub asset: String,
    /// The mark (EU AI Act Art. 50); always present and always true.
    pub ai_modified: AiModified,
}

impl MarkedResult {
    /// Marks `asset`. There is no way to build a result without the mark.
    pub fn new(asset: &str) -> Result<Self, AiJobsError> {
        if !asset_ref_ok(asset) {
            return Err(AiJobsError::AssetRef);
        }
        Ok(Self { asset: asset.to_owned(), ai_modified: AiModified })
    }

    /// Always `true` (the `watermarked` flag the interface and the exports read).
    pub fn watermarked(&self) -> bool {
        true
    }
}

/// The error codes of the SDK host report (`host.schema.json`), stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobErrorCode {
    /// Out of memory.
    Oom,
    /// A bad input or parameter.
    InvalidInput,
    /// The model could not be loaded or ran wrong.
    ModelError,
    /// The model is missing.
    ModelMissing,
    /// Not supported.
    Unsupported,
    /// A protocol violation.
    Protocol,
    /// The worker crashed.
    Crash,
}

impl JobErrorCode {
    /// The stable code text, as in the SDK schema.
    pub fn code(self) -> &'static str {
        match self {
            Self::Oom => "oom",
            Self::InvalidInput => "invalid_input",
            Self::ModelError => "model_error",
            Self::ModelMissing => "model_missing",
            Self::Unsupported => "unsupported",
            Self::Protocol => "protocol",
            Self::Crash => "crash",
        }
    }

    /// The worker code of a job failure; `None` for a failure that is not the worker's (a timeout,
    /// the database, a missing acceptance, a security refusal): the interface shows the failure itself.
    pub fn from_failure(failure: FailureKind) -> Option<Self> {
        match failure {
            FailureKind::WorkerCrash => Some(Self::Crash),
            FailureKind::OutOfMemory => Some(Self::Oom),
            FailureKind::ModelIntegrity => Some(Self::ModelError),
            FailureKind::InvalidRequest => Some(Self::InvalidInput),
            FailureKind::Timeout | FailureKind::LicenseMissing | FailureKind::SecurityRejected | FailureKind::DatabaseUnavailable => None,
        }
    }
}

/// What goes into the log after a run: the VRAM peak and the worker's error.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    /// The VRAM peak in bytes, if measured.
    pub peak_vram_bytes: Option<u64>,
    /// The worker's error code, if it failed.
    pub code: Option<JobErrorCode>,
    /// The worker's error text; cut and cleaned before it is logged.
    pub message: Option<String>,
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_DIAG_TEXT).collect()
}

/// Puts the diagnostics in the audit chain as one `ai.job.diagnostics` event.
pub fn record_diagnostics(diag: &Diagnostics, task_id: &str, journal: &mut dyn JobJournal, chain: &mut AuditChain) -> Result<(), AiJobsError> {
    emit(
        chain,
        journal,
        "ai.job.diagnostics",
        json!({
            "task_id": task_id,
            "peak_vram_bytes": diag.peak_vram_bytes,
            "code": diag.code.map(JobErrorCode::code),
            "message": diag.message.as_deref().map(clean),
        }),
    )
}

/// The fields the interface reads from `tasks.list` for one AI job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    /// The task id.
    pub task_id: String,
    /// The AI phase.
    pub phase: JobPhase,
    /// The time and path before the start.
    pub outlook: Option<OutlookReport>,
    /// What the worker can show of the run.
    pub progress: ProgressInfo,
    /// The worker error code of a failed job.
    pub error_code: Option<JobErrorCode>,
    /// Always `true` for an AI result.
    pub watermarked: bool,
    /// True when the job is paused (the task state; the phase is kept for the resume).
    pub paused: bool,
}

impl JobView {
    /// The view of one job. `watermarked` is always `true`.
    pub fn new(task_id: &str, phase: JobPhase, failure: Option<FailureKind>, paused: bool) -> Self {
        Self {
            task_id: task_id.to_owned(),
            phase,
            outlook: None,
            progress: ProgressInfo::default(),
            error_code: failure.and_then(JobErrorCode::from_failure),
            watermarked: true,
            paused,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_tasks::{Assessment, Confidence, Decision, Fit, Provider};
    use serde_json::Value;

    use crate::chain::PlanNode;
    use crate::step::Step;
    use crate::store::Checkpoint;

    fn node(id: &str, stage: ChainStage, deps: &[&str]) -> PlanNode {
        PlanNode { id: id.into(), capability: "align.english".into(), stage, depends_on: deps.iter().map(|d| (*d).to_owned()).collect(), chunk: None }
    }

    fn plan() -> AiPlan {
        AiPlan {
            nodes: vec![
                node("a", ChainStage::Analysis, &[]),
                node("p", ChainStage::Proposal, &["a"]),
                node("v", ChainStage::Preview, &["p"]),
                node("x", ChainStage::Apply, &["v"]),
            ],
        }
    }

    #[test]
    fn a_resume_record_is_checked_against_the_plan() {
        let ok = ResumeRecord { assets: [("a".to_owned(), "asset:a".to_owned())].into() };
        assert_eq!(ok.done_for(&plan()).unwrap().len(), 1);
        assert_eq!(ResumeRecord::default().done_for(&plan()).unwrap().len(), 0);
        let unknown = ResumeRecord { assets: [("zz".to_owned(), "asset:z".to_owned())].into() };
        assert_eq!(unknown.done_for(&plan()).unwrap_err().code(), "AIJOB_REPORT");
        let apply = ResumeRecord { assets: [("x".to_owned(), "asset:x".to_owned())].into() };
        assert_eq!(apply.done_for(&plan()).unwrap_err().code(), "AIJOB_REPORT");
        let bad = ResumeRecord { assets: [("a".to_owned(), "bad\nref".to_owned())].into() };
        assert_eq!(bad.done_for(&plan()).unwrap_err().code(), "AIJOB_ASSET_REF");
        assert!(serde_json::from_str::<ResumeRecord>(r#"{"assets":{},"extra":1}"#).is_err());
    }

    #[test]
    fn progress_and_preview_are_offered_only_when_the_worker_can_give_them() {
        let update = ProgressUpdate { permille: Some(2000), preview: Some("asset:p".into()) };
        let none = offer_progress(ProgressCaps::default(), &update);
        assert_eq!(none, ProgressInfo::default());
        let progress = offer_progress(ProgressCaps { progress: true, preview: false }, &update);
        assert_eq!((progress.permille, progress.preview), (Some(1000), None));
        let both = offer_progress(ProgressCaps { progress: true, preview: true }, &update);
        assert_eq!(both.preview.as_deref(), Some("asset:p"));
        let bad = offer_progress(ProgressCaps { progress: true, preview: true }, &ProgressUpdate { permille: None, preview: Some("a\nb".into()) });
        assert_eq!(bad, ProgressInfo::default());
    }

    // AC-25: the mark cannot be removed.
    #[test]
    fn the_ai_modified_mark_cannot_be_removed() {
        let result = MarkedResult::new("asset:r").unwrap();
        assert!(result.watermarked());
        let text = serde_json::to_string(&result).unwrap();
        assert!(text.contains(r#""aiModified":true"#));
        assert_eq!(serde_json::from_str::<MarkedResult>(&text).unwrap(), result);
        assert!(serde_json::from_str::<MarkedResult>(r#"{"asset":"asset:r","aiModified":false}"#).is_err());
        assert!(serde_json::from_str::<MarkedResult>(r#"{"asset":"asset:r"}"#).is_err());
        assert_eq!(MarkedResult::new("").unwrap_err().code(), "AIJOB_ASSET_REF");
        assert!(JobView::new("t", JobPhase::Running, None, false).watermarked);
    }

    // AC-25: the error codes are stable and are the SDK's.
    #[test]
    fn the_error_codes_are_stable_and_match_the_sdk() {
        for (code, text) in [
            (JobErrorCode::Oom, "oom"),
            (JobErrorCode::InvalidInput, "invalid_input"),
            (JobErrorCode::ModelError, "model_error"),
            (JobErrorCode::ModelMissing, "model_missing"),
            (JobErrorCode::Unsupported, "unsupported"),
            (JobErrorCode::Protocol, "protocol"),
            (JobErrorCode::Crash, "crash"),
        ] {
            assert_eq!(code.code(), text);
            assert_eq!(serde_json::to_value(code).unwrap(), Value::String(text.into()));
        }
        assert_eq!(JobErrorCode::from_failure(FailureKind::WorkerCrash), Some(JobErrorCode::Crash));
        assert_eq!(JobErrorCode::from_failure(FailureKind::OutOfMemory), Some(JobErrorCode::Oom));
        assert_eq!(JobErrorCode::from_failure(FailureKind::ModelIntegrity), Some(JobErrorCode::ModelError));
        assert_eq!(JobErrorCode::from_failure(FailureKind::InvalidRequest), Some(JobErrorCode::InvalidInput));
        assert_eq!(JobErrorCode::from_failure(FailureKind::Timeout), None);
        assert_eq!(JobErrorCode::from_failure(FailureKind::DatabaseUnavailable), None);
    }

    #[test]
    fn the_job_view_carries_the_new_fields_in_camel_case() {
        let mut view = JobView::new("t1", JobPhase::Failed, Some(FailureKind::OutOfMemory), true);
        view.progress = ProgressInfo { permille: Some(500), preview: None };
        let value = serde_json::to_value(&view).unwrap();
        assert_eq!(value["errorCode"], "oom");
        assert_eq!(value["watermarked"], true);
        assert_eq!(value["paused"], true);
        assert_eq!(value["progress"]["permille"], 500);
        assert_eq!(serde_json::from_value::<JobView>(value).unwrap(), view);
    }

    fn path(id: &str, reference: bool) -> ExecutionPath {
        ExecutionPath {
            npu: false,
            id: id.into(),
            reference,
            provider: Provider::Cpu,
            ram_bytes: Some(1 << 30),
            vram_bytes: None,
            cpu_milli: 1000,
            units_per_second: Some(1.0),
            tolerance: None,
            validated_profile: None,
            golden_worst: None,
        }
    }

    fn plan_with(decision: Decision, estimate: Option<Estimate>, path_id: &str) -> Plan {
        Plan { decision, assessments: vec![Assessment { path: path_id.into(), automatic: true, fit: Fit::Ready { gpu_node: None }, estimate }] }
    }

    #[test]
    fn the_outlook_is_a_range_a_category_and_a_path() {
        let estimate = Some(Estimate { min_s: 60, max_s: 900, confidence: Confidence::Medium });
        let run = Decision::Run { path: "alt".into(), gpu_node: None, switched: true };
        let report = OutlookReport::of(&plan_with(run, estimate, "alt"), &[path("ref", true), path("alt", false)], &OutlookSettings::default());
        assert_eq!((report.min_s, report.max_s), (Some(60), Some(900)));
        assert_eq!(report.category, Some(Outlook::Slower));
        assert_eq!(report.path.as_deref(), Some("alt"));
        assert!(report.not_reference);

        let run = Decision::Run { path: "ref".into(), gpu_node: None, switched: false };
        let report = OutlookReport::of(
            &plan_with(run, estimate, "ref"),
            &[path("ref", true), path("alt", false)],
            &OutlookSettings { slower_after_s: 2000, very_long_after_s: 9000 },
        );
        assert_eq!(report.category, Some(Outlook::Normal));
        assert!(!report.not_reference);

        let none = OutlookReport::of(&Plan { decision: Decision::Unavailable, assessments: vec![] }, &[], &OutlookSettings::default());
        assert_eq!((none.category, none.path, none.min_s), (Some(Outlook::NotExecutableNow), None, None));
    }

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

    #[test]
    fn the_vram_peak_and_the_worker_error_go_into_the_log_cleaned_and_cut() {
        let (mut journal, mut chain) = (Journal::default(), AuditChain::new());
        let long = format!("bad\u{7}\nthing {}", "x".repeat(MAX_DIAG_TEXT * 2));
        let diag = Diagnostics { peak_vram_bytes: Some(11 << 30), code: Some(JobErrorCode::Oom), message: Some(long) };
        record_diagnostics(&diag, "t1", &mut journal, &mut chain).unwrap();
        let event = &journal.audit[0];
        assert_eq!(event["action"], "ai.job.diagnostics");
        assert_eq!(event["peak_vram_bytes"], 11u64 << 30);
        assert_eq!(event["code"], "oom");
        let message = event["message"].as_str().unwrap();
        assert!(message.len() <= MAX_DIAG_TEXT && !message.chars().any(char::is_control));
        record_diagnostics(&Diagnostics::default(), "t1", &mut journal, &mut chain).unwrap();
        assert!(journal.audit[1]["code"].is_null());
    }
}

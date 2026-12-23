//! Model preparation and routing (J11; CFA4-AI-UTEMTERV 12.5; ADR-0008 §1, §2 and §4; MM-001;
//! AC-22).
//!
//! The crate links no model manager and never downloads (D-I, R4.7): [`ModelCheckPort`] answers
//! what the model manager knows about one model (the present file's hash, its format, the
//! `modelscan` verdict, the licence and whether the person accepted it). [`prepare_model`] turns
//! that into one of four outcomes:
//!
//! - [`Preparation::Ready`]: the model may be loaded; `warnings` carry the licence notes.
//! - [`Preparation::Blocked`]: the file is not the model it should be (hash mismatch, wrong
//!   format, quarantined or not scanned). The job fails with `ModelIntegrity`; no licence
//!   acceptance changes that.
//! - [`Preparation::NeedsAcceptance`]: the licence is missing, unknown or not yet accepted. A
//!   missing or unknown licence **never blocks**: it warns and asks for the person's one-time
//!   acceptance. The acceptance is **not** written on this path (R5.12, `human_only`); the crate
//!   only checks that it exists.
//! - [`Preparation::Suggest`]: the model is absent or discontinued. The outcome is a suggestion
//!   card; nothing is downloaded, the port has no download method (R4.7).
//!
//! [`route_capability`] lists what would run and why, **without running anything** ("mi futna és
//! miért"), from the choices the registry and the hardware fit decide ([`RoutePort`]).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::class::{FailureKind, JobPhase, PhaseLog};
use crate::error::AiJobsError;
use cfa4_tasks::UtcMs;

/// What the `modelscan` run (a closed process, on import) found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanVerdict {
    /// Scanned, nothing found.
    Clean,
    /// A finding: the model is quarantined (a logged per-hash override of the person is the model
    /// manager's business, not this crate's).
    Quarantined,
    /// Never scanned.
    NotScanned,
}

/// What the person's terms-of-use state is for one model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenceState {
    /// The licence is known and readable.
    Known,
    /// The model carries no licence statement.
    Missing,
    /// A licence statement exists but is not understood.
    Unknown,
}

/// What the model manager knows about one model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelFacts {
    /// True when the file is on the person's disk.
    pub present: bool,
    /// True when the source no longer offers the model.
    pub discontinued: bool,
    /// SHA-256 of the present file (64 lowercase hex); `None` when not present.
    #[serde(default)]
    pub actual_sha256: Option<String>,
    /// The file format (`onnx`, `safetensors`, `gguf`, …).
    pub format: String,
    /// The `modelscan` verdict.
    pub scan: ScanVerdict,
    /// The licence state.
    pub licence: LicenceState,
    /// True when the person has accepted this model's terms once (the ledger's record).
    pub accepted: bool,
}

/// The model manager's answers; the port has no way to download or to write an acceptance.
#[async_trait]
pub trait ModelCheckPort: Send + Sync {
    /// The facts of `model_sha256` (the hash the job expects).
    async fn inspect(&self, model_sha256: &str) -> Result<ModelFacts, AiJobsError>;
}

/// What the capability expects of its model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelExpectation<'a> {
    /// The expected SHA-256 (64 lowercase hex), from the job profile.
    pub sha256: &'a str,
    /// The formats the worker can load.
    pub formats: &'a [&'a str],
}

/// Why a model is blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockReason {
    /// The file's hash is not the expected one.
    HashMismatch,
    /// The worker cannot load this format.
    Format,
    /// `modelscan` found something.
    Quarantined,
    /// The file was never scanned.
    NotScanned,
}

impl BlockReason {
    /// The stable name in the audit chain and the logs.
    pub fn name(self) -> &'static str {
        match self {
            Self::HashMismatch => "hash_mismatch",
            Self::Format => "format",
            Self::Quarantined => "quarantined",
            Self::NotScanned => "not_scanned",
        }
    }
}

/// A note for the person about the model's terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    /// The model carries no licence statement.
    LicenceMissing,
    /// The licence statement is not understood.
    LicenceUnknown,
}

/// The result of the preparation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preparation {
    /// Load the model.
    Ready {
        /// Licence notes the person already accepted.
        warnings: Vec<Warning>,
    },
    /// The file is not the expected model.
    Blocked(BlockReason),
    /// The person has not accepted the model's terms yet.
    NeedsAcceptance {
        /// What to show beside the terms.
        warnings: Vec<Warning>,
    },
    /// The model is absent or discontinued: a suggestion card only.
    Suggest {
        /// True when the source no longer offers it.
        discontinued: bool,
    },
}

fn warnings(licence: LicenceState) -> Vec<Warning> {
    match licence {
        LicenceState::Known => Vec::new(),
        LicenceState::Missing => vec![Warning::LicenceMissing],
        LicenceState::Unknown => vec![Warning::LicenceUnknown],
    }
}

/// Decides whether the model of one job may be loaded. Order: absent or discontinued (a card),
/// then integrity (hash, format, scan), then the licence. Nothing is downloaded or accepted here.
pub async fn prepare_model(port: &dyn ModelCheckPort, expectation: &ModelExpectation<'_>) -> Result<Preparation, AiJobsError> {
    let facts = port.inspect(expectation.sha256).await?;
    if !facts.present || facts.discontinued {
        return Ok(Preparation::Suggest { discontinued: facts.discontinued });
    }
    if facts.actual_sha256.as_deref() != Some(expectation.sha256) {
        return Ok(Preparation::Blocked(BlockReason::HashMismatch));
    }
    if !expectation.formats.iter().any(|f| *f == facts.format) {
        return Ok(Preparation::Blocked(BlockReason::Format));
    }
    match facts.scan {
        ScanVerdict::Quarantined => return Ok(Preparation::Blocked(BlockReason::Quarantined)),
        ScanVerdict::NotScanned => return Ok(Preparation::Blocked(BlockReason::NotScanned)),
        ScanVerdict::Clean => {}
    }
    let notes = warnings(facts.licence);
    if facts.accepted { Ok(Preparation::Ready { warnings: notes }) } else { Ok(Preparation::NeedsAcceptance { warnings: notes }) }
}

/// Runs [`prepare_model`] for a job in `PreparingModel` and moves its phase: `Ready` → `Loading`;
/// `Blocked` → `Failed` (`ModelIntegrity`, the job is blocked, never retried by itself); the other
/// outcomes keep the phase (the person is asked, nothing is loaded). The job must be in
/// `PreparingModel`.
pub async fn prepare_job(port: &dyn ModelCheckPort, log: &mut PhaseLog, formats: &[&str], at: UtcMs) -> Result<Preparation, AiJobsError> {
    if log.phase != JobPhase::PreparingModel {
        return Err(AiJobsError::ModelCheck("the job is not preparing its model".into()));
    }
    let expectation = ModelExpectation { sha256: &log.spec.model_sha256, formats };
    let outcome = prepare_model(port, &expectation).await?;
    let moved = match &outcome {
        Preparation::Ready { .. } => log.advance(JobPhase::Loading, at, None),
        Preparation::Blocked(_) => log.advance(JobPhase::Failed, at, Some(FailureKind::ModelIntegrity)),
        Preparation::NeedsAcceptance { .. } | Preparation::Suggest { .. } => Ok(()),
    };
    moved.map_err(|e| AiJobsError::ModelCheck(e.to_string()))?;
    Ok(outcome)
}

/// One implementation the registry knows for a capability, and whether and why it would run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteChoice {
    /// The implementation (`wav2vec2-base-960h-onnx`).
    pub implementation: String,
    /// True when it would run on this machine now.
    pub would_run: bool,
    /// Why (`fits 12 GB VRAM`, `needs 24 GB, 12 GB present`, …); never empty.
    pub reason: String,
}

/// The registry and hardware-fit decision for one capability (`ai-model-registry`, `ai-llmfit`);
/// it only answers, it runs nothing.
#[async_trait]
pub trait RoutePort: Send + Sync {
    /// Every implementation of `capability` with the decision and its reason.
    async fn explain(&self, capability: &str) -> Result<Vec<RouteChoice>, AiJobsError>;
}

/// What would run for a capability, and why, with nothing executed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutePlan {
    /// The implementation that would run: the first choice that would run, in the registry's order.
    pub chosen: Option<String>,
    /// Every choice considered, with its reason.
    pub considered: Vec<RouteChoice>,
}

/// Asks the registry what would run for `capability`. No choice that would run gives `chosen =
/// None` and the reasons; a silent substitute is never picked (no CPU fallback invented here).
pub async fn route_capability(port: &dyn RoutePort, capability: &str) -> Result<RoutePlan, AiJobsError> {
    let considered = port.explain(capability).await?;
    if considered.iter().any(|c| c.reason.trim().is_empty() || c.implementation.is_empty()) {
        return Err(AiJobsError::ModelCheck("a route choice has no implementation or no reason".into()));
    }
    let chosen = considered.iter().find(|c| c.would_run).map(|c| c.implementation.clone());
    Ok(RoutePlan { chosen, considered })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::class::{JobClass, JobProfile};

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn facts() -> ModelFacts {
        ModelFacts {
            present: true,
            discontinued: false,
            actual_sha256: Some(SHA.into()),
            format: "onnx".into(),
            scan: ScanVerdict::Clean,
            licence: LicenceState::Known,
            accepted: true,
        }
    }

    struct Models(Mutex<ModelFacts>);

    #[async_trait]
    impl ModelCheckPort for Models {
        async fn inspect(&self, _sha: &str) -> Result<ModelFacts, AiJobsError> {
            Ok(self.0.lock().unwrap().clone())
        }
    }

    async fn run(f: ModelFacts) -> Preparation {
        prepare_model(&Models(Mutex::new(f)), &ModelExpectation { sha256: SHA, formats: &["onnx"] }).await.unwrap()
    }

    #[tokio::test]
    async fn a_good_accepted_model_is_ready() {
        assert_eq!(run(facts()).await, Preparation::Ready { warnings: vec![] });
    }

    // AC-22: hash errors and quarantine block; the licence only warns; nothing is downloaded.
    #[tokio::test]
    async fn a_hash_mismatch_a_wrong_format_or_a_quarantine_blocks() {
        let mut f = facts();
        f.actual_sha256 = Some("b".repeat(64));
        assert_eq!(run(f).await, Preparation::Blocked(BlockReason::HashMismatch));
        let mut f = facts();
        f.actual_sha256 = None;
        assert_eq!(run(f).await, Preparation::Blocked(BlockReason::HashMismatch));
        let mut f = facts();
        f.format = "pickle".into();
        assert_eq!(run(f).await, Preparation::Blocked(BlockReason::Format));
        let mut f = facts();
        f.scan = ScanVerdict::Quarantined;
        assert_eq!(run(f).await, Preparation::Blocked(BlockReason::Quarantined));
        let mut f = facts();
        f.scan = ScanVerdict::NotScanned;
        assert_eq!(run(f).await, Preparation::Blocked(BlockReason::NotScanned));
    }

    #[tokio::test]
    async fn a_missing_or_unknown_licence_warns_and_asks_but_never_blocks() {
        for (licence, note) in [(LicenceState::Missing, Warning::LicenceMissing), (LicenceState::Unknown, Warning::LicenceUnknown)] {
            let mut f = facts();
            f.licence = licence;
            f.accepted = false;
            assert_eq!(run(f.clone()).await, Preparation::NeedsAcceptance { warnings: vec![note] });
            f.accepted = true;
            assert_eq!(run(f).await, Preparation::Ready { warnings: vec![note] });
        }
        let mut f = facts();
        f.accepted = false;
        assert_eq!(run(f).await, Preparation::NeedsAcceptance { warnings: vec![] });
    }

    #[tokio::test]
    async fn an_absent_or_discontinued_model_is_a_suggestion_never_a_download() {
        let mut f = facts();
        f.present = false;
        f.actual_sha256 = None;
        assert_eq!(run(f.clone()).await, Preparation::Suggest { discontinued: false });
        f.discontinued = true;
        assert_eq!(run(f).await, Preparation::Suggest { discontinued: true });
    }

    #[tokio::test]
    async fn the_integrity_check_comes_before_the_licence() {
        let mut f = facts();
        f.scan = ScanVerdict::Quarantined;
        f.accepted = false;
        f.licence = LicenceState::Missing;
        assert_eq!(run(f).await, Preparation::Blocked(BlockReason::Quarantined));
    }

    fn log() -> PhaseLog {
        let spec = JobProfile {
            capability: "audio.align.en".into(),
            implementation: "wav2vec2-onnx".into(),
            class: JobClass::Final,
            seed: 1,
            params: serde_json::json!({}),
            model_sha256: SHA.into(),
            input_sha256: "b".repeat(64),
            ram_bytes: 1 << 30,
            cpu_milli: 1000,
            vram_bytes: None,
            vendor: None,
        };
        let mut log = PhaseLog::new("t1", spec).unwrap();
        log.advance(JobPhase::PreparingModel, 1, None).unwrap();
        log
    }

    #[tokio::test]
    async fn the_job_phase_follows_the_outcome() {
        let mut ready = log();
        prepare_job(&Models(Mutex::new(facts())), &mut ready, &["onnx"], 2).await.unwrap();
        assert_eq!(ready.phase, JobPhase::Loading);

        let mut f = facts();
        f.scan = ScanVerdict::Quarantined;
        let mut blocked = log();
        let out = prepare_job(&Models(Mutex::new(f)), &mut blocked, &["onnx"], 2).await.unwrap();
        assert_eq!(out, Preparation::Blocked(BlockReason::Quarantined));
        assert_eq!((blocked.phase, blocked.failure), (JobPhase::Failed, Some(FailureKind::ModelIntegrity)));
        assert!(!blocked.may_retry());

        let mut f = facts();
        f.accepted = false;
        let mut waiting = log();
        prepare_job(&Models(Mutex::new(f)), &mut waiting, &["onnx"], 2).await.unwrap();
        assert_eq!(waiting.phase, JobPhase::PreparingModel);

        let mut absent = facts();
        absent.present = false;
        let mut card = log();
        prepare_job(&Models(Mutex::new(absent)), &mut card, &["onnx"], 2).await.unwrap();
        assert_eq!(card.phase, JobPhase::PreparingModel);
    }

    #[tokio::test]
    async fn a_job_not_preparing_is_refused() {
        let mut pending = PhaseLog::new("t2", log().spec).unwrap();
        let err = prepare_job(&Models(Mutex::new(facts())), &mut pending, &["onnx"], 2).await.unwrap_err();
        assert_eq!(err.code(), "AIJOB_MODEL_CHECK");
    }

    struct Registry(Vec<RouteChoice>);

    #[async_trait]
    impl RoutePort for Registry {
        async fn explain(&self, _capability: &str) -> Result<Vec<RouteChoice>, AiJobsError> {
            Ok(self.0.clone())
        }
    }

    fn choice(name: &str, would_run: bool, reason: &str) -> RouteChoice {
        RouteChoice { implementation: name.into(), would_run, reason: reason.into() }
    }

    #[tokio::test]
    async fn routing_names_what_would_run_and_why_without_running_anything() {
        let registry =
            Registry(vec![choice("big", false, "needs 24 GB, 12 GB present"), choice("small", true, "fits 12 GB VRAM"), choice("tiny", true, "fits")]);
        let plan = route_capability(&registry, "audio.align.en").await.unwrap();
        assert_eq!(plan.chosen.as_deref(), Some("small"));
        assert_eq!(plan.considered.len(), 3);
    }

    #[tokio::test]
    async fn when_nothing_would_run_nothing_is_chosen_and_a_choice_without_a_reason_is_refused() {
        let none = route_capability(&Registry(vec![choice("big", false, "needs 24 GB")]), "x").await.unwrap();
        assert_eq!(none.chosen, None);
        assert_eq!(none.considered.len(), 1);
        let err = route_capability(&Registry(vec![choice("big", true, " ")]), "x").await.unwrap_err();
        assert_eq!(err.code(), "AIJOB_MODEL_CHECK");
    }

    #[test]
    fn facts_reject_unknown_fields() {
        let bad = r#"{"present":true,"discontinued":false,"format":"onnx","scan":"clean","licence":"known","accepted":true,"downloadUrl":"x"}"#;
        assert!(serde_json::from_str::<ModelFacts>(bad).is_err());
    }
}

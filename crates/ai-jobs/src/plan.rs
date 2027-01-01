//! Planning an AI job for the queue (WP2; plan 4. and 6. pont): the worker manifest's validated
//! execution paths, the job's class and work units, and the mapping of the planner's decision to
//! what the queue and the approval ledger do next.
//!
//! [`paths_from_manifest`] reads the worker manifest's `paths` list (SDK manifest v5) for the job
//! at hand; version 7 adds the golden-output check (`validated.golden.worst`), carried as
//! [`cfa4_tasks::plan::ExecutionPath::golden_worst`] and enforced by the planner through
//! `Tolerance::admits`. [`plan_job`] hands the job and the paths to the `cfa4-tasks` planner
//! (ACS-3): the reference path runs, an automatic result-preserving path may be switched to, or
//! the task waits or offers a result-changing path for the user's approval.
//!
//! [`Disposition`] maps the decision (D-G, D-I):
//!
//! - `Run` → queue `running`,
//! - `Wait` → queue `waiting`,
//! - `NeedsApproval` → the approval ledger holds the step in `PENDING_REVIEW` (the
//!   `cfa4-approval` vocabulary as a port value: this crate has no editor dependency),
//! - `Unavailable` → queue `blocked`, with the reason in words,
//! - `InvalidPaths` → queue `blocked`, with the planner's reason.

use cfa4_tasks::plan::{Decision, ExecutionPath, Plan, Provider, Tolerance};
use cfa4_tasks::{Denied, Fit, Job, Manager, Monitor, RamProfile, Resource, Snapshot, State, WaitReason};
use serde::{Deserialize, Serialize};

use crate::error::AiJobsError;

/// Largest worker manifest JSON accepted (hostile input bound).
pub const MAX_PATHS_MANIFEST_BYTES: usize = 1024 * 1024;
/// The `cfa4-approval` status a result-changing path is offered under (D-G; the `ApprovalPort`
/// carries it to the ledger in WP5). This crate never writes `APPROVED`.
pub const APPROVAL_PENDING_REVIEW: &str = "PENDING_REVIEW";

/// The worker manifest as this crate reads it: the top-level `paths` list. Other fields of the
/// manifest (version, id, licence, …) are ignored here.
#[derive(Debug, Deserialize)]
struct WorkerManifest {
    paths: Vec<ManifestPath>,
}

/// One entry of the manifest's `paths` list, with the version 7 golden check either flat
/// (`goldenWorst`, the resolved shape) or nested as `validated.golden.worst`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestPath {
    id: String,
    reference: bool,
    provider: Provider,
    ram_bytes: Option<u64>,
    vram_bytes: Option<u64>,
    cpu_milli: u64,
    units_per_second: Option<f64>,
    tolerance: Option<Tolerance>,
    #[serde(default)]
    validated_profile: Option<RamProfile>,
    #[serde(default)]
    golden_worst: Option<f64>,
    #[serde(default)]
    validated: Option<Validated>,
}

#[derive(Debug, Deserialize)]
struct Validated {
    #[serde(default)]
    golden: Option<Golden>,
}

#[derive(Debug, Deserialize)]
struct Golden {
    #[serde(default)]
    worst: Option<f64>,
}

impl ManifestPath {
    fn into_path(self) -> Result<ExecutionPath, AiJobsError> {
        let nested = self.validated.and_then(|v| v.golden).and_then(|g| g.worst);
        let golden_worst = match (self.golden_worst, nested) {
            (Some(a), Some(b)) if a.to_bits() != b.to_bits() => {
                return Err(AiJobsError::PlanManifestParse(format!("path {} states two different golden checks", self.id)));
            }
            (Some(a), _) => Some(a),
            (None, b) => b,
        };
        Ok(ExecutionPath {
            npu: false,
            id: self.id,
            reference: self.reference,
            provider: self.provider,
            ram_bytes: self.ram_bytes,
            vram_bytes: self.vram_bytes,
            cpu_milli: self.cpu_milli,
            units_per_second: self.units_per_second,
            tolerance: self.tolerance,
            validated_profile: self.validated_profile,
            golden_worst,
        })
    }
}

/// Reads the validated execution paths from a worker manifest's JSON text.
pub fn paths_from_manifest(text: &str) -> Result<Vec<ExecutionPath>, AiJobsError> {
    if text.len() > MAX_PATHS_MANIFEST_BYTES {
        return Err(AiJobsError::PlanManifestTooLarge);
    }
    let doc: WorkerManifest = serde_json::from_str(text).map_err(|e| AiJobsError::PlanManifestParse(e.to_string()))?;
    doc.paths.into_iter().map(ManifestPath::into_path).collect()
}

/// Plans `job` over its execution paths against the machine's budget, reservations and load
/// (`cfa4_tasks::plan::plan`, ACS-3). The golden-output check (v7) is part of the planner's
/// validation: a path outside its tolerance makes the path list invalid.
pub fn plan_job(job: &Job, paths: &[ExecutionPath], manager: &Manager, snap: &Snapshot, monitor: &Monitor) -> Plan {
    cfa4_tasks::plan::plan(job, paths, manager, snap, monitor)
}

/// What the plan tells the queue and the approval ledger to do (WP2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "state")]
pub enum Disposition {
    /// Run this path now (queue `running`); `switched` when it is not the reference path.
    Run { path: String, gpu_node: Option<String>, switched: bool },
    /// The task waits in the queue (`waiting`); `approval_now` names a result-changing path
    /// that could run now if the user prefers it to waiting.
    Waiting { path: String, reasons: Vec<WaitReason>, approval_now: Option<String> },
    /// Only a result-changing path fits: the approval ledger is asked for `PENDING_REVIEW`.
    PendingReview { path: String, tolerance: Option<Tolerance>, ready: bool },
    /// The task is `blocked`; `reason` says why.
    Blocked { reason: String },
}

impl Disposition {
    /// Maps the planner's decision to the queue and approval action.
    pub fn from_plan(plan: &Plan) -> Self {
        match &plan.decision {
            Decision::Run { path, gpu_node, switched } => Self::Run { path: path.clone(), gpu_node: gpu_node.clone(), switched: *switched },
            Decision::Wait { path, reasons, approval_now } => {
                Self::Waiting { path: path.clone(), reasons: reasons.clone(), approval_now: approval_now.clone() }
            }
            Decision::NeedsApproval { path, tolerance, ready } => Self::PendingReview { path: path.clone(), tolerance: tolerance.clone(), ready: *ready },
            Decision::Unavailable => Self::Blocked { reason: unavailable_reason(plan) },
            Decision::InvalidPaths { reason } => Self::Blocked { reason: format!("invalid paths: {reason}") },
        }
    }

    /// The queue state of this disposition: `running`, `waiting` or `blocked`. `None` for
    /// `PendingReview`: the approval ledger holds that step, not the queue.
    pub fn queue_state(&self) -> Option<State> {
        match self {
            Self::Run { .. } => Some(State::Running),
            Self::Waiting { .. } => Some(State::Waiting),
            Self::PendingReview { .. } => None,
            Self::Blocked { .. } => Some(State::Blocked),
        }
    }

    /// The `cfa4-approval` status this disposition asks for: `Some(APPROVAL_PENDING_REVIEW)` only
    /// when a result-changing path waits for the user's approval (D-G).
    pub fn approval_status(&self) -> Option<&'static str> {
        match self {
            Self::PendingReview { .. } => Some(APPROVAL_PENDING_REVIEW),
            _ => None,
        }
    }
}

fn resource_name(resource: &Resource) -> String {
    match resource {
        Resource::Ram => "ram".into(),
        Resource::Cpu => "cpu".into(),
        Resource::Gpu { node } => node.as_ref().map_or_else(|| "gpu".into(), |n| format!("gpu {n}")),
        Resource::Vram { node } => node.as_ref().map_or_else(|| "vram".into(), |n| format!("vram {n}")),
        Resource::Npu => "npu".into(),
    }
}

fn fit_reason(fit: &Fit) -> String {
    match fit {
        Fit::Ready { gpu_node } => gpu_node.as_ref().map_or_else(|| "ready".into(), |n| format!("ready on {n}")),
        Fit::Wait { reasons } => format!("fits later ({} wait reasons)", reasons.len()),
        Fit::NeverFits { denied } => match denied {
            Denied::NeverFits { resource: Resource::Npu, .. } => "no usable NPU: none of the wanted vendor, or the machine is below the AI floor".into(),
            Denied::NeverFits { resource, needed, budget } => match budget {
                Some(budget) => format!("{} needs {needed} bytes, the budget is {budget}", resource_name(resource)),
                None => format!("{} needs {needed} bytes, no budgeted device", resource_name(resource)),
            },
            Denied::Wait { reasons } => format!("fits later ({} wait reasons)", reasons.len()),
            Denied::IdsExhausted => "reservation ids exhausted".into(),
        },
        Fit::NotStated { missing } => format!("does not state {}", missing.join(", ")),
    }
}

/// Why no path fits, path by path, from the planner's assessments.
fn unavailable_reason(plan: &Plan) -> String {
    if plan.assessments.is_empty() {
        return "no path fits this machine".into();
    }
    let parts: Vec<String> = plan.assessments.iter().map(|a| format!("{}: {}", a.path, fit_reason(&a.fit))).collect();
    format!("no path fits this machine: {}", parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_tasks::{Budget, BudgetSettings, Class, Current, Nominal};
    use serde_json::{Value, json};

    const GIB: u64 = 1 << 30;

    fn snap(ram_available_gib: u64) -> Snapshot {
        Snapshot {
            nominal: Nominal { ram_physical_bytes: Some(32 * GIB), cpus_online: Some(16), ..Nominal::default() },
            current: Current { ram_available_bytes: Some(ram_available_gib * GIB), ..Current::default() },
            notes: vec![],
        }
    }

    fn manager(s: &Snapshot) -> Manager {
        Manager::new(Budget::new(&s.nominal, &BudgetSettings::default()))
    }

    fn job() -> Job {
        Job { class: Class::Background, work_units: Some(1000) }
    }

    fn path_json(id: &str, reference: bool, ram_gib: u64, automatic: Option<bool>) -> Value {
        json!({
            "id": id,
            "reference": reference,
            "provider": "cpu",
            "ramBytes": ram_gib * GIB,
            "vramBytes": null,
            "cpuMilli": 1000,
            "unitsPerSecond": 10.0,
            "tolerance": automatic.map(|automatic| json!({"metric": "psnr_db", "value": 40.0, "automatic": automatic})),
            "validatedProfile": "minimum",
        })
    }

    fn manifest(paths: &[Value]) -> String {
        json!({"version": 7, "id": "worker", "paths": paths}).to_string()
    }

    fn dispose(text: &str, s: &Snapshot) -> Disposition {
        let paths = paths_from_manifest(text).unwrap();
        let m = manager(s);
        let monitor = Monitor::default();
        Disposition::from_plan(&plan_job(&job(), &paths, &m, s, &monitor))
    }

    #[test]
    fn manifest_paths_are_read_with_the_v7_golden_check() {
        let mut fp16 = path_json("fp16", false, 2, Some(true));
        fp16["validated"] = json!({"golden": {"worst": 47.5}});
        let text = manifest(&[path_json("fp32", true, 4, None), fp16]);
        let paths = paths_from_manifest(&text).unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths.first().map(|p| (p.id.as_str(), p.reference, p.golden_worst)), Some(("fp32", true, None)));
        assert_eq!(paths.get(1).map(|p| p.golden_worst), Some(Some(47.5)));

        // the flat resolved field is accepted too
        let mut flat = path_json("fp16", false, 2, Some(true));
        flat["goldenWorst"] = json!(47.5);
        let paths = paths_from_manifest(&manifest(&[path_json("fp32", true, 4, None), flat])).unwrap();
        assert_eq!(paths.get(1).map(|p| p.golden_worst), Some(Some(47.5)));

        // two different golden checks on one path are refused
        let mut conflict = path_json("fp16", false, 2, Some(true));
        conflict["goldenWorst"] = json!(47.5);
        conflict["validated"] = json!({"golden": {"worst": 39.0}});
        let bad = paths_from_manifest(&manifest(&[path_json("fp32", true, 4, None), conflict])).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_PLAN_MANIFEST_PARSE");

        // a manifest before version 7 has no golden check and is accepted
        let old = json!({"version": 5, "paths": [path_json("fp32", true, 4, None)]}).to_string();
        assert_eq!(paths_from_manifest(&old).unwrap().len(), 1);
    }

    #[test]
    fn a_broken_or_hostile_manifest_is_refused_with_stable_codes() {
        let big = format!("{}\n{}", manifest(&[path_json("fp32", true, 4, None)]), " ".repeat(MAX_PATHS_MANIFEST_BYTES + 1));
        assert_eq!(paths_from_manifest(&big).unwrap_err().code(), "AIJOB_PLAN_MANIFEST_TOO_LARGE");
        for bad in [
            "",
            "{",
            "null",
            "[]",
            "{}",
            r#"{"paths":{}}"#,
            r#"{"paths":[{"id":"x"}]}"#,
            "{\"paths\":[{\"id\":\"x\",\"reference\":true,\"provider\":\"quantum\",\"cpuMilli\":0}]}",
        ] {
            assert_eq!(paths_from_manifest(bad).unwrap_err().code(), "AIJOB_PLAN_MANIFEST_PARSE", "{bad:?}");
        }
    }

    #[test]
    fn run_goes_to_running() {
        let s = snap(28);
        let d = dispose(&manifest(&[path_json("fp32", true, 4, None)]), &s);
        assert!(matches!(&d, Disposition::Run { path, switched: false, .. } if path == "fp32"), "{d:?}");
        assert_eq!(d.queue_state(), Some(State::Running));
        assert_eq!(serde_json::to_string(&d.queue_state()).unwrap(), "\"running\"");
        assert_eq!(d.approval_status(), None);
    }

    #[test]
    fn wait_goes_to_waiting() {
        // 4 GiB fits the budget of a 32 GiB machine, but only 2 GiB is free now
        let s = snap(2);
        let d = dispose(&manifest(&[path_json("fp32", true, 4, None)]), &s);
        assert!(matches!(&d, Disposition::Waiting { path, reasons, .. } if path == "fp32" && !reasons.is_empty()), "{d:?}");
        assert_eq!(d.queue_state(), Some(State::Waiting));
        assert_eq!(serde_json::to_string(&d.queue_state()).unwrap(), "\"waiting\"");
        assert_eq!(d.approval_status(), None);
    }

    #[test]
    fn needs_approval_goes_to_pending_review() {
        let s = snap(28);
        let text = manifest(&[path_json("fp32", true, 64, None), path_json("int8", false, 4, Some(false))]);
        let d = dispose(&text, &s);
        assert!(matches!(&d, Disposition::PendingReview { path, ready: true, tolerance: Some(_) } if path == "int8"), "{d:?}");
        assert_eq!(d.approval_status(), Some("PENDING_REVIEW"));
        assert_eq!(d.approval_status(), Some(APPROVAL_PENDING_REVIEW));
        assert_eq!(d.queue_state(), None, "the approval ledger holds this step, not the queue");
    }

    #[test]
    fn unavailable_goes_to_blocked_with_the_reason() {
        let s = snap(28);
        let d = dispose(&manifest(&[path_json("big", true, 64, None)]), &s);
        match &d {
            Disposition::Blocked { reason } => {
                assert!(reason.starts_with("no path fits this machine:"), "{reason}");
                assert!(reason.contains("big: ram needs"), "{reason}");
            }
            other => panic!("expected blocked, got {other:?}"),
        }
        assert_eq!(d.queue_state(), Some(State::Blocked));
        assert_eq!(serde_json::to_string(&d.queue_state()).unwrap(), "\"blocked\"");
        assert_eq!(d.approval_status(), None);
    }

    #[test]
    fn a_golden_check_outside_the_tolerance_blocks_the_task() {
        let s = snap(28);
        let mut fp16 = path_json("fp16", false, 2, Some(true));
        fp16["validated"] = json!({"golden": {"worst": 39.0}});
        let d = dispose(&manifest(&[path_json("fp32", true, 4, None), fp16]), &s);
        match &d {
            Disposition::Blocked { reason } => {
                assert!(reason.starts_with("invalid paths:"), "{reason}");
                assert!(reason.contains("fp16") && reason.contains("golden"), "{reason}");
            }
            other => panic!("expected blocked, got {other:?}"),
        }
        assert_eq!(d.queue_state(), Some(State::Blocked));

        // within the 40 dB tolerance: the path stays and the reference runs
        let mut ok = path_json("fp16", false, 2, Some(true));
        ok["validated"] = json!({"golden": {"worst": 47.5}});
        let d = dispose(&manifest(&[path_json("fp32", true, 4, None), ok]), &s);
        assert!(matches!(&d, Disposition::Run { path, .. } if path == "fp32"), "{d:?}");
    }

    #[test]
    fn an_empty_or_broken_path_list_blocks_the_task() {
        let s = snap(28);
        for text in [r#"{"paths":[]}"#.to_owned(), manifest(&[path_json("a", false, 4, Some(true))])] {
            let d = dispose(&text, &s);
            match &d {
                Disposition::Blocked { reason } => assert!(reason.starts_with("invalid paths:"), "{reason}"),
                other => panic!("expected blocked, got {other:?}"),
            }
            assert_eq!(d.queue_state(), Some(State::Blocked));
        }
    }

    #[test]
    fn a_disposition_round_trips_through_json() {
        let d = Disposition::Blocked { reason: "no path fits this machine".into() };
        let text = serde_json::to_string(&d).unwrap();
        assert_eq!(text, r#"{"state":"blocked","reason":"no path fits this machine"}"#);
        assert_eq!(serde_json::from_str::<Disposition>(&text).unwrap(), d);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Which installed implementation serves a capability (CFA4-MODEL-MANAGER-001 13.3 points 2, 3
//! and 5; D13; AC-30 to AC-36).
//!
//! [`CapabilityRoute`] is the [`RoutePort`] of `cfa4-ai-jobs`. It only answers: nothing is run,
//! reserved or downloaded. Every installed manifest of the capability becomes a [`Candidate`]
//! with one reason [`Code`]:
//!
//! - **language:** a manifest that lists languages and does not cover the job's is out; one
//!   that lists none is language-independent;
//! - **model:** the J11 [`prepare_model`] answer for every listed weight;
//! - **machine:** a dry run of the ACS planner over the manifest's validated paths.
//!
//! The order is fixed, without a score: the pinned one; then accepted model, needs acceptance,
//! missing; then runnable now, waiting, needs approval; then validated before not; then by name.
//! A pin that cannot run is never replaced by another implementation.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use async_trait::async_trait;
use cfa4_ai_jobs::AiJobsError;
use cfa4_ai_jobs::prepare::{ModelCheckPort, ModelExpectation, Preparation, RouteChoice, RoutePort, prepare_model};
use cfa4_ai_models::Behaviour;
use cfa4_tasks::plan::{Decision, ExecutionPath, Job, Provider, Tolerance, plan};
use cfa4_tasks::{Class, Manager, Monitor, RamProfile, Snapshot};
use serde::Serialize;
use serde_json::{Value, json};

use crate::manifest::{InstalledManifest, WorkerManifest};

/// Version of the decision record's shape.
pub const RECORD_SCHEMA_VERSION: u32 = 1;
/// Version of the ordering and filtering rules.
pub const POLICY_VERSION: u32 = 2;
/// Largest decision record (the `route_decision` bound of `cfa4-ai-jobs`).
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
/// Most paths of one manifest the planner is given.
const MAX_PATHS: usize = 64;
/// Most weight files of one manifest that are checked.
const MAX_WEIGHTS: usize = 64;
/// The manifest does not state the CPU a path keeps busy: one CPU is assumed.
const CPU_MILLI: u64 = 1000;
const MIB: u64 = 1 << 20;

/// The canonical capability id of a name (`docs/ai/capability-map.toml`, N1); a name the map
/// does not know is returned as it is.
pub fn canonical_capability(name: &str) -> &str {
    static ALIASES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let aliases = ALIASES.get_or_init(|| parse_aliases(include_str!("../../../docs/ai/capability-map.toml")));
    aliases.iter().find(|(alias, _)| alias == name).map_or(name, |(_, id)| id.as_str())
}

fn parse_aliases(text: &str) -> Vec<(String, String)> {
    let Ok(map) = text.parse::<toml::Table>() else { return Vec::new() };
    let rows = map.get("capability").and_then(toml::Value::as_array).into_iter().flatten();
    rows.filter_map(|row| Some((row.get("id")?.as_str()?, row.get("aliases")?.as_array()?)))
        .flat_map(|(id, aliases)| aliases.iter().filter_map(toml::Value::as_str).map(move |a| (a.to_owned(), id.to_owned())))
        .collect()
}

/// What is asked for, and the user's choices for this capability (D14, kept by the caller).
#[derive(Debug, Clone)]
pub struct RouteRequest {
    /// BCP 47 tag of the job's language, when it has one.
    pub language: Option<String>,
    /// Resolution key (`1080p`), when the job has one; without it the largest need counts.
    pub resolution: Option<String>,
    /// The job's task class.
    pub class: Class,
    /// The implementation the user pinned.
    pub pinned: Option<String>,
    /// The implementations the user excluded.
    pub excluded: Vec<String>,
    /// The implementation that has just failed: another one then needs approval (AC-35).
    pub failed: Option<String>,
    /// The claimed behaviour per weights SHA-256 (lower case); a weight not listed is `unknown`.
    pub behaviour: BTreeMap<String, Behaviour>,
    /// The weights of the model the user chose for this capability (`models.capability.choose`).
    pub chosen_weights: Vec<String>,
}

impl Default for RouteRequest {
    fn default() -> Self {
        Self {
            language: None,
            resolution: None,
            class: Class::Background,
            pinned: None,
            excluded: Vec::new(),
            failed: None,
            behaviour: BTreeMap::new(),
            chosen_weights: Vec::new(),
        }
    }
}

/// Why a candidate would or would not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Runnable,
    Excluded,
    LanguageNotCovered,
    OtherPinned,
    ModelBlocked,
    BehaviourNeedsPin,
    ModelNeedsAcceptance,
    ModelMissing,
    NoValidatedPath,
    InvalidPaths,
    DoesNotFit,
    Waiting,
    NeedsApproval,
    NeedsApprovalAfterFailure,
}

impl Code {
    /// The stable name in the record and the route reason.
    pub fn name(self) -> &'static str {
        match self {
            Self::Runnable => "runnable",
            Self::Excluded => "excluded",
            Self::LanguageNotCovered => "language_not_covered",
            Self::OtherPinned => "other_pinned",
            Self::ModelBlocked => "model_blocked",
            Self::BehaviourNeedsPin => "behaviour_needs_pin",
            Self::ModelNeedsAcceptance => "model_needs_acceptance",
            Self::ModelMissing => "model_missing",
            Self::NoValidatedPath => "no_validated_path",
            Self::InvalidPaths => "invalid_paths",
            Self::DoesNotFit => "does_not_fit",
            Self::Waiting => "waiting",
            Self::NeedsApproval => "needs_approval",
            Self::NeedsApprovalAfterFailure => "needs_approval_after_failure",
        }
    }
}

// The order of the variants is the order of the candidates (D13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Model {
    Accepted,
    NeedsAcceptance,
    Missing,
    NeedsChoice,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Machine {
    Now,
    Waiting,
    Approval,
    Never,
}

/// One installed implementation and its standing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub implementation: String,
    pub version: String,
    pub code: Code,
    /// The planned path, the blocking reason or the wait; may be empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub would_run: bool,
    /// The claimed behaviour of the model, when one of its weights carries a label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behaviour: Option<Behaviour>,
}

/// The answer for one capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub capability: String,
    pub language: Option<String>,
    pub pinned: Option<String>,
    /// The first candidate that would run now.
    pub chosen: Option<String>,
    pub candidates: Vec<Candidate>,
}

impl Selection {
    /// The `route_decision` of the job: at most [`MAX_RECORD_BYTES`]; when the list does not
    /// fit, its end is left out and `omitted` says how many.
    pub fn record(&self) -> Value {
        let short = |s: &Option<String>| s.as_ref().map(|s| s.chars().take(64).collect::<String>());
        let mut kept = self.candidates.len();
        loop {
            let record = json!({
                "schemaVersion": RECORD_SCHEMA_VERSION,
                "policyVersion": POLICY_VERSION,
                "capability": self.capability.chars().take(64).collect::<String>(),
                "language": short(&self.language),
                "pinned": short(&self.pinned),
                "chosen": self.chosen,
                "candidates": self.candidates.iter().take(kept).collect::<Vec<_>>(),
                "omitted": self.candidates.len().saturating_sub(kept),
            });
            if kept == 0 || record.to_string().len() <= MAX_RECORD_BYTES {
                return record;
            }
            kept = kept.saturating_sub(kept.div_ceil(8));
        }
    }
}

/// The route selection over the installed manifests and this machine, as it is now.
pub struct CapabilityRoute<'a> {
    pub installed: &'a [InstalledManifest],
    pub models: &'a dyn ModelCheckPort,
    pub manager: &'a Manager,
    pub snapshot: &'a Snapshot,
    pub monitor: &'a Monitor,
    pub request: RouteRequest,
}

impl CapabilityRoute<'_> {
    /// Every installed implementation of `capability` (an id or an alias), in order.
    pub async fn select(&self, capability: &str) -> Selection {
        let capability = canonical_capability(capability);
        let mut rows = Vec::new();
        for found in self.installed.iter().filter(|i| i.manifest.capability.id == capability) {
            rows.push(self.assess(&found.manifest).await);
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.implementation.cmp(&b.1.implementation)));
        let candidates: Vec<Candidate> = rows.into_iter().map(|(_, c)| c).collect();
        Selection {
            capability: capability.to_owned(),
            language: self.request.language.clone(),
            pinned: self.request.pinned.clone(),
            chosen: candidates.iter().find(|c| c.would_run).map(|c| c.implementation.clone()),
            candidates,
        }
    }

    async fn assess(&self, m: &WorkerManifest) -> (SortKey, Candidate) {
        let request = &self.request;
        let implementation = &m.capability.implementation;
        // The user's model choice pins a restricted model's implementation (4.2): without an
        // implementation pin, nothing else is put in its place.
        let chosen_restricted = request.chosen_weights.iter().any(|h| request.behaviour.get(h).is_some_and(|b| b.needs_choice()));
        let uses_chosen = chosen_restricted && m.weights.iter().filter_map(weight_hash).any(|h| request.chosen_weights.contains(&h));
        let pinned = match &request.pinned {
            Some(name) => name == implementation,
            None => uses_chosen,
        };
        let has_pin = request.pinned.is_some() || chosen_restricted;
        let behaviour = m.weights.iter().filter_map(weight_hash).filter_map(|h| request.behaviour.get(&h).copied()).max();
        let validated = !m.paths.is_empty() && m.paths.iter().all(|p| p.get("validated").is_some_and(toml::Value::is_table));
        let excluded = request.excluded.contains(implementation);
        let uncovered = !covers(m.capability.languages.as_deref(), request.language.as_deref());

        // An implementation that is out anyway is not inspected further.
        let (model, machine, code, detail) = if excluded {
            (Model::Blocked, Machine::Never, Code::Excluded, String::new())
        } else if uncovered {
            (Model::Blocked, Machine::Never, Code::LanguageNotCovered, String::new())
        } else {
            let (model, model_detail) = self.model(m).await;
            let (machine, machine_code, machine_detail) = self.machine(m);
            let (code, detail) = match model {
                Model::Blocked => (Code::ModelBlocked, model_detail),
                _ if has_pin && !pinned => (Code::OtherPinned, String::new()),
                Model::NeedsChoice => (Code::BehaviourNeedsPin, model_detail),
                Model::Missing => (Code::ModelMissing, model_detail),
                Model::NeedsAcceptance => (Code::ModelNeedsAcceptance, model_detail),
                Model::Accepted => {
                    if machine == Machine::Now && !pinned && request.failed.as_ref().is_some_and(|f| f != implementation) {
                        (Code::NeedsApprovalAfterFailure, machine_detail)
                    } else {
                        (machine_code, machine_detail)
                    }
                }
            };
            (model, machine, code, detail)
        };
        let key = (!pinned, excluded || uncovered, model, machine, !validated);
        let candidate = Candidate {
            implementation: implementation.clone(),
            version: m.capability.version.clone(),
            code,
            detail: detail.chars().take(200).collect(),
            would_run: code == Code::Runnable,
            behaviour,
        };
        (key, candidate)
    }

    /// The weakest answer over the listed weights; no listed weight needs no model. Weights with a
    /// `variant` are alternatives of one another: the best of them counts, as one of those weights.
    async fn model(&self, m: &WorkerManifest) -> (Model, String) {
        if m.weights.len() > MAX_WEIGHTS {
            return (Model::Blocked, format!("more than {MAX_WEIGHTS} weight files"));
        }
        let mut worst = (Model::Accepted, String::new());
        let mut variant: Option<(Model, String)> = None;
        for weight in &m.weights {
            let text = |key: &str| weight.get(key).and_then(toml::Value::as_str);
            let file = text("file").unwrap_or("");
            let format = text("format").or_else(|| file.rsplit_once('.').map(|(_, ext)| ext));
            let restricted = weight_hash(weight)
                .is_some_and(|h| self.request.behaviour.get(&h).is_some_and(|b| b.needs_choice()) && !self.request.chosen_weights.contains(&h));
            let found = match (text("sha256"), format) {
                _ if restricted => (Model::NeedsChoice, file.to_owned()),
                (Some(sha256), Some(format)) => match prepare_model(self.models, &ModelExpectation { sha256, formats: &[format] }).await {
                    Ok(Preparation::Ready { .. }) => (Model::Accepted, String::new()),
                    Ok(Preparation::NeedsAcceptance { .. }) => (Model::NeedsAcceptance, file.to_owned()),
                    Ok(Preparation::Suggest { .. }) => (Model::Missing, file.to_owned()),
                    Ok(Preparation::Blocked(reason)) => (Model::Blocked, format!("{file}: {}", reason.name())),
                    Err(e) => (Model::Blocked, format!("{file}: {}", e.code())),
                },
                _ => (Model::Blocked, format!("{file}: no hash or format in the manifest")),
            };
            if text("variant").is_some() {
                if variant.as_ref().is_none_or(|best| found.0 < best.0) {
                    variant = Some(found);
                }
            } else if found.0 > worst.0 {
                worst = found;
            }
        }
        match variant {
            Some(best) if best.0 > worst.0 => best,
            _ => worst,
        }
    }

    fn machine(&self, m: &WorkerManifest) -> (Machine, Code, String) {
        if m.paths.is_empty() {
            return (Machine::Never, Code::NoValidatedPath, String::new());
        }
        let paths = match execution_paths(m, self.request.resolution.as_deref()) {
            Ok(paths) => paths,
            Err(reason) => return (Machine::Never, Code::InvalidPaths, reason),
        };
        let job = Job { class: self.request.class, work_units: None };
        match plan(&job, &paths, self.manager, self.snapshot, self.monitor).decision {
            Decision::Run { path, .. } => (Machine::Now, Code::Runnable, path),
            Decision::Wait { path, .. } => (Machine::Waiting, Code::Waiting, path),
            Decision::NeedsApproval { path, .. } => (Machine::Approval, Code::NeedsApproval, path),
            Decision::Unavailable => (Machine::Never, Code::DoesNotFit, String::new()),
            Decision::InvalidPaths { reason } => (Machine::Never, Code::InvalidPaths, reason),
        }
    }
}

type SortKey = (bool, bool, Model, Machine, bool);

#[async_trait]
impl RoutePort for CapabilityRoute<'_> {
    async fn explain(&self, capability: &str) -> Result<Vec<RouteChoice>, AiJobsError> {
        let selection = self.select(capability).await;
        Ok(selection
            .candidates
            .into_iter()
            .map(|c| RouteChoice {
                reason: if c.detail.is_empty() { c.code.name().to_owned() } else { format!("{}: {}", c.code.name(), c.detail) },
                implementation: c.implementation,
                would_run: c.would_run,
            })
            .collect())
    }
}

/// The SHA-256 a manifest weight states, in lower case.
fn weight_hash(weight: &toml::Table) -> Option<String> {
    weight.get("sha256").and_then(toml::Value::as_str).map(str::to_ascii_lowercase)
}

/// Whether the listed tags cover the wanted one: equal, or one a subtag prefix of the other.
fn covers(listed: Option<&[String]>, wanted: Option<&str>) -> bool {
    let (Some(listed), Some(wanted)) = (listed, wanted) else { return true };
    let wanted = wanted.to_ascii_lowercase();
    let prefix = |long: &str, short: &str| long.strip_prefix(short).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
    listed.iter().map(|l| l.to_ascii_lowercase()).any(|l| prefix(&wanted, &l) || prefix(&l, &wanted))
}

/// The value of a manifest map keyed by resolution (`1080p`, `1080p@fp16`, `any`); without a
/// wanted resolution, the worst one by `pick`.
fn by_resolution<T: Copy>(
    map: Option<&toml::Value>,
    wanted: Option<&str>,
    precision: Option<&str>,
    read: impl Fn(&toml::Value) -> Option<T>,
    pick: impl Fn(T, T) -> T,
) -> Option<T> {
    let map = map?.as_table()?;
    let Some(wanted) = wanted else { return map.values().filter_map(&read).reduce(pick) };
    let keys = [precision.map(|p| format!("{wanted}@{p}")), Some(wanted.to_owned()), precision.map(|p| format!("any@{p}")), Some("any".to_owned())];
    keys.into_iter().flatten().find_map(|k| map.get(&k)).and_then(&read)
}

/// The manifest's `[[paths]]` with their numbers for this job.
fn execution_paths(m: &WorkerManifest, resolution: Option<&str>) -> Result<Vec<ExecutionPath>, String> {
    if m.paths.len() > MAX_PATHS {
        return Err(format!("more than {MAX_PATHS} paths"));
    }
    let bytes = |v: &toml::Value| v.as_integer().and_then(|n| u64::try_from(n).ok()).map(|n| n.saturating_mul(MIB));
    let number = |v: &toml::Value| v.as_float().or_else(|| v.as_integer().map(|n| n as f64));
    let common_ram = m.resources.get("ram_mb").and_then(bytes);
    let mut paths = Vec::new();
    for p in &m.paths {
        let text = |key: &str| p.get(key).and_then(toml::Value::as_str);
        let id = text("id").ok_or("a path has no id")?.to_owned();
        let provider = match text("provider") {
            Some("cuda") => Provider::Cuda,
            Some("tensorrt") => Provider::Tensorrt,
            Some("migraphx") => Provider::Migraphx,
            Some("rocm") => Provider::Rocm,
            Some("openvino") => Provider::Openvino,
            Some("cpu") => Provider::Cpu,
            _ => return Err(format!("path {id}: unknown provider")),
        };
        let tolerance = match p.get("tolerance") {
            Some(t) => Some(t.clone().try_into::<Tolerance>().map_err(|_| format!("path {id}: bad tolerance"))?),
            None => None,
        };
        let validated = p.get("validated");
        let precision = text("precision");
        paths.push(ExecutionPath {
            npu: false,
            reference: p.get("reference").and_then(toml::Value::as_bool).unwrap_or(false),
            provider,
            ram_bytes: p.get("ram_mb").and_then(bytes).or(common_ram),
            vram_bytes: by_resolution(p.get("vram_mb"), resolution, precision, bytes, u64::max),
            cpu_milli: CPU_MILLI,
            units_per_second: by_resolution(p.get("fps_hint"), resolution, precision, number, f64::min),
            tolerance,
            validated_profile: match validated.and_then(|v| v.get("profile")).and_then(toml::Value::as_str) {
                Some("ajanlott") => Some(RamProfile::Recommended),
                Some("minimum") => Some(RamProfile::Minimum),
                _ => None,
            },
            golden_worst: validated.and_then(|v| v.get("golden")).and_then(|g| g.get("worst")).and_then(number),
            id,
        });
    }
    Ok(paths)
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;

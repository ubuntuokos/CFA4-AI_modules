//! The `ai` schema (PG-3): AI jobs, the model registry, the licence acceptances and the
//! Capability and Technology Registry (`technology_manifest`, `validation_evidence`,
//! `compatibility_matrix` — plan §2.4, F2; evidence is bound to concrete
//! version/build/device/driver/runtime/model contexts and never auto-selects without L6 approval).
//!
//! CFA4 never ships models. The registry only records what the user downloaded: the SHA-256 of
//! the files of a model (each with its SHA-256), which of the user's stores holds them, the four licence parts, and the user's one-time acceptance of the
//! terms (`license_acceptance`). Weights stay files. A model that has no acceptance is not run:
//! callers ask [`AiStore::license_accepted`] and there is no silent fallback when the answer is no.
//!
//! Ids are UUIDs chosen by the caller (UUIDv7 by convention, P5); times are `timestamptz` in the
//! database and UTC milliseconds here.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;

use cfa4_store::ext::{check_sha256, check_text, check_uuid};
use cfa4_store::{Store, StoreError};

mod engine_cache;
pub use engine_cache::{
    DEFAULT_ENGINE_CACHE_LIMIT_BYTES, EngineCacheEntry, EngineCacheKeyInput, NewEngineCacheEntry, prepare_engine_cache_dir, verify_engine_artifact,
};
mod outcome;
pub use outcome::{Confidence, DecisionContext, DecisionOutcome, DecisionState, OutcomeStatus, Reviewer};
mod browse;
mod experience;
mod export;
mod policy;
pub use browse::{DecisionDetail, DecisionPage, DecisionSummary, ReviewEntry};
pub use experience::Experience;
pub use export::ExportSummary;
pub use policy::{PolicyAction, PolicyCandidate, PolicyState};
mod surface;
mod technology;
pub use surface::{MAX_SURFACE_BYTES, MAX_SURFACES, SurfaceKey, SurfaceRow};

/// A route decision larger than this is refused (hostile input).
const MAX_ROUTE_BYTES: usize = 64 * 1024;
/// At most this many rows come back from a list.
const MAX_ROWS: i64 = 1_000;
/// A model has at most this many files.
const MAX_ARTIFACTS: usize = cfa4_ai_models::record::MAX_ARTIFACTS;
/// A journalled step or audit event is at most this large (hostile input).
const MAX_DOC_BYTES: usize = 1024 * 1024;

fn check_doc(what: &str, doc: &Value) -> Result<(), StoreError> {
    let len = serde_json::to_vec(doc).map_err(cfa4_store::ext::query_error)?.len();
    if len > MAX_DOC_BYTES {
        return Err(StoreError::Query { detail: format!("{what} is larger than {MAX_DOC_BYTES} bytes") });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAiJob {
    pub id: String,
    /// The `cfa4-tasks` task this job belongs to (one AI job per task).
    pub task_id: String,
    pub capability: String,
    pub implementation: String,
    pub route_decision: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiJob {
    pub id: String,
    pub task_id: String,
    pub capability: String,
    pub implementation: String,
    pub route_decision: Value,
    /// The project version the Preview was made against.
    pub preview_project_version: Option<String>,
    /// The project version Apply was made against.
    pub apply_project_version: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The 14 model states of the model manager (`cfa4-ai-models`), by their snake_case names.
pub const MODEL_STATES: [&str; 14] = [
    "discovered",
    "installable",
    "approved",
    "acquiring",
    "paused",
    "verifying",
    "installed",
    "update_available",
    "incompatible",
    "blocked",
    "quarantined",
    "retired",
    "removing",
    "removed",
];
/// The AI phases of a job (`cfa4-ai-jobs` `JobPhase`), by their snake_case names.
pub const JOB_PHASES: [&str; 8] = ["pending", "preparing_model", "loading", "running", "finishing", "succeeded", "failed", "cancelled"];
/// The three job classes (S3).
pub const JOB_CLASSES: [&str; 3] = ["preview", "background", "final"];
/// Why a job failed (`cfa4-ai-jobs` `FailureKind`), by their snake_case names.
pub const FAILURE_KINDS: [&str; 8] =
    ["worker_crash", "out_of_memory", "timeout", "model_integrity", "license_missing", "security_rejected", "invalid_request", "database_unavailable"];
/// Longest history of phase changes of one job (the table's bound).
const MAX_PHASE_ROWS: i32 = 4096;

/// Whether the job phase `to` may follow `from`. The same table as `cfa4_ai_jobs::JobPhase::can_follow`
/// (a test in `cfa4-ai-runner` keeps the two equal); a terminal phase has no successor.
pub fn phase_follows(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("pending", "preparing_model" | "cancelled" | "failed")
            | ("preparing_model", "loading" | "failed" | "cancelled")
            | ("loading", "running" | "failed" | "cancelled")
            | ("running", "finishing" | "failed" | "cancelled")
            | ("finishing", "succeeded" | "failed" | "cancelled")
    )
}

/// The AI state of a job: class, result key, phase, attempts and failure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobState {
    pub class: String,
    pub cache_key: Option<String>,
    pub phase: String,
    pub attempts: i32,
    pub failure: Option<String>,
}

/// One recorded phase change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseRow {
    pub seq: i32,
    pub from: String,
    pub to: String,
    pub failure: Option<String>,
    pub at: i64,
}

/// The result of a compare-and-set on a job's phase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhaseResult {
    /// Done; the state after the change.
    Changed(JobState),
    /// The job was not in the expected phase; this is the phase it is in.
    Stale { current: String },
    /// No job for that task.
    NoJob,
}

const SOURCE_TRUSTS: [&str; 5] = ["canonical", "validated", "attributed", "unverified", "blocked"];
const SOURCE_STATUSES: [&str; 6] = ["ok", "temporarily_unreachable", "permanently_unreachable", "discontinued", "archived", "withdrawn"];
const FORMATS: [&str; 8] = ["onnx", "safetensors", "gguf", "ggml", "basalt", "pickle", "hdf5", "unknown"];
/// The statuses of a runtime provider (CFA4-MODEL-RUNTIME-MANAGER-001 MR-01).
const RUNTIME_PROVIDER_STATUSES: [&str; 6] = ["discovered", "validation_pending", "validated", "experimental", "hold", "disabled"];
/// Most task, format or device names one provider row holds.
const MAX_PROVIDER_NAMES: usize = 64;

/// A provider id starts with a lowercase letter and holds lowercase letters, digits, `_` or `-`
/// (the same shape as the `ai.runtime_provider.provider_id` check).
fn check_provider_id(id: &str) -> Result<(), StoreError> {
    let mut chars = id.chars();
    let ok = id.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if ok { Ok(()) } else { Err(StoreError::Query { detail: format!("provider id `{id}` must match ^[a-z][a-z0-9_-]{{0,63}}$") }) }
}

fn one_of(field: &str, value: &str, allowed: &[&str]) -> Result<(), StoreError> {
    if allowed.contains(&value) { Ok(()) } else { Err(StoreError::Query { detail: format!("{field} `{value}` is not one of {allowed:?}") }) }
}

/// The four licence parts of a model, as the model manager names them. Unclear weights or dataset
/// terms warn the user; they never block.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLicense {
    pub weights: String,
    pub dataset: String,
    pub code: String,
    pub dependencies: String,
}

/// One file of a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    /// SHA-256 of the file, 64 lowercase hex characters.
    pub sha256: String,
    pub file_name: String,
    /// `onnx`, `safetensors`, `gguf`, `ggml`, `basalt`, `pickle`, `hdf5` or `unknown`.
    pub format: String,
    pub size_bytes: i64,
    pub precision: Option<String>,
    pub quantization: Option<String>,
    /// `weights`, `index`, `config`, `tokenizer`, `adapter` or `other_data`; `None` when not recorded.
    #[serde(default)]
    pub role: Option<String>,
    /// The number of a shard, from 0.
    #[serde(default)]
    pub shard_no: Option<i32>,
    /// What the inspection of the file read (at most 64 KiB), with its own schema version.
    #[serde(default)]
    pub inspection: Option<Value>,
}

/// What one model was made from (`ai.model_lineage`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lineage {
    /// The parent's model key; it stays when the parent is removed.
    pub parent_key: String,
    /// The package id of the parent (the manifest digest or the single file's hash).
    pub parent_package: Option<String>,
    /// `adapter_of`, `converted_from`, `merged_from` or `quantized_from`.
    pub relation: String,
    pub tool: String,
    pub tool_version: String,
    pub params: Value,
}

/// A model revision (the registry row; its files are `artifacts`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewModel {
    pub id: String,
    /// The model manager's model id (`silero/vad`); the identity of the record.
    pub key: String,
    pub family: String,
    pub revision: String,
    pub source_url: String,
    pub source_trust: String,
    pub source_status: String,
    pub license: ModelLicense,
    pub vram_mib: Option<i64>,
    pub ram_mib: Option<i64>,
    /// The claimed behaviour (one of [`BEHAVIOURS`]); `None`: the source says nothing.
    pub behaviour: Option<String>,
    /// Who claims it: `publisher` or `user`.
    pub behaviour_source: Option<String>,
    pub base_model: Option<String>,
    /// One of [`MODEL_STATES`].
    pub state: String,
    pub artifacts: Vec<Artifact>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    #[serde(flatten)]
    pub model: NewModel,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One change of a model's state (`ai.model_event`, append-only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEvent {
    pub key: String,
    pub from_state: Option<String>,
    pub to_state: String,
    pub reason: String,
    pub at: i64,
}

fn event_from(r: &Row) -> Result<ModelEvent, StoreError> {
    let get = |e: tokio_postgres::Error| StoreError::Query { detail: e.to_string() };
    Ok(ModelEvent {
        key: r.try_get("model_key").map_err(get)?,
        from_state: r.try_get("from_state").map_err(get)?,
        to_state: r.try_get("to_state").map_err(get)?,
        reason: r.try_get("reason").map_err(get)?,
        at: r.try_get("at").map_err(get)?,
    })
}

/// The longest stored model key: a 128-character id, `@`, a 128-character revision.
pub const MAX_MODEL_KEY: usize = 257;

/// The stored key of a model revision: `<id>@<revision>`; an empty revision leaves the id as it is.
/// A model id never holds `@` (`cfa4_ai_models::ModelId`), so the first `@` splits the key again.
pub fn store_key(id: &str, revision: &str) -> String {
    if revision.is_empty() { id.to_owned() } else { format!("{id}@{revision}") }
}

/// The id and the revision of a stored key (`None`: no revision part).
pub fn split_store_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('@') {
        Some((id, rev)) => (id, Some(rev)),
        None => (key, None),
    }
}

fn parse_state(name: &str) -> Result<cfa4_ai_models::ModelState, StoreError> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).map_err(|e| StoreError::Query { detail: format!("unknown state `{name}`: {e}") })
}

/// A store the user chose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStore {
    pub id: String,
    pub root: String,
    pub label: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseAcceptance {
    pub id: String,
    pub implementation: String,
    pub weight_sha256: String,
    /// Empty: accepted everywhere.
    pub project_ref: String,
    pub accepted_at: i64,
    pub commercial_warning: String,
}

/// Most entries one catalogue holds (the same bound as the snapshot parser).
pub const MAX_CATALOG_ENTRIES: usize = 20_000;

/// One catalogue entry of a provider: metadata only (no file, no download address). `None` and an
/// empty `version` are "unknown".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntryRow {
    pub upstream_id: String,
    /// Empty: the source states no version.
    pub version: String,
    pub display_name: String,
    pub doc_url: Option<String>,
    pub modalities: Vec<String>,
    pub tasks: Vec<String>,
    pub languages: Option<Vec<String>>,
    pub context_tokens: Option<i64>,
    pub license_id: Option<String>,
    pub license_terms_url: Option<String>,
    /// What the source claims (text values), never a CFA4 measurement.
    pub asserted: serde_json::Value,
    /// Unix seconds, UTC.
    pub checked_at: i64,
    pub source_sha256: String,
}

/// A provider's catalogue as imported: the snapshot's identity and its entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCatalog {
    pub provider: String,
    pub snapshot_sha256: String,
    pub generated_at: i64,
    pub imported_at: i64,
    pub entries: Vec<CatalogEntryRow>,
}

/// What is known about a provider's catalogue (no entries).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogInfo {
    pub provider: String,
    pub enabled: bool,
    pub snapshot_sha256: Option<String>,
    pub generated_at: Option<i64>,
    pub imported_at: Option<i64>,
    pub entry_count: i64,
}

/// A runtime provider to store (CFA4-MODEL-RUNTIME-MANAGER-001 MR-01): the program that runs
/// models, not a catalogue entry of models. `version` empty and `None` fields are "unknown".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRuntimeProvider {
    /// Lowercase letters, digits, `_` or `-`; the identity of the provider.
    pub provider_id: String,
    pub display_name: String,
    /// What kind of runtime this is (for example `llama_cpp`, `onnx_runtime`, `magnitude`).
    pub kind: String,
    /// The crate that contains the adapter, when it is a crate of this workspace.
    pub crate_name: Option<String>,
    /// The user-installed binary, when the provider runs one.
    pub binary: Option<String>,
    /// The command line that starts the provider, when it is a separate process.
    pub process_command: Option<String>,
    /// Empty: the version is unknown.
    pub version: String,
    pub manifest_sha256: Option<String>,
    /// Capability ids the provider can run (for example `text_generation`).
    pub tasks: Vec<String>,
    /// Model formats the provider reads (for example `gguf`).
    pub formats: Vec<String>,
    /// Device kinds the provider can use (for example `cuda`, `cpu`).
    pub devices: Vec<String>,
    pub license_id: Option<String>,
    pub limitations: String,
    /// One of [`RUNTIME_PROVIDER_STATUSES`].
    pub status: String,
    pub enabled: bool,
}

/// A stored runtime provider (`ai.runtime_provider`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeProvider {
    #[serde(flatten)]
    pub provider: NewRuntimeProvider,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct AiStore {
    store: Store,
}

const JOB_COLS: &str = "id::text AS id, task_id, capability, implementation, route_decision, preview_project_version, apply_project_version, \
     (extract(epoch from created_at) * 1000)::bigint AS created_ms, (extract(epoch from updated_at) * 1000)::bigint AS updated_ms";
/// The claimed behaviour values (`cfa4_ai_models::Behaviour`).
pub const BEHAVIOURS: [&str; 4] = ["unknown", "standard", "low_restriction", "refusal_modified"];
const MODEL_COLS: &str = "id::text AS id, model_key, family, revision, source_url, source_trust, source_status, license_weights, license_dataset, license_code, \
     license_dependencies, vram_mib, ram_mib, behaviour, behaviour_source, base_model, state, (extract(epoch from created_at) * 1000)::bigint AS created_ms, (extract(epoch from updated_at) * 1000)::bigint AS updated_ms";
const ARTIFACT_COLS: &str = "sha256, file_name, format, size_bytes, precision, quantization, role, shard_no, inspection";
const MAX_INSPECTION_BYTES: usize = 64 * 1024;
const ROLES: [&str; 6] = ["weights", "index", "config", "tokenizer", "adapter", "other_data"];
const STORE_COLS: &str = "id::text AS id, root, label, (extract(epoch from created_at) * 1000)::bigint AS created_ms";
const ACCEPT_COLS: &str =
    "id::text AS id, implementation, weight_sha256, project_ref, (extract(epoch from accepted_at) * 1000)::bigint AS accepted_ms, commercial_warning";
const RUNTIME_PROVIDER_COLS: &str = "provider_id, display_name, kind, crate_name, binary_path, process_command, version, manifest_sha256, tasks, formats, devices, \
     license_id, limitations, status, enabled, (extract(epoch from updated_at) * 1000)::bigint AS updated_ms";

fn corrupt(id: &str, e: impl std::fmt::Display) -> StoreError {
    StoreError::Corrupt { id: id.to_owned(), detail: e.to_string() }
}

fn state_from(row: &Row) -> Result<JobState, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt("ai.job", e);
    Ok(JobState {
        class: row.try_get("class").map_err(get)?,
        cache_key: row.try_get("cache_key").map_err(get)?,
        phase: row.try_get("phase").map_err(get)?,
        attempts: row.try_get("attempts").map_err(get)?,
        failure: row.try_get("failure").map_err(get)?,
    })
}

/// Update the job's phase and add the history row, inside the caller's transaction (the job row is locked).
async fn record_phase(
    tx: &tokio_postgres::Transaction<'_>,
    id: &str,
    task_id: &str,
    from: &str,
    to: &str,
    failure: Option<&str>,
    attempts: Option<i32>,
) -> Result<(), StoreError> {
    let seq: i32 = tx
        .query_one("SELECT COALESCE(max(seq), 0) + 1 FROM ai.job_phase WHERE job_id = $1::text::uuid", &[&id])
        .await
        .map_err(cfa4_store::ext::postgres_error)?
        .try_get(0)
        .map_err(cfa4_store::ext::postgres_error)?;
    if seq > MAX_PHASE_ROWS {
        return Err(StoreError::Query { detail: format!("a job has at most {MAX_PHASE_ROWS} phase changes") });
    }
    tx.execute(
        "UPDATE ai.job SET phase = $2, failure = $3, attempts = COALESCE($4, attempts), updated_at = now() WHERE task_id = $1",
        &[&task_id, &to, &failure, &attempts],
    )
    .await
    .map_err(cfa4_store::ext::postgres_error)?;
    tx.execute(
        "INSERT INTO ai.job_phase (job_id, seq, from_phase, to_phase, failure) VALUES ($1::text::uuid, $2, $3, $4, $5)",
        &[&id, &seq, &from, &to, &failure],
    )
    .await
    .map_err(cfa4_store::ext::postgres_error)?;
    Ok(())
}

fn job_from(row: &Row) -> Result<AiJob, StoreError> {
    let id: String = row.try_get("id").map_err(cfa4_store::ext::postgres_error)?;
    let get = |e: tokio_postgres::Error| corrupt(&id, e);
    Ok(AiJob {
        task_id: row.try_get("task_id").map_err(get)?,
        capability: row.try_get("capability").map_err(get)?,
        implementation: row.try_get("implementation").map_err(get)?,
        route_decision: row.try_get("route_decision").map_err(get)?,
        preview_project_version: row.try_get("preview_project_version").map_err(get)?,
        apply_project_version: row.try_get("apply_project_version").map_err(get)?,
        created_at: row.try_get("created_ms").map_err(get)?,
        updated_at: row.try_get("updated_ms").map_err(get)?,
        id,
    })
}

fn artifact_from(id: &str, row: &Row) -> Result<Artifact, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt(id, e);
    Ok(Artifact {
        sha256: row.try_get("sha256").map_err(get)?,
        file_name: row.try_get("file_name").map_err(get)?,
        format: row.try_get("format").map_err(get)?,
        size_bytes: row.try_get("size_bytes").map_err(get)?,
        precision: row.try_get("precision").map_err(get)?,
        quantization: row.try_get("quantization").map_err(get)?,
        role: row.try_get("role").map_err(get)?,
        shard_no: row.try_get("shard_no").map_err(get)?,
        inspection: row.try_get("inspection").map_err(get)?,
    })
}

/// A model row without its artifacts (the caller fills them in).
fn model_from(row: &Row) -> Result<Model, StoreError> {
    let id: String = row.try_get("id").map_err(cfa4_store::ext::postgres_error)?;
    let get = |e: tokio_postgres::Error| corrupt(&id, e);
    Ok(Model {
        model: NewModel {
            key: row.try_get("model_key").map_err(get)?,
            family: row.try_get("family").map_err(get)?,
            revision: row.try_get("revision").map_err(get)?,
            source_url: row.try_get("source_url").map_err(get)?,
            source_trust: row.try_get("source_trust").map_err(get)?,
            source_status: row.try_get("source_status").map_err(get)?,
            license: ModelLicense {
                weights: row.try_get("license_weights").map_err(get)?,
                dataset: row.try_get("license_dataset").map_err(get)?,
                code: row.try_get("license_code").map_err(get)?,
                dependencies: row.try_get("license_dependencies").map_err(get)?,
            },
            vram_mib: row.try_get("vram_mib").map_err(get)?,
            ram_mib: row.try_get("ram_mib").map_err(get)?,
            behaviour: row.try_get("behaviour").map_err(get)?,
            behaviour_source: row.try_get("behaviour_source").map_err(get)?,
            base_model: row.try_get("base_model").map_err(get)?,
            state: row.try_get("state").map_err(get)?,
            artifacts: Vec::new(),
            id: id.clone(),
        },
        created_at: row.try_get("created_ms").map_err(get)?,
        updated_at: row.try_get("updated_ms").map_err(get)?,
    })
}

fn store_from(row: &Row) -> Result<ModelStore, StoreError> {
    let id: String = row.try_get("id").map_err(cfa4_store::ext::postgres_error)?;
    let get = |e: tokio_postgres::Error| corrupt(&id, e);
    Ok(ModelStore {
        root: row.try_get("root").map_err(get)?,
        label: row.try_get("label").map_err(get)?,
        created_at: row.try_get("created_ms").map_err(get)?,
        id,
    })
}

fn acceptance_from(row: &Row) -> Result<LicenseAcceptance, StoreError> {
    let id: String = row.try_get("id").map_err(cfa4_store::ext::postgres_error)?;
    let get = |e: tokio_postgres::Error| corrupt(&id, e);
    Ok(LicenseAcceptance {
        implementation: row.try_get("implementation").map_err(get)?,
        weight_sha256: row.try_get("weight_sha256").map_err(get)?,
        project_ref: row.try_get("project_ref").map_err(get)?,
        accepted_at: row.try_get("accepted_ms").map_err(get)?,
        commercial_warning: row.try_get("commercial_warning").map_err(get)?,
        id,
    })
}

fn runtime_provider_from(row: &Row) -> Result<RuntimeProvider, StoreError> {
    let id: String = row.try_get("provider_id").map_err(cfa4_store::ext::postgres_error)?;
    let get = |e: tokio_postgres::Error| corrupt(&id, e);
    Ok(RuntimeProvider {
        provider: NewRuntimeProvider {
            provider_id: id.clone(),
            display_name: row.try_get("display_name").map_err(get)?,
            kind: row.try_get("kind").map_err(get)?,
            crate_name: row.try_get("crate_name").map_err(get)?,
            binary: row.try_get("binary_path").map_err(get)?,
            process_command: row.try_get("process_command").map_err(get)?,
            version: row.try_get("version").map_err(get)?,
            manifest_sha256: row.try_get("manifest_sha256").map_err(get)?,
            tasks: row.try_get("tasks").map_err(get)?,
            formats: row.try_get("formats").map_err(get)?,
            devices: row.try_get("devices").map_err(get)?,
            license_id: row.try_get("license_id").map_err(get)?,
            limitations: row.try_get("limitations").map_err(get)?,
            status: row.try_get("status").map_err(get)?,
            enabled: row.try_get("enabled").map_err(get)?,
        },
        updated_at: row.try_get("updated_ms").map_err(get)?,
    })
}

impl AiStore {
    pub fn new(store: Store) -> Self {
        AiStore { store }
    }

    /// Record the AI part of a task. A second call for the same task replaces what was asked and
    /// the route decision (a re-route) and keeps the id and the recorded project versions.
    pub async fn put_job(&self, new: &NewAiJob) -> Result<AiJob, StoreError> {
        check_uuid("job id", &new.id)?;
        check_text("task id", &new.task_id, 1, 256)?;
        check_text("capability", &new.capability, 1, 128)?;
        check_text("implementation", &new.implementation, 1, 128)?;
        if serde_json::to_vec(&new.route_decision).map_err(cfa4_store::ext::query_error)?.len() > MAX_ROUTE_BYTES {
            return Err(StoreError::Query { detail: format!("route decision is larger than {MAX_ROUTE_BYTES} bytes") });
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!(
            "INSERT INTO ai.job (id, task_id, capability, implementation, route_decision) VALUES ($1::text::uuid, $2, $3, $4, $5) \
             ON CONFLICT (task_id) DO UPDATE SET capability = EXCLUDED.capability, implementation = EXCLUDED.implementation, \
             route_decision = EXCLUDED.route_decision, updated_at = now() RETURNING {JOB_COLS}"
        );
        let row = client
            .query_one(&sql, &[&new.id, &new.task_id, &new.capability, &new.implementation, &new.route_decision])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        job_from(&row)
    }

    pub async fn job_for_task(&self, task_id: &str) -> Result<Option<AiJob>, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt(&format!("SELECT {JOB_COLS} FROM ai.job WHERE task_id = $1"), &[&task_id]).await.map_err(cfa4_store::ext::postgres_error)?;
        row.as_ref().map(job_from).transpose()
    }

    /// Keep one finished step of a job run (`ai.job_step`). A step with this number that is already
    /// there stays as it is (`false`), so a step journalled twice after a restart is one row (AC-06).
    /// An error when the job has no row yet.
    pub async fn put_job_step(&self, task_id: &str, number: u64, doc: &Value) -> Result<bool, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let number = i64::try_from(number).map_err(|_| StoreError::Query { detail: "step number out of range".into() })?;
        if number < 1 {
            return Err(StoreError::Query { detail: "step number must be at least 1".into() });
        }
        check_doc("job step", doc)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute("INSERT INTO ai.job_step (task_id, number, doc) VALUES ($1, $2, $3) ON CONFLICT (task_id, number) DO NOTHING", &[&task_id, &number, doc])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// The steps of a job, in order.
    pub async fn job_steps(&self, task_id: &str) -> Result<Vec<Value>, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT doc FROM ai.job_step WHERE task_id = $1 ORDER BY number LIMIT $2", &[&task_id, &MAX_ROWS])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(rows.iter().map(|r| r.get::<_, Value>(0)).collect())
    }

    /// Keep one audit event of a job run (`ai.job_audit`), as the chain made it: `seq`, `hash` and
    /// `prev_hash` are read from the event itself. An event with this `seq` that is already there
    /// stays as it is (`false`). An event without those fields is refused.
    pub async fn put_job_audit(&self, task_id: &str, event: &Value) -> Result<bool, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        check_doc("audit event", event)?;
        let bad = || StoreError::Query { detail: "an audit event needs seq, hash and prev_hash".into() };
        let seq = event.get("seq").and_then(Value::as_i64).filter(|n| *n >= 0).ok_or_else(bad)?;
        let hash = event.get("hash").and_then(Value::as_str).ok_or_else(bad)?;
        let prev = event.get("prev_hash").and_then(Value::as_str).ok_or_else(bad)?;
        check_sha256("audit hash", hash)?;
        check_text("audit prev_hash", prev, 0, 64)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.job_audit (task_id, seq, hash, prev_hash, doc) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (task_id, seq) DO NOTHING",
                &[&task_id, &seq, &hash, &prev, event],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// The audit events of a job, in `seq` order.
    pub async fn job_audit(&self, task_id: &str) -> Result<Vec<Value>, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT doc FROM ai.job_audit WHERE task_id = $1 ORDER BY seq LIMIT $2", &[&task_id, &MAX_ROWS])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(rows.iter().map(|r| r.get::<_, Value>(0)).collect())
    }

    /// Record the class and the result key of a job (once the spec is known). `false`: no job.
    pub async fn set_job_profile(&self, task_id: &str, class: &str, cache_key: &str) -> Result<bool, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        one_of("class", class, &JOB_CLASSES)?;
        check_sha256("cache key", cache_key)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute("UPDATE ai.job SET class = $2, cache_key = $3, updated_at = now() WHERE task_id = $1", &[&task_id, &class, &cache_key])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// The AI state of the job of a task.
    pub async fn job_state(&self, task_id: &str) -> Result<Option<JobState>, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt("SELECT class, cache_key, phase, attempts, failure FROM ai.job WHERE task_id = $1", &[&task_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        row.as_ref().map(state_from).transpose()
    }

    /// Change the phase of a job from `expected_from` to `to`, in one transaction under a row lock,
    /// and record the change. A job that is in another phase is left alone (`Stale`), so two
    /// supervisors can never both move it. `failure` is needed for `failed` and refused otherwise.
    pub async fn advance_phase(&self, task_id: &str, expected_from: &str, to: &str, failure: Option<&str>) -> Result<PhaseResult, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        one_of("phase", expected_from, &JOB_PHASES)?;
        one_of("phase", to, &JOB_PHASES)?;
        if (to == "failed") != failure.is_some() {
            return Err(StoreError::Query { detail: "a failure kind goes with the phase `failed` and only with it".into() });
        }
        if let Some(f) = failure {
            one_of("failure", f, &FAILURE_KINDS)?;
        }
        if !phase_follows(expected_from, to) {
            return Err(StoreError::Query { detail: format!("phase `{to}` may not follow `{expected_from}`") });
        }
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        let Some(row) = tx
            .query_opt("SELECT id::text AS id, phase FROM ai.job WHERE task_id = $1 FOR UPDATE", &[&task_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?
        else {
            return Ok(PhaseResult::NoJob);
        };
        let id: String = row.try_get("id").map_err(cfa4_store::ext::postgres_error)?;
        let current: String = row.try_get("phase").map_err(cfa4_store::ext::postgres_error)?;
        if current != expected_from {
            return Ok(PhaseResult::Stale { current });
        }
        record_phase(&tx, &id, task_id, expected_from, to, failure, None).await?;
        let state = tx
            .query_one("SELECT class, cache_key, phase, attempts, failure FROM ai.job WHERE task_id = $1", &[&task_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let state = state_from(&state)?;
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        Ok(PhaseResult::Changed(state))
    }

    /// Start a failed job again (a new attempt): `failed` to `pending`, `attempts + 1`, in one
    /// transaction. Refused when it has had `max_attempts` already. Whether the failure kind may be
    /// retried at all is the Job Manager's policy (`FailureKind::retryable`), not decided here.
    pub async fn restart_job(&self, task_id: &str, max_attempts: i32) -> Result<PhaseResult, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        if !(1..=64).contains(&max_attempts) {
            return Err(StoreError::Query { detail: "max attempts must be 1..=64".into() });
        }
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        let Some(row) = tx
            .query_opt("SELECT id::text AS id, phase, attempts FROM ai.job WHERE task_id = $1 FOR UPDATE", &[&task_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?
        else {
            return Ok(PhaseResult::NoJob);
        };
        let id: String = row.try_get("id").map_err(cfa4_store::ext::postgres_error)?;
        let current: String = row.try_get("phase").map_err(cfa4_store::ext::postgres_error)?;
        let attempts: i32 = row.try_get("attempts").map_err(cfa4_store::ext::postgres_error)?;
        if current != "failed" {
            return Ok(PhaseResult::Stale { current });
        }
        if attempts >= max_attempts {
            return Err(StoreError::Query { detail: format!("the job has had its {max_attempts} attempts") });
        }
        record_phase(&tx, &id, task_id, "failed", "pending", None, Some(attempts + 1)).await?;
        let state = tx
            .query_one("SELECT class, cache_key, phase, attempts, failure FROM ai.job WHERE task_id = $1", &[&task_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let state = state_from(&state)?;
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        Ok(PhaseResult::Changed(state))
    }

    /// The jobs that are not finished (`pending` is not unfinished: nothing has started), as
    /// `(task id, phase)`: the ones a restart has to settle, because the supervisor that moved them
    /// is gone. Oldest first, at most `MAX_ROWS`.
    pub async fn unfinished_jobs(&self) -> Result<Vec<(String, String)>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT task_id, phase FROM ai.job WHERE phase IN ('preparing_model', 'loading', 'running', 'finishing') ORDER BY updated_at, task_id LIMIT $1",
                &[&MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter()
            .map(|r| Ok((r.try_get("task_id").map_err(cfa4_store::ext::postgres_error)?, r.try_get("phase").map_err(cfa4_store::ext::postgres_error)?)))
            .collect()
    }

    /// Every phase change of the job of a task, oldest first.
    pub async fn phase_history(&self, task_id: &str) -> Result<Vec<PhaseRow>, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT p.seq, p.from_phase, p.to_phase, p.failure, (extract(epoch from p.at) * 1000)::bigint AS at_ms \
                 FROM ai.job_phase p JOIN ai.job j ON j.id = p.job_id WHERE j.task_id = $1 ORDER BY p.seq",
                &[&task_id],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter()
            .map(|r| {
                let get = |e: tokio_postgres::Error| corrupt(task_id, e);
                Ok(PhaseRow {
                    seq: r.try_get("seq").map_err(get)?,
                    from: r.try_get("from_phase").map_err(get)?,
                    to: r.try_get("to_phase").map_err(get)?,
                    failure: r.try_get("failure").map_err(get)?,
                    at: r.try_get("at_ms").map_err(get)?,
                })
            })
            .collect()
    }

    /// Record the project version Preview and/or Apply used; `None` leaves a value as it is.
    /// `false`: no job for that task.
    pub async fn set_project_versions(&self, task_id: &str, preview: Option<&str>, apply: Option<&str>) -> Result<bool, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        for v in [preview, apply].into_iter().flatten() {
            check_text("project version", v, 1, 256)?;
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "UPDATE ai.job SET preview_project_version = COALESCE($2, preview_project_version), \
                 apply_project_version = COALESCE($3, apply_project_version), updated_at = now() WHERE task_id = $1",
                &[&task_id, &preview, &apply],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// Add a model revision with its files, or replace what is known about the record with this
    /// key (the id of the first record stays; its files are replaced in the same transaction).
    pub async fn put_model(&self, new: &NewModel) -> Result<Model, StoreError> {
        check_uuid("model id", &new.id)?;
        check_text("model key", &new.key, 1, MAX_MODEL_KEY)?;
        check_text("family", &new.family, 1, 128)?;
        check_text("revision", &new.revision, 0, 128)?;
        check_text("source url", &new.source_url, 0, 2048)?;
        one_of("source trust", &new.source_trust, &SOURCE_TRUSTS)?;
        one_of("source status", &new.source_status, &SOURCE_STATUSES)?;
        one_of("state", &new.state, &MODEL_STATES)?;
        for (field, v) in [
            ("weights licence", &new.license.weights),
            ("dataset licence", &new.license.dataset),
            ("code licence", &new.license.code),
            ("dependencies licence", &new.license.dependencies),
        ] {
            check_text(field, v, 0, 256)?;
        }
        for v in [new.vram_mib, new.ram_mib].into_iter().flatten() {
            if v < 0 {
                return Err(StoreError::Query { detail: "memory needs must not be negative".into() });
            }
        }
        if let Some(v) = &new.behaviour {
            one_of("behaviour", v, &BEHAVIOURS)?;
        }
        if let Some(v) = &new.behaviour_source {
            one_of("behaviour source", v, &["publisher", "user"])?;
        }
        if let Some(v) = &new.base_model {
            check_text("base model", v, 1, 128)?;
        }
        if new.artifacts.is_empty() || new.artifacts.len() > MAX_ARTIFACTS {
            return Err(StoreError::Query { detail: format!("a model needs 1..={MAX_ARTIFACTS} files") });
        }
        let mut names = std::collections::BTreeSet::new();
        for a in &new.artifacts {
            check_sha256("artifact sha256", &a.sha256)?;
            check_text("file name", &a.file_name, 1, 255)?;
            if !cfa4_ai_models::manifest::is_safe_path(&a.file_name) {
                return Err(StoreError::Query { detail: "a file name must be a safe relative path".into() });
            }
            if !names.insert(a.file_name.as_str()) {
                return Err(StoreError::Query { detail: "a file is listed twice".into() });
            }
            if let Some(role) = &a.role {
                one_of("role", role, &ROLES)?;
            }
            if a.shard_no.is_some_and(|n| n < 0) {
                return Err(StoreError::Query { detail: "a shard number must not be negative".into() });
            }
            if let Some(doc) = &a.inspection
                && serde_json::to_vec(doc).map_err(cfa4_store::ext::query_error)?.len() > MAX_INSPECTION_BYTES
            {
                return Err(StoreError::Query { detail: format!("an inspection is larger than {MAX_INSPECTION_BYTES} bytes") });
            }
            one_of("format", &a.format, &FORMATS)?;
            if a.size_bytes <= 0 {
                return Err(StoreError::Query { detail: "file size must be positive".into() });
            }
            for v in [&a.precision, &a.quantization].into_iter().flatten() {
                check_text("precision or quantization", v, 1, 32)?;
            }
        }
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        let sql = format!(
            "INSERT INTO ai.model (id, model_key, family, revision, source_url, source_trust, source_status, license_weights, license_dataset, \
             license_code, license_dependencies, vram_mib, ram_mib, state, behaviour, behaviour_source, base_model) \
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17) \
             ON CONFLICT (model_key) DO UPDATE SET family = EXCLUDED.family, revision = EXCLUDED.revision, source_url = EXCLUDED.source_url, \
             source_trust = EXCLUDED.source_trust, source_status = EXCLUDED.source_status, license_weights = EXCLUDED.license_weights, \
             license_dataset = EXCLUDED.license_dataset, license_code = EXCLUDED.license_code, license_dependencies = EXCLUDED.license_dependencies, \
             vram_mib = EXCLUDED.vram_mib, ram_mib = EXCLUDED.ram_mib, state = EXCLUDED.state, updated_at = now(), \
             behaviour = CASE WHEN ai.model.revision = EXCLUDED.revision THEN COALESCE(EXCLUDED.behaviour, ai.model.behaviour) ELSE EXCLUDED.behaviour END, \
             behaviour_source = CASE WHEN ai.model.revision = EXCLUDED.revision THEN COALESCE(EXCLUDED.behaviour_source, ai.model.behaviour_source) ELSE EXCLUDED.behaviour_source END, \
             base_model = CASE WHEN ai.model.revision = EXCLUDED.revision THEN COALESCE(EXCLUDED.base_model, ai.model.base_model) ELSE EXCLUDED.base_model END RETURNING {MODEL_COLS}"
        );
        // the state before this write, so that the history holds the first record and every change
        let before: Option<String> = tx
            .query_opt("SELECT state FROM ai.model WHERE model_key = $1 FOR UPDATE", &[&new.key])
            .await
            .map_err(cfa4_store::ext::postgres_error)?
            .map(|r| r.try_get(0))
            .transpose()
            .map_err(|e| StoreError::Query { detail: e.to_string() })?;
        let row = tx
            .query_one(
                &sql,
                &[
                    &new.id,
                    &new.key,
                    &new.family,
                    &new.revision,
                    &new.source_url,
                    &new.source_trust,
                    &new.source_status,
                    &new.license.weights,
                    &new.license.dataset,
                    &new.license.code,
                    &new.license.dependencies,
                    &new.vram_mib,
                    &new.ram_mib,
                    &new.state,
                    &new.behaviour,
                    &new.behaviour_source,
                    &new.base_model,
                ],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let mut model = model_from(&row)?;
        tx.execute("DELETE FROM ai.model_artifact WHERE model_id = $1::text::uuid", &[&model.model.id]).await.map_err(cfa4_store::ext::postgres_error)?;
        for a in &new.artifacts {
            tx.execute(
                "INSERT INTO ai.model_artifact (model_id, sha256, file_name, format, size_bytes, precision, quantization, role, shard_no, inspection) \
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                &[&model.model.id, &a.sha256, &a.file_name, &a.format, &a.size_bytes, &a.precision, &a.quantization, &a.role, &a.shard_no, &a.inspection],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        }
        if before.as_deref() != Some(new.state.as_str()) {
            tx.execute("INSERT INTO ai.model_event (model_key, from_state, to_state, reason) VALUES ($1, $2, $3, '')", &[&new.key, &before, &new.state])
                .await
                .map_err(cfa4_store::ext::postgres_error)?;
        }
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        model.model.artifacts = new.artifacts.clone();
        Ok(model)
    }

    async fn with_artifacts(&self, rows: &[Row]) -> Result<Vec<Model>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut m = model_from(row)?;
            let files = client
                .query(&format!("SELECT {ARTIFACT_COLS} FROM ai.model_artifact WHERE model_id = $1::text::uuid ORDER BY file_name, sha256"), &[&m.model.id])
                .await
                .map_err(cfa4_store::ext::postgres_error)?;
            m.model.artifacts = files.iter().map(|r| artifact_from(&m.model.id, r)).collect::<Result<_, _>>()?;
            out.push(m);
        }
        Ok(out)
    }

    pub async fn model_by_key(&self, key: &str) -> Result<Option<Model>, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client.query(&format!("SELECT {MODEL_COLS} FROM ai.model WHERE model_key = $1"), &[&key]).await.map_err(cfa4_store::ext::postgres_error)?;
        Ok(self.with_artifacts(&rows).await?.pop())
    }

    /// The model a file (by hash) belongs to.
    pub async fn model_by_sha(&self, sha256: &str) -> Result<Option<Model>, StoreError> {
        check_sha256("sha256", sha256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                &format!(
                    "SELECT {MODEL_COLS} FROM ai.model WHERE id IN (SELECT model_id FROM ai.model_artifact WHERE sha256 = $1) ORDER BY created_at, id LIMIT 1"
                ),
                &[&sha256],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(self.with_artifacts(&rows).await?.pop())
    }

    /// Every model that is not removed, by key (at most 1000), with its files.
    pub async fn models(&self) -> Result<Vec<Model>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!("SELECT {MODEL_COLS} FROM ai.model WHERE state <> 'removed' ORDER BY model_key LIMIT $1");
        let rows = client.query(&sql, &[&MAX_ROWS]).await.map_err(cfa4_store::ext::postgres_error)?;
        self.with_artifacts(&rows).await
    }

    /// Records who says how a model revision behaves. `Ok(false)`: no such model.
    pub async fn set_model_behaviour(&self, id: &str, revision: &str, behaviour: &str, source: &str, base_model: Option<&str>) -> Result<bool, StoreError> {
        check_text("model id", id, 1, 128)?;
        check_text("revision", revision, 0, 128)?;
        one_of("behaviour", behaviour, &BEHAVIOURS)?;
        one_of("behaviour source", source, &["publisher", "user"])?;
        if let Some(v) = base_model {
            check_text("base model", v, 1, 128)?;
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let changed = client
            .execute(
                "UPDATE ai.model SET behaviour = $3, behaviour_source = $4, base_model = $5, updated_at = now() \
                 WHERE (model_key = $1::text OR left(model_key, length($1::text) + 1) = $1::text || '@') AND revision = $2",
                &[&id, &revision, &behaviour, &source, &base_model],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(changed > 0)
    }

    /// Adds a model **revision** as its own row: the key becomes `<id>@<revision>` ([`store_key`]),
    /// so a new revision does not overwrite the older one (plan 1.6, 6g.2). `new.key` is the model
    /// id and must not hold `@`.
    pub async fn put_model_revision(&self, new: &NewModel) -> Result<Model, StoreError> {
        if new.key.contains('@') {
            return Err(StoreError::Query { detail: "a model id must not contain `@`".into() });
        }
        self.put_model(&NewModel { key: store_key(&new.key, &new.revision), ..new.clone() }).await
    }

    /// Every revision of a model id (at most 1000), oldest first, with its files.
    pub async fn models_by_id(&self, id: &str) -> Result<Vec<Model>, StoreError> {
        check_text("model id", id, 1, 128)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!(
            "SELECT {MODEL_COLS} FROM ai.model WHERE model_key = $1::text OR left(model_key, length($1::text) + 1) = $1::text || '@' \
             ORDER BY created_at, model_key LIMIT $2"
        );
        let rows = client.query(&sql, &[&id, &MAX_ROWS]).await.map_err(cfa4_store::ext::postgres_error)?;
        self.with_artifacts(&rows).await
    }

    /// Moves a model to `to` along the allowed transitions of `cfa4_ai_models::ModelState` (D4) and
    /// appends the change to `ai.model_event`, both in one transaction. `Ok(false)`: unknown model.
    /// A transition the state machine does not allow is an error and writes nothing.
    pub async fn transition_model(&self, key: &str, to: &str, reason: &str) -> Result<bool, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        one_of("state", to, &MODEL_STATES)?;
        check_text("reason", reason, 0, 256)?;
        let to_state = parse_state(to)?;
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        let Some(row) = tx.query_opt("SELECT state FROM ai.model WHERE model_key = $1 FOR UPDATE", &[&key]).await.map_err(cfa4_store::ext::postgres_error)?
        else {
            return Ok(false);
        };
        let from: String = row.try_get(0).map_err(|e| StoreError::Query { detail: e.to_string() })?;
        parse_state(&from)?.transition(to_state).map_err(|e| StoreError::Query { detail: e.to_string() })?;
        tx.execute("UPDATE ai.model SET state = $2, updated_at = now() WHERE model_key = $1", &[&key, &to]).await.map_err(cfa4_store::ext::postgres_error)?;
        tx.execute("INSERT INTO ai.model_event (model_key, from_state, to_state, reason) VALUES ($1, $2, $3, $4)", &[&key, &from, &to, &reason])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        Ok(true)
    }

    /// Keep what a model was made from; the same parent and relation is one row, the latest. `false`:
    /// unknown model.
    pub async fn add_lineage(&self, key: &str, from: &Lineage) -> Result<bool, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        check_text("parent key", &from.parent_key, 1, MAX_MODEL_KEY)?;
        if let Some(package) = &from.parent_package {
            check_sha256("parent package", package)?;
        }
        one_of("relation", &from.relation, &["adapter_of", "converted_from", "merged_from", "quantized_from"])?;
        check_text("tool", &from.tool, 0, 128)?;
        check_text("tool version", &from.tool_version, 0, 128)?;
        if serde_json::to_vec(&from.params).map_err(cfa4_store::ext::query_error)?.len() > MAX_INSPECTION_BYTES {
            return Err(StoreError::Query { detail: format!("lineage parameters are larger than {MAX_INSPECTION_BYTES} bytes") });
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let known = client.query_opt("SELECT 1 FROM ai.model WHERE model_key = $1", &[&key]).await.map_err(cfa4_store::ext::postgres_error)?;
        if known.is_none() {
            return Ok(false);
        }
        client
            .execute(
                "INSERT INTO ai.model_lineage (model_id, parent_key, parent_package, relation, tool, tool_version, params) \
                 SELECT id, $2, $3, $4, $5, $6, $7 FROM ai.model WHERE model_key = $1 ON CONFLICT (model_id, parent_key, relation) DO UPDATE SET \
                 parent_package = EXCLUDED.parent_package, tool = EXCLUDED.tool, tool_version = EXCLUDED.tool_version, params = EXCLUDED.params, at = now()",
                &[&key, &from.parent_key, &from.parent_package, &from.relation, &from.tool, &from.tool_version, &from.params],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(true)
    }

    /// The keys of the models recorded as adapters of `parent` (the removed ones left out).
    pub async fn adapters_of(&self, parent: &str) -> Result<Vec<String>, StoreError> {
        check_text("model key", parent, 1, MAX_MODEL_KEY)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT m.model_key FROM ai.model_lineage l JOIN ai.model m ON m.id = l.model_id \
                 WHERE l.parent_key = $1 AND l.relation = 'adapter_of' AND m.state <> 'removed' ORDER BY m.model_key LIMIT $2",
                &[&parent, &MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(|r| r.try_get(0).map_err(cfa4_store::ext::postgres_error)).collect()
    }

    /// What a model was made from, oldest first (at most 1000).
    pub async fn lineage(&self, key: &str) -> Result<Vec<Lineage>, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT l.parent_key, l.parent_package, l.relation, l.tool, l.tool_version, l.params FROM ai.model_lineage l \
                 JOIN ai.model m ON m.id = l.model_id WHERE m.model_key = $1 ORDER BY l.id LIMIT $2",
                &[&key, &MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let get = cfa4_store::ext::postgres_error;
        rows.iter()
            .map(|r| {
                Ok(Lineage {
                    parent_key: r.try_get(0).map_err(get)?,
                    parent_package: r.try_get(1).map_err(get)?,
                    relation: r.try_get(2).map_err(get)?,
                    tool: r.try_get(3).map_err(get)?,
                    tool_version: r.try_get(4).map_err(get)?,
                    params: r.try_get(5).map_err(get)?,
                })
            })
            .collect()
    }

    /// Keep what one check of a model's file found. `false`: unknown model.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_verification(
        &self,
        key: &str,
        sha256: &str,
        kind: &str,
        result: &str,
        claimed: Option<&str>,
        measured: Option<&str>,
        detail: &str,
        verdict: Option<&str>,
    ) -> Result<bool, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        check_sha256("verification sha256", sha256)?;
        if let Some(v) = verdict {
            one_of("verdict", v, &["clean", "suspicious", "incomplete", "malicious", "error"])?;
        }
        one_of("check kind", kind, &["hash", "format", "manifest", "license", "compatibility"])?;
        one_of("check result", result, &["pass", "fail", "unknown"])?;
        for v in [claimed, measured].into_iter().flatten() {
            check_text("check value", v, 0, 4096)?;
        }
        check_text("check detail", detail, 0, 4096)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.verification (model_id, sha256, kind, result, claimed, measured, detail, verdict) \
                 SELECT id, $2, $3, $4, left($5, 1024), left($6, 1024), left($7, 1024), $8 FROM ai.model WHERE model_key = $1",
                &[&key, &sha256, &kind, &result, &claimed, &measured, &detail, &verdict],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// The `(kind, result)` of every kept check of a model key, oldest first (at most 1000).
    pub async fn verifications(&self, key: &str) -> Result<Vec<(String, String)>, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT v.kind, v.result FROM ai.verification v JOIN ai.model m ON m.id = v.model_id WHERE m.model_key = $1 ORDER BY v.id LIMIT $2",
                &[&key, &MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(|r| Ok((r.try_get(0).map_err(cfa4_store::ext::postgres_error)?, r.try_get(1).map_err(cfa4_store::ext::postgres_error)?))).collect()
    }

    /// The state history of a model key, oldest first (at most 1000).
    pub async fn model_events(&self, key: &str) -> Result<Vec<ModelEvent>, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT model_key, from_state, to_state, reason, extract(epoch FROM at)::bigint AS at FROM ai.model_event WHERE model_key = $1 ORDER BY id LIMIT $2",
                &[&key, &MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(event_from).collect()
    }

    /// Change the state of a known model. `false`: unknown model.
    pub async fn set_model_state(&self, key: &str, state: &str) -> Result<bool, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        one_of("state", state, &MODEL_STATES)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute("UPDATE ai.model SET state = $2, updated_at = now() WHERE model_key = $1", &[&key, &state])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// Say that a capability uses a model. Idempotent; `false`: unknown model.
    pub async fn link_model_use(&self, key: &str, capability: &str) -> Result<bool, StoreError> {
        check_text("model key", key, 1, MAX_MODEL_KEY)?;
        check_text("capability", capability, 1, 128)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.model_use (model_id, capability) SELECT id, $2 FROM ai.model WHERE model_key = $1 ON CONFLICT DO NOTHING",
                &[&key, &capability],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        if n == 1 {
            return Ok(true);
        }
        let row = client.query_one("SELECT EXISTS (SELECT 1 FROM ai.model WHERE model_key = $1)", &[&key]).await.map_err(cfa4_store::ext::postgres_error)?;
        row.try_get(0).map_err(cfa4_store::ext::postgres_error)
    }

    /// The models a capability uses, oldest first (at most 1000).
    pub async fn models_for(&self, capability: &str) -> Result<Vec<Model>, StoreError> {
        check_text("capability", capability, 1, 128)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql =
            format!("SELECT {MODEL_COLS} FROM ai.model WHERE id IN (SELECT model_id FROM ai.model_use WHERE capability = $1) ORDER BY created_at, id LIMIT $2");
        let rows = client.query(&sql, &[&capability, &MAX_ROWS]).await.map_err(cfa4_store::ext::postgres_error)?;
        self.with_artifacts(&rows).await
    }

    /// Add a store the user chose, or return the one with this root (its id and label stay).
    pub async fn put_store(&self, id: &str, root: &str, label: &str) -> Result<ModelStore, StoreError> {
        check_uuid("store id", id)?;
        check_text("store root", root, 1, 4096)?;
        check_text("store label", label, 0, 128)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute("INSERT INTO ai.model_store (id, root, label) VALUES ($1::text::uuid, $2, $3) ON CONFLICT (root) DO NOTHING", &[&id, &root, &label])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let row =
            client.query_one(&format!("SELECT {STORE_COLS} FROM ai.model_store WHERE root = $1"), &[&root]).await.map_err(cfa4_store::ext::postgres_error)?;
        store_from(&row)
    }

    /// The user's stores in the order they were added. A store whose root is not mounted stays here.
    pub async fn stores(&self) -> Result<Vec<ModelStore>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(&format!("SELECT {STORE_COLS} FROM ai.model_store ORDER BY created_at, id LIMIT $1"), &[&MAX_ROWS])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(store_from).collect()
    }

    /// Replace a provider's catalogue with an imported snapshot, in one transaction: either all of
    /// the new entries are there or the old catalogue is untouched. The user's import is what
    /// enables the provider. Returns the number of entries stored.
    pub async fn put_catalog(&self, new: &NewCatalog) -> Result<usize, StoreError> {
        check_text("provider", &new.provider, 1, 64)?;
        check_sha256("snapshot sha256", &new.snapshot_sha256)?;
        if new.entries.len() > MAX_CATALOG_ENTRIES {
            return Err(StoreError::Query { detail: format!("a catalogue has at most {MAX_CATALOG_ENTRIES} entries") });
        }
        for e in &new.entries {
            check_text("upstream id", &e.upstream_id, 1, 128)?;
            check_text("version", &e.version, 0, 128)?;
            check_text("display name", &e.display_name, 1, 128)?;
            check_sha256("entry source sha256", &e.source_sha256)?;
            if e.modalities.len() > 16 || e.tasks.len() > 32 || e.languages.as_ref().is_some_and(|l| l.len() > 128) {
                return Err(StoreError::Query { detail: "too many modalities, tasks or languages in one entry".into() });
            }
            if e.context_tokens.is_some_and(|c| c < 0) {
                return Err(StoreError::Query { detail: "context size must not be negative".into() });
            }
            if !e.asserted.is_object() {
                return Err(StoreError::Query { detail: "asserted values must be an object".into() });
            }
        }
        let count = i32::try_from(new.entries.len()).map_err(cfa4_store::ext::query_error)?;
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        tx.execute(
            "INSERT INTO ai.provider_catalog (provider, enabled, snapshot_sha256, generated_at, imported_at, entry_count) VALUES ($1, true, $2, $3, $4, $5) \
             ON CONFLICT (provider) DO UPDATE SET enabled = true, snapshot_sha256 = EXCLUDED.snapshot_sha256, generated_at = EXCLUDED.generated_at, \
             imported_at = EXCLUDED.imported_at, entry_count = EXCLUDED.entry_count",
            &[&new.provider, &new.snapshot_sha256, &new.generated_at, &new.imported_at, &count],
        )
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
        tx.execute("DELETE FROM ai.provider_entry WHERE provider = $1", &[&new.provider]).await.map_err(cfa4_store::ext::postgres_error)?;
        for e in &new.entries {
            tx.execute(
                "INSERT INTO ai.provider_entry (provider, upstream_id, version, display_name, doc_url, modalities, tasks, languages, context_tokens, \
                 license_id, license_terms_url, asserted, checked_at, source_sha256) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
                &[
                    &new.provider,
                    &e.upstream_id,
                    &e.version,
                    &e.display_name,
                    &e.doc_url,
                    &e.modalities,
                    &e.tasks,
                    &e.languages,
                    &e.context_tokens,
                    &e.license_id,
                    &e.license_terms_url,
                    &e.asserted,
                    &e.checked_at,
                    &e.source_sha256,
                ],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        }
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        Ok(new.entries.len())
    }

    /// What is known about a provider's catalogue; `None`: nothing was ever imported.
    pub async fn catalog_info(&self, provider: &str) -> Result<Option<CatalogInfo>, StoreError> {
        check_text("provider", provider, 1, 64)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt(
                "SELECT provider, enabled, snapshot_sha256, generated_at, imported_at, entry_count::bigint AS entry_count FROM ai.provider_catalog WHERE provider = $1",
                &[&provider],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let Some(row) = row else { return Ok(None) };
        let get = |e: tokio_postgres::Error| corrupt("ai.provider_catalog", e);
        Ok(Some(CatalogInfo {
            provider: row.try_get("provider").map_err(get)?,
            enabled: row.try_get("enabled").map_err(get)?,
            snapshot_sha256: row.try_get("snapshot_sha256").map_err(get)?,
            generated_at: row.try_get("generated_at").map_err(get)?,
            imported_at: row.try_get("imported_at").map_err(get)?,
            entry_count: row.try_get("entry_count").map_err(get)?,
        }))
    }

    /// A provider's catalogue entries, in id and version order (at most [`MAX_CATALOG_ENTRIES`]).
    pub async fn catalog_entries(&self, provider: &str) -> Result<Vec<CatalogEntryRow>, StoreError> {
        check_text("provider", provider, 1, 64)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT upstream_id, version, display_name, doc_url, modalities, tasks, languages, context_tokens, license_id, license_terms_url, asserted, \
                 checked_at, source_sha256 FROM ai.provider_entry WHERE provider = $1 ORDER BY upstream_id, version LIMIT $2",
                &[&provider, &(MAX_CATALOG_ENTRIES as i64)],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter()
            .map(|row| {
                let get = |e: tokio_postgres::Error| corrupt("ai.provider_entry", e);
                Ok(CatalogEntryRow {
                    upstream_id: row.try_get("upstream_id").map_err(get)?,
                    version: row.try_get("version").map_err(get)?,
                    display_name: row.try_get("display_name").map_err(get)?,
                    doc_url: row.try_get("doc_url").map_err(get)?,
                    modalities: row.try_get("modalities").map_err(get)?,
                    tasks: row.try_get("tasks").map_err(get)?,
                    languages: row.try_get("languages").map_err(get)?,
                    context_tokens: row.try_get("context_tokens").map_err(get)?,
                    license_id: row.try_get("license_id").map_err(get)?,
                    license_terms_url: row.try_get("license_terms_url").map_err(get)?,
                    asserted: row.try_get("asserted").map_err(get)?,
                    checked_at: row.try_get("checked_at").map_err(get)?,
                    source_sha256: row.try_get("source_sha256").map_err(get)?,
                })
            })
            .collect()
    }

    /// Say that a file (by hash) lies in a store. Idempotent; `false`: unknown store.
    pub async fn set_placement(&self, sha256: &str, store_id: &str) -> Result<bool, StoreError> {
        check_sha256("sha256", sha256)?;
        check_uuid("store id", store_id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.model_placement (sha256, store_id) SELECT $1, id FROM ai.model_store WHERE id = $2::text::uuid ON CONFLICT DO NOTHING",
                &[&sha256, &store_id],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        if n == 1 {
            return Ok(true);
        }
        let row = client
            .query_one("SELECT EXISTS (SELECT 1 FROM ai.model_store WHERE id = $1::text::uuid)", &[&store_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        row.try_get(0).map_err(cfa4_store::ext::postgres_error)
    }

    /// Remove the record that a file lies in a store (after a move or a removal). `true`: it existed.
    pub async fn clear_placement(&self, sha256: &str, store_id: &str) -> Result<bool, StoreError> {
        check_sha256("sha256", sha256)?;
        check_uuid("store id", store_id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute("DELETE FROM ai.model_placement WHERE sha256 = $1 AND store_id = $2::text::uuid", &[&sha256, &store_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// The ids of the stores a file lies in.
    pub async fn placements(&self, sha256: &str) -> Result<Vec<String>, StoreError> {
        check_sha256("sha256", sha256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT store_id::text FROM ai.model_placement WHERE sha256 = $1 ORDER BY store_id", &[&sha256])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(|r| r.try_get(0).map_err(cfa4_store::ext::postgres_error)).collect()
    }

    /// Record the user's acceptance of a model's terms. The first acceptance stays: a second call
    /// for the same implementation, weights and project returns it unchanged.
    pub async fn accept_license(
        &self,
        id: &str,
        implementation: &str,
        weight_sha256: &str,
        project_ref: &str,
        commercial_warning: &str,
    ) -> Result<LicenseAcceptance, StoreError> {
        check_uuid("acceptance id", id)?;
        check_text("implementation", implementation, 1, 128)?;
        check_sha256("weight sha256", weight_sha256)?;
        check_text("project", project_ref, 0, 4096)?;
        check_text("commercial warning", commercial_warning, 0, 4096)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO ai.license_acceptance (id, implementation, weight_sha256, project_ref, commercial_warning) \
                 VALUES ($1::text::uuid, $2, $3, $4, $5) ON CONFLICT (implementation, weight_sha256, project_ref) DO NOTHING",
                &[&id, &implementation, &weight_sha256, &project_ref, &commercial_warning],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let row = client
            .query_one(
                &format!("SELECT {ACCEPT_COLS} FROM ai.license_acceptance WHERE implementation = $1 AND weight_sha256 = $2 AND project_ref = $3"),
                &[&implementation, &weight_sha256, &project_ref],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        acceptance_from(&row)
    }

    /// Every acceptance the user gave, oldest first (at most 1000).
    pub async fn acceptances(&self) -> Result<Vec<LicenseAcceptance>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(&format!("SELECT {ACCEPT_COLS} FROM ai.license_acceptance ORDER BY accepted_at, id LIMIT $1"), &[&MAX_ROWS])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(acceptance_from).collect()
    }

    /// Has the user accepted this model's terms, for everywhere or for this project?
    pub async fn license_accepted(&self, implementation: &str, weight_sha256: &str, project_ref: &str) -> Result<bool, StoreError> {
        check_text("implementation", implementation, 1, 128)?;
        check_sha256("weight sha256", weight_sha256)?;
        check_text("project", project_ref, 0, 4096)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM ai.license_acceptance WHERE implementation = $1 AND weight_sha256 = $2 AND project_ref IN ('', $3))",
                &[&implementation, &weight_sha256, &project_ref],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        row.try_get(0).map_err(cfa4_store::ext::postgres_error)
    }

    /// Take an acceptance back; how many rows were removed.
    pub async fn revoke_license(&self, implementation: &str, weight_sha256: &str, project_ref: &str) -> Result<u64, StoreError> {
        check_text("implementation", implementation, 1, 128)?;
        check_sha256("weight sha256", weight_sha256)?;
        check_text("project", project_ref, 0, 4096)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "DELETE FROM ai.license_acceptance WHERE implementation = $1 AND weight_sha256 = $2 AND project_ref = $3",
                &[&implementation, &weight_sha256, &project_ref],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)
    }

    /// Add a runtime provider, or replace the stored row of this provider id (its `provider_id`
    /// stays; `updated_at` moves). The one registry of AI runtime providers (MR-01).
    pub async fn put_runtime_provider(&self, new: &NewRuntimeProvider) -> Result<RuntimeProvider, StoreError> {
        check_provider_id(&new.provider_id)?;
        check_text("display name", &new.display_name, 1, 128)?;
        check_text("kind", &new.kind, 1, 64)?;
        for (field, v) in [("crate name", &new.crate_name), ("binary", &new.binary), ("process command", &new.process_command)] {
            if let Some(v) = v {
                check_text(field, v, 1, if field == "binary" { 4096 } else { 2048 })?;
            }
        }
        check_text("version", &new.version, 0, 128)?;
        if let Some(sha) = &new.manifest_sha256 {
            check_sha256("manifest sha256", sha)?;
        }
        for (field, list) in [("tasks", &new.tasks), ("formats", &new.formats), ("devices", &new.devices)] {
            if list.len() > MAX_PROVIDER_NAMES {
                return Err(StoreError::Query { detail: format!("a provider holds at most {MAX_PROVIDER_NAMES} {field}") });
            }
            for v in list {
                check_text(field, v, 1, 64)?;
            }
        }
        if let Some(v) = &new.license_id {
            check_text("license id", v, 0, 256)?;
        }
        check_text("limitations", &new.limitations, 0, 1024)?;
        one_of("status", &new.status, &RUNTIME_PROVIDER_STATUSES)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!(
            "INSERT INTO ai.runtime_provider (provider_id, display_name, kind, crate_name, binary_path, process_command, version, manifest_sha256, \
             tasks, formats, devices, license_id, limitations, status, enabled) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15) \
             ON CONFLICT (provider_id) DO UPDATE SET display_name = EXCLUDED.display_name, kind = EXCLUDED.kind, crate_name = EXCLUDED.crate_name, \
             binary_path = EXCLUDED.binary_path, process_command = EXCLUDED.process_command, version = EXCLUDED.version, manifest_sha256 = EXCLUDED.manifest_sha256, \
             tasks = EXCLUDED.tasks, formats = EXCLUDED.formats, devices = EXCLUDED.devices, license_id = EXCLUDED.license_id, \
             limitations = EXCLUDED.limitations, status = EXCLUDED.status, enabled = EXCLUDED.enabled, updated_at = now() RETURNING {RUNTIME_PROVIDER_COLS}"
        );
        let row = client
            .query_one(
                &sql,
                &[
                    &new.provider_id,
                    &new.display_name,
                    &new.kind,
                    &new.crate_name,
                    &new.binary,
                    &new.process_command,
                    &new.version,
                    &new.manifest_sha256,
                    &new.tasks,
                    &new.formats,
                    &new.devices,
                    &new.license_id,
                    &new.limitations,
                    &new.status,
                    &new.enabled,
                ],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        runtime_provider_from(&row)
    }

    /// The runtime provider with this id; `None`: not stored.
    pub async fn runtime_provider(&self, provider_id: &str) -> Result<Option<RuntimeProvider>, StoreError> {
        check_provider_id(provider_id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt(&format!("SELECT {RUNTIME_PROVIDER_COLS} FROM ai.runtime_provider WHERE provider_id = $1"), &[&provider_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        row.as_ref().map(runtime_provider_from).transpose()
    }

    /// Every stored runtime provider, by provider id (at most 1000).
    pub async fn runtime_providers(&self) -> Result<Vec<RuntimeProvider>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(&format!("SELECT {RUNTIME_PROVIDER_COLS} FROM ai.runtime_provider ORDER BY provider_id LIMIT $1"), &[&MAX_ROWS])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(runtime_provider_from).collect()
    }

    /// Set the status and the enabled flag of a stored provider. `false`: unknown provider id.
    pub async fn set_runtime_provider_state(&self, provider_id: &str, status: &str, enabled: bool) -> Result<bool, StoreError> {
        check_provider_id(provider_id)?;
        one_of("status", status, &RUNTIME_PROVIDER_STATUSES)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute("UPDATE ai.runtime_provider SET status = $2, enabled = $3, updated_at = now() WHERE provider_id = $1", &[&provider_id, &status, &enabled])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }
}

mod plan;
mod provider_use;
pub use provider_use::{MAX_USAGE_ROWS, NewUsage, UsageOutcome, UsageTotal};

#[cfg(test)]
mod tests;

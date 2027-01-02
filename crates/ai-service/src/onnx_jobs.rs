//! ONNX jobs from end to end (CFA4-MODEL-RUNTIME-MANAGER-001 MR-25.4): compatibility check,
//! planner, decision record, job runner, ONNX worker, execution report; with cancel. How a started
//! job ended is recorded next to its decision (`CFA4-DONOR-UPSTASH-WORKFLOW-001` 8.2).
//!
//! One job runs at a time, and only with a reservation from the resource scheduler
//! (`CFA4-AMPERITE-INTEGRATION-001` SZ3b). Nothing falls back silently: the device that was asked
//! for runs, or the start or the job ends with an explicit error.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cfa4_ai_jobs::{FailureKind, JobClass, JobProfile};
use cfa4_ai_runner::{Finished, JobRun, Runner, failure_name};
use cfa4_ai_runtime_api::*;
use cfa4_ai_store::{AiStore, Confidence, DecisionContext, DecisionOutcome, NewAiJob, OutcomeStatus};
use cfa4_ai_workers::{Timeouts, WorkerCommand};
use cfa4_runtime_supervisor::AiHardwareFloor;
use cfa4_store::StoreConfig;
use cfa4_tasks::compatibility::DefaultExecutionPlanner;
use cfa4_tasks::gpumem::PciAddress;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{OnceCell, Semaphore};

use crate::admission::{Admission, Sampler};
use crate::engine_files;

/// Where the `cfa4-onnx-worker` package puts the worker.
pub const ONNX_WORKER: &str = "/usr/lib/cfa4/ai/cfa4-ai-onnx-worker";
/// The capability name the jobs are recorded under.
pub const CAPABILITY: &str = "onnx.inference";
/// Most jobs kept; the oldest finished one makes room, else a new job is refused.
const MAX_JOBS: usize = 16;
/// How long one job may run.
const DEADLINE: Duration = Duration::from_secs(600);
const ORT_PIN: &str = include_str!("../../../packaging/onnxruntime-version.env");

/// The device a job asks for. There is no automatic choice and no fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnnxDevice {
    Cpu,
    Cuda,
    /// NVIDIA TensorRT through ONNX Runtime; the libraries are the user's own installation.
    Tensorrt,
}

impl OnnxDevice {
    fn gpu(self) -> bool {
        matches!(self, Self::Cuda | Self::Tensorrt)
    }

    /// The worker's `provider` field; `None` is the built-in tract CPU path.
    fn provider(self) -> Option<&'static str> {
        match self {
            Self::Cpu => None,
            Self::Cuda => Some("cuda"),
            Self::Tensorrt => Some("tensorrt"),
        }
    }

    fn backend_name(self) -> &'static str {
        match self {
            Self::Cpu => "tract",
            Self::Cuda => "onnxruntime",
            Self::Tensorrt => "onnxruntime-tensorrt",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnnxStart {
    pub job_id: JobId,
    pub model_id: ModelId,
    pub shape: Vec<usize>,
    /// The values in the request; exactly one of `data` and `data_file` is given.
    #[serde(default)]
    pub data: Option<Vec<f32>>,
    /// A tensor too large for the request body, as a file the worker reads and checks.
    #[serde(default)]
    pub data_file: Option<DataFile>,
    /// An existing directory the output is written to as a file; without it the output is in the status.
    #[serde(default)]
    pub output_dir: Option<String>,
    pub device: OnnxDevice,
    /// The user chose to run a path that has no validation evidence.
    #[serde(default)]
    pub allow_experimental: bool,
    /// The user allowed compute on a GPU that drives a display.
    #[serde(default)]
    pub allow_display_gpu: bool,
}

/// A file of little-endian `f32` values without a header, and its SHA-256 in lowercase hex.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataFile {
    pub path: String,
    pub sha256: String,
}

/// What `status` answers.
#[derive(Debug, Clone, Serialize)]
pub struct OnnxStatus {
    pub job_id: JobId,
    /// `pending` (waiting for its turn), `running`, `succeeded`, `failed` or `cancelled`.
    pub phase: &'static str,
    pub plan_id: String,
    pub decision_id: String,
    pub report: Option<ExecutionReport>,
    pub output: Option<Value>,
    pub error: Option<String>,
}

struct Entry {
    status: OnnxStatus,
    cancel: Arc<AtomicBool>,
}

impl Entry {
    fn finished(&self) -> bool {
        !matches!(self.status.phase, "pending" | "running")
    }
}

/// The ONNX jobs of one service process.
pub struct OnnxJobs {
    database: Option<StoreConfig>,
    ai: OnceCell<AiStore>,
    worker: PathBuf,
    /// The only environment the worker gets (the ONNX Runtime library and its hash).
    worker_env: Vec<(String, String)>,
    /// GPU jobs run only on these cards; without a list there are none (CFA4-VRAMSHARE-001 26.4).
    allowed_gpus: Vec<PciAddress>,
    entries: Arc<Mutex<VecDeque<Entry>>>,
    one_at_a_time: Arc<Semaphore>,
    admission: Admission,
    counter: AtomicU64,
    /// A floor of the caller's own; `None` reads [`AiHardwareFloor::current`] at every start.
    floor: Option<AiHardwareFloor>,
    /// Where TensorRT engines are kept and which TensorRT builds them (MR-29 c).
    engines: Option<EngineCache>,
}

#[derive(Clone)]
struct EngineCache {
    root: PathBuf,
    tensorrt_version: Option<String>,
}

impl Default for OnnxJobs {
    /// No database: every start is refused with an explicit error.
    fn default() -> Self {
        Self::new(None, PathBuf::from(ONNX_WORKER), Vec::new())
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn lock(entries: &Mutex<VecDeque<Entry>>) -> MutexGuard<'_, VecDeque<Entry>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}

fn update(entries: &Mutex<VecDeque<Entry>>, job: &str, change: impl FnOnce(&mut OnnxStatus)) {
    if let Some(entry) = lock(entries).iter_mut().find(|e| e.status.job_id == job) {
        change(&mut entry.status);
    }
}

pub(crate) fn database_error(e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::StartupFailed(format!("the CFA4 database is not available: {e}"))
}

/// The built-in execution path for a device.
fn technology(device: OnnxDevice) -> Result<TechnologyDescriptor, RuntimeError> {
    let (id, name, version, backend, license) = match device {
        OnnxDevice::Cpu => ("tract-onnx", "tract (CPU)", env!("CARGO_PKG_VERSION"), BackendKind::Cpu, "MIT OR Apache-2.0"),
        OnnxDevice::Cuda | OnnxDevice::Tensorrt => {
            let version = ORT_PIN
                .lines()
                .find_map(|l| l.strip_prefix("CFA4_ONNXRUNTIME_VERSION="))
                .ok_or_else(|| RuntimeError::Internal("no pinned ONNX Runtime version".into()))?;
            let (id, name) = match device {
                OnnxDevice::Tensorrt => ("onnxruntime-tensorrt", "ONNX Runtime (TensorRT)"),
                _ => ("onnxruntime-cuda", "ONNX Runtime (CUDA)"),
            };
            (id, name, version.trim(), BackendKind::Cuda, "MIT")
        }
    };
    Ok(TechnologyDescriptor {
        id: id.into(),
        name: name.into(),
        version: version.into(),
        build_id: None,
        backend,
        role: ComponentRole::Engine,
        supported_architectures: Vec::new(),
        supported_model_formats: vec!["onnx".into()],
        supported_quantizations: Vec::new(),
        supported_tasks: vec![CAPABILITY.into()],
        supported_features: vec!["cancel".into()],
        supported_precisions: vec!["fp32".into()],
        min_driver_version: None,
        min_runtime_version: None,
        supported_driver_access_modes: Vec::new(),
        license: Some(license.into()),
        blocker: None,
        known_limitations: Vec::new(),
        validation_evidence: Vec::new(),
    })
}

/// One forward pass: the weights are the file; there is no KV cache, expert cache or context.
fn onnx_vram(model_bytes: u64) -> VramBreakdown {
    VramBreakdown {
        weights_bytes: Some(model_bytes),
        kv_cache_bytes: Some(0),
        expert_cache_bytes: Some(0),
        context_bytes: Some(0),
        scratch_bytes: None,
        driver_bytes: None,
    }
}

/// The machine meets the floor if its RAM does and one GPU the job may use has enough VRAM.
/// A GPU may be used if it is known to drive no display, or the user allowed the display GPU.
/// Unknown values do not meet the floor.
fn check_floor(floor: AiHardwareFloor, profiles: &[DeviceProfile], allow_display_gpu: bool) -> Result<(), RuntimeError> {
    let ram = profiles.iter().filter_map(|d| d.memory.total_ram_bytes).max();
    let usable = |d: &&DeviceProfile| allow_display_gpu || (d.topology.display_attached_known && !d.topology.display_attached);
    let vram = profiles.iter().filter(|d| d.kind == DeviceKind::Gpu).filter(usable).filter_map(|d| d.memory.dedicated_vram_total_bytes).max();
    let Some(ram) = ram else {
        return Err(RuntimeError::ResourceRejected("AI hardware floor: RAM is not measurable".into()));
    };
    floor.check(ram, vram).map_err(|e| {
        let hint = if allow_display_gpu { "" } else { " (a GPU that drives a display counts only with allow_display_gpu)" };
        RuntimeError::ResourceRejected(format!("{e}{hint}"))
    })
}

fn can_run(device: &DeviceProfile, wanted: OnnxDevice) -> bool {
    match wanted {
        OnnxDevice::Cpu => device.kind == DeviceKind::Cpu,
        OnnxDevice::Cuda | OnnxDevice::Tensorrt => device.kind == DeviceKind::Gpu && device.supported_backends.contains(&BackendKind::Cuda),
    }
}

/// What the planner could see of the chosen device; an unknown value is left out.
fn snapshot(device: &DeviceProfile) -> BTreeMap<String, String> {
    let mut seen = BTreeMap::from([("device".to_owned(), device.id.to_string())]);
    let memory = &device.memory;
    for (key, value) in [("vram_available_bytes", memory.dedicated_vram_available_bytes), ("ram_available_bytes", memory.available_ram_bytes)] {
        if let Some(bytes) = value {
            seen.insert(key.to_owned(), bytes.to_string());
        }
    }
    seen
}

/// The failure of a finished job, as the runtime error whose code the report carries.
fn runtime_error(kind: FailureKind) -> RuntimeError {
    let text = failure_name(kind).to_owned();
    match kind {
        FailureKind::OutOfMemory => RuntimeError::ResourceRejected(text),
        FailureKind::Timeout => RuntimeError::Timeout,
        FailureKind::ModelIntegrity => RuntimeError::ModelIntegrity(text),
        FailureKind::LicenseMissing => RuntimeError::LicenseRequired(text),
        FailureKind::SecurityRejected => RuntimeError::SecurityRejected(text),
        FailureKind::InvalidRequest => {
            RuntimeError::InvalidRequest("the worker refused the request: check the input shape, the model and that the execution provider is available".into())
        }
        FailureKind::DatabaseUnavailable => RuntimeError::RuntimeUnavailable,
        _ => RuntimeError::EngineCrashed(text),
    }
}

impl OnnxJobs {
    #[must_use]
    pub fn new(database: Option<StoreConfig>, worker: PathBuf, worker_env: Vec<(String, String)>) -> Self {
        Self {
            database,
            ai: OnceCell::new(),
            worker,
            worker_env,
            allowed_gpus: Vec::new(),
            entries: Arc::default(),
            one_at_a_time: Arc::new(Semaphore::new(1)),
            admission: Admission::new(Arc::new(cfa4_tasks::resources::sample)),
            counter: AtomicU64::new(0),
            floor: None,
            engines: None,
        }
    }

    /// The cards the editor reserved for this service.
    #[must_use]
    pub fn with_allowed_gpus(mut self, gpus: Vec<PciAddress>) -> Self {
        self.allowed_gpus = gpus;
        self
    }

    /// Turns the TensorRT engine cache on. Without a known TensorRT version nothing is cached.
    #[must_use]
    pub fn with_engine_cache(mut self, root: PathBuf, tensorrt_version: Option<String>) -> Self {
        self.engines = Some(EngineCache { root, tensorrt_version });
        self
    }

    /// Replaces the source of resource samples (tests give a machine of their own).
    #[must_use]
    pub fn with_sampler(mut self, sampler: Sampler) -> Self {
        self.admission = Admission::new(sampler);
        self
    }

    /// Replaces the AI hardware floor (tests give their own thresholds).
    #[must_use]
    pub fn with_floor(mut self, floor: AiHardwareFloor) -> Self {
        self.floor = Some(floor);
        self
    }

    /// MR-28: below the floor there is no AI path, not even on the processor.
    fn check_floor(&self, profiles: &[DeviceProfile], allow_display_gpu: bool) -> Result<(), RuntimeError> {
        let floor = match self.floor {
            Some(floor) => floor,
            None => AiHardwareFloor::current().map_err(|e| RuntimeError::ResourceRejected(e.to_string()))?,
        };
        check_floor(floor, profiles, allow_display_gpu)
    }

    /// Reservations held now.
    pub async fn active_reservations(&self) -> usize {
        self.admission.active().await
    }

    /// The one turn of the service's jobs: a reconstruction waits in the same queue.
    #[must_use]
    pub fn turn(&self) -> Arc<Semaphore> {
        self.one_at_a_time.clone()
    }

    pub(crate) async fn store(&self) -> Result<&AiStore, RuntimeError> {
        let config = self.database.as_ref().ok_or_else(|| database_error("no db.toml was found"))?;
        self.ai.get_or_try_init(|| async { crate::database::open(config).await.map_err(database_error) }).await
    }

    fn uuid(&self) -> String {
        cfa4_ctx::uuid_v7(now_ms(), self.counter.fetch_add(1, Ordering::Relaxed), u64::from(std::process::id()))
    }

    /// Checks, plans and records the job, then starts it in the background.
    ///
    /// # Errors
    /// Every case that cannot run is an explicit error; nothing is started then.
    pub async fn start(&self, request: OnnxStart, registry: &dyn ModelRegistry, hardware: &dyn HardwareProvider) -> Result<OnnxStatus, RuntimeError> {
        if request.job_id.is_empty() || request.job_id.len() > 128 {
            return Err(RuntimeError::InvalidRequest("job_id must have 1 to 128 characters".into()));
        }
        if lock(&self.entries).iter().any(|e| e.status.job_id == request.job_id) {
            return Err(RuntimeError::InvalidRequest(format!("job id already used: {}", request.job_id)));
        }
        if request.data.is_some() == request.data_file.is_some() {
            return Err(RuntimeError::InvalidRequest("give either data or data_file".into()));
        }
        let model = registry.inspect(&request.model_id).await?;
        if !model.manifest.format.eq_ignore_ascii_case("onnx") {
            return Err(RuntimeError::ModelIncompatible("not an ONNX model".into()));
        }
        match model.state {
            ModelState::Ready => {}
            ModelState::LicensePending => return Err(RuntimeError::LicenseRequired(request.model_id.clone())),
            ModelState::MissingFiles | ModelState::HashMismatch => {
                return Err(RuntimeError::ModelIntegrity(format!("the model file is missing or changed: {}", request.model_id)));
            }
            other => return Err(RuntimeError::ModelIncompatible(format!("the model is not ready: {other:?}"))),
        }
        let sha256 = model.manifest.sha256.clone().ok_or_else(|| RuntimeError::ModelIntegrity("the model has no SHA-256".into()))?;
        if request.device.gpu() && !self.worker_env.iter().any(|(k, _)| k == "ORT_DYLIB_PATH") {
            return Err(RuntimeError::StartupFailed(
                "missing dependency: the ONNX Runtime library is not configured (ORT_DYLIB_PATH); see docs/development/linux.md".into(),
            ));
        }
        if !self.worker.is_file() {
            return Err(RuntimeError::StartupFailed(format!("missing dependency: the ONNX worker is not installed ({})", self.worker.display())));
        }

        let probe = hardware.probe().await.map_err(RuntimeError::from)?;
        let profiles = probe.devices;
        let devices: Vec<DeviceProfile> =
            profiles.iter().filter(|d| can_run(d, request.device) && (!request.device.gpu() || crate::gpus::listed(d, &self.allowed_gpus))).cloned().collect();
        if devices.is_empty() {
            return Err(RuntimeError::DeviceUnavailable(match request.device {
                OnnxDevice::Cpu => "no CPU was found".into(),
                OnnxDevice::Cuda | OnnxDevice::Tensorrt => "no CUDA GPU that the editor allowed was found".into(),
            }));
        }
        self.check_floor(&profiles, request.allow_display_gpu)?;

        let ai = self.store().await?;
        let mut candidate = technology(request.device)?;
        candidate.validation_evidence = ai.validation_evidence(&candidate.id, &candidate.version).await.map_err(database_error)?;
        let requirements = TaskRequirements {
            task: InferenceTask::Custom { capability: CAPABILITY.into() },
            job_type: None,
            requires_gpu: request.device.gpu(),
            min_vram_bytes: request.device.gpu().then_some(model.manifest.file_size_bytes),
            vram_breakdown: request.device.gpu().then(|| onnx_vram(model.manifest.file_size_bytes)),
            min_ram_bytes: Some(model.manifest.file_size_bytes),
            min_shared_memory_bytes: None,
            model_format: Some("onnx".into()),
            model_id: Some(request.model_id.clone()),
            model_quantization: None,
            required_precision: None,
            needs_streaming: false,
            needs_cancel: true,
            user_device_selection: UserDeviceSelection::Auto,
            role_assignments: Vec::new(),
            required_validation_level: None,
            allow_display_gpu_compute: request.allow_display_gpu,
            priority: 0,
            optimization_profile: Default::default(),
        };
        // Only rules a person approved are in this set; their version is an input of the decision.
        let rules = ai.approved_gpu_rules().await.map_err(database_error)?;
        let (mut plan, record) = DefaultExecutionPlanner
            .plan_with_decision_ruled(&requirements, std::slice::from_ref(&candidate), &devices, &[], &rules, self.uuid(), now_ms())
            .await?;
        let experimental = plan.requires_user_approval;
        if experimental && !request.allow_experimental {
            return Err(RuntimeError::ResourceRejected(format!(
                "{} is not validated on this device; it runs only when the user chooses it (allow_experimental)",
                candidate.name
            )));
        }
        let chosen = plan.selected_devices.first().cloned().ok_or_else(|| RuntimeError::Internal("the plan names no device".into()))?;
        let mut env = self.worker_env.clone();
        if request.device.gpu() {
            // The worker uses the first CUDA device it sees: show it only the planned one.
            match devices.iter().find(|d| d.id == chosen).and_then(|d| d.uuid.clone()) {
                Some(uuid) => env.push(("CUDA_VISIBLE_DEVICES".into(), uuid)),
                None if devices.len() == 1 => {}
                None => return Err(RuntimeError::DeviceUnavailable(format!("the planned GPU {chosen} cannot be selected: it has no UUID"))),
            }
        }

        // A recorded plan is never rewritten: a changed one becomes the next version.
        if let Some(previous) = ai.latest_execution_plan(&plan.plan_id).await.map_err(database_error)? {
            plan.plan_version = previous.plan_version;
            if previous != plan {
                plan.plan_version = previous.plan_version.saturating_add(1);
            }
        }
        // Unique in the database too: the ids of an earlier service run stay recorded.
        let task_id = self.uuid();
        let context = DecisionContext {
            agent_id: "user".into(),
            task_id: task_id.clone(),
            run_id: None,
            step_id: None,
            policy_version: format!("gpu-rules-{}", rules.version),
            confidence: if experimental { Confidence::Low } else { Confidence::Medium },
            model_hash: Some(sha256.clone()),
            snapshot: devices
                .iter()
                .find(|d| d.id == chosen)
                .map(snapshot)
                .ok_or_else(|| RuntimeError::Internal("the planned device is not among the probed ones".into()))?,
        };
        let record = ai.record_decision(&plan, record, &context).await.map_err(database_error)?;
        // The registry is Ready only after the user's own acceptance; the runner reads it here.
        ai.accept_license(&self.uuid(), &request.model_id, &sha256, "", "").await.map_err(database_error)?;

        let status = OnnxStatus {
            job_id: request.job_id.clone(),
            phase: "pending",
            plan_id: plan.plan_id.clone(),
            decision_id: record.decision_id.clone(),
            report: None,
            output: None,
            error: None,
        };
        ai.put_job(&NewAiJob {
            id: self.uuid(),
            task_id: task_id.clone(),
            capability: CAPABILITY.into(),
            implementation: request.model_id.clone(),
            route_decision: json!({"planId": plan.plan_id, "planVersion": plan.plan_version, "decisionId": record.decision_id}),
        })
        .await
        .map_err(database_error)?;

        let mut input_hash = Sha256::new();
        for dimension in &request.shape {
            input_hash.update(u64::try_from(*dimension).unwrap_or(u64::MAX).to_le_bytes());
        }
        for value in request.data.iter().flatten() {
            input_hash.update(value.to_le_bytes());
        }
        let mut input = json!({"modelPath": model.manifest.local_path, "modelId": request.model_id, "shape": &request.shape});
        if let Some(data) = request.data {
            input["data"] = json!(data);
        }
        if let Some(file) = request.data_file {
            // The worker checks this hash against the bytes it uses.
            input_hash.update(file.sha256.as_bytes());
            input["dataFile"] = json!(file);
        }
        if let Some(dir) = request.output_dir {
            input["outputDir"] = json!(dir);
        }
        if let Some(provider) = request.device.provider() {
            input["provider"] = json!(provider);
        }
        // TensorRT only (MR-29 c): what decides the built engine, or why it is not cached.
        let engine = (request.device == OnnxDevice::Tensorrt)
            .then(|| self.engine_target(&request.model_id, &sha256, &candidate.version, &request.shape, devices.iter().find(|d| d.id == chosen)));
        let cancel = Arc::new(AtomicBool::new(false));
        let estimated_vram_bytes = request.device.gpu().then_some(model.manifest.file_size_bytes);
        let job = JobRun {
            task_id: task_id.clone(),
            profile: JobProfile {
                capability: CAPABILITY.into(),
                implementation: request.model_id.clone(),
                class: JobClass::Final,
                seed: 0,
                params: json!({"device": chosen}),
                model_sha256: sha256.clone(),
                input_sha256: hex(&input_hash.finalize()),
                ram_bytes: model.manifest.file_size_bytes,
                cpu_milli: 1000,
                vram_bytes: estimated_vram_bytes,
                vendor: None,
            },
            project_ref: String::new(),
            worker: WorkerCommand { program: self.worker.clone(), args: Vec::new(), env },
            timeouts: Timeouts::default(),
            deadline: DEADLINE,
            input,
            cancel: cancel.clone(),
        };

        let mut report = ExecutionReport::new(request.device.backend_name(), request.model_id.clone());
        report.backend_version = Some(candidate.version.clone());
        report.model_sha256 = Some(sha256);
        report.device_requested = Some(match request.device {
            OnnxDevice::Cpu => DevicePreference::CpuOnly,
            OnnxDevice::Cuda | OnnxDevice::Tensorrt => DevicePreference::Backend(BackendKind::Cuda),
        });
        report.compatibility = Some(if experimental { CompatibilityResult::Experimental } else { CompatibilityResult::Validated });

        self.remember(Entry { status: status.clone(), cancel: cancel.clone() })?;
        let run = Run {
            admission: self.admission.clone(),
            plan,
            profiles,
            allow_display_gpu: request.allow_display_gpu,
            ai: ai.clone(),
            entries: self.entries.clone(),
            job_id: request.job_id,
            task_id,
            decision_id: record.decision_id,
            estimated_vram_bytes,
            device: chosen,
            report,
            engine,
        };
        tokio::spawn(run.watch(job, self.one_at_a_time.clone()));
        Ok(status)
    }

    fn engine_target(
        &self,
        model_id: &str,
        model_sha256: &str,
        runtime_version: &str,
        shape: &[usize],
        device: Option<&DeviceProfile>,
    ) -> Result<(PathBuf, engine_files::Target), &'static str> {
        let cache = self.engines.as_ref().ok_or("no cache directory is configured")?;
        let tensorrt = cache.tensorrt_version.clone().ok_or("the installed TensorRT version cannot be told")?;
        let device = device.ok_or("the planned GPU is unknown")?;
        let driver = device.driver_version.clone().ok_or("the driver version is unknown")?;
        let target = engine_files::Target {
            model_id: model_id.to_owned(),
            model_sha256: model_sha256.to_owned(),
            runtime_version: runtime_version.to_owned(),
            compiler_version: tensorrt,
            driver_version: driver,
            device_arch: device.model.chars().take(128).collect(),
            shape: shape.to_vec(),
        };
        Ok((cache.root.clone(), target))
    }

    fn remember(&self, entry: Entry) -> Result<(), RuntimeError> {
        let mut entries = lock(&self.entries);
        if entries.iter().any(|e| e.status.job_id == entry.status.job_id) {
            return Err(RuntimeError::InvalidRequest(format!("job id already used: {}", entry.status.job_id)));
        }
        if entries.len() >= MAX_JOBS {
            let Some(oldest) = entries.iter().position(Entry::finished) else {
                return Err(RuntimeError::ResourceRejected("too many ONNX jobs are waiting".into()));
            };
            entries.remove(oldest);
        }
        entries.push_back(entry);
        Ok(())
    }

    /// # Errors
    /// When the job id is unknown.
    pub fn status(&self, job_id: &str) -> Result<OnnxStatus, RuntimeError> {
        lock(&self.entries)
            .iter()
            .find(|e| e.status.job_id == job_id)
            .map(|e| e.status.clone())
            .ok_or_else(|| RuntimeError::InvalidRequest(format!("unknown job id: {job_id}")))
    }

    /// Asks a job to stop; a finished job stays as it is.
    ///
    /// # Errors
    /// When the job id is unknown.
    pub fn cancel(&self, job_id: &str) -> Result<(), RuntimeError> {
        lock(&self.entries)
            .iter()
            .find(|e| e.status.job_id == job_id)
            .map(|e| e.cancel.store(true, Ordering::SeqCst))
            .ok_or_else(|| RuntimeError::InvalidRequest(format!("unknown job id: {job_id}")))
    }
}

/// The background half of one job.
struct Run {
    admission: Admission,
    plan: ExecutionPlan,
    profiles: Vec<DeviceProfile>,
    allow_display_gpu: bool,
    ai: AiStore,
    entries: Arc<Mutex<VecDeque<Entry>>>,
    job_id: JobId,
    task_id: String,
    decision_id: String,
    estimated_vram_bytes: Option<u64>,
    device: DeviceId,
    report: ExecutionReport,
    engine: Option<Result<(PathBuf, engine_files::Target), &'static str>>,
}

impl Run {
    async fn watch(self, mut job: JobRun, one_at_a_time: Arc<Semaphore>) {
        let _turn = one_at_a_time.acquire_owned().await;
        let Run { admission, plan, profiles, allow_display_gpu, ai, entries, job_id, task_id, decision_id, estimated_vram_bytes, device, mut report, engine } =
            self;
        // What happened with the engine cache; it goes into the report.
        let mut notes = Vec::new();
        let mut cached = None;
        // Why the job got no reservation; the worker is not started then.
        let mut refused = None;
        let ended: Result<Finished, String> = if job.cancel.load(Ordering::SeqCst) {
            ai.advance_phase(&task_id, "pending", "cancelled", None).await.map(|_| Finished::Cancelled).map_err(|e| e.to_string())
        } else {
            match admission.reserve(&plan, &profiles, allow_display_gpu).await {
                Err(e) => {
                    refused = Some(e);
                    // The fixed list of job failures has no own kind for "no room".
                    ai.advance_phase(&task_id, "pending", "failed", Some(failure_name(FailureKind::OutOfMemory)))
                        .await
                        .map(|_| Finished::Failed(FailureKind::OutOfMemory))
                        .map_err(|e| e.to_string())
                }
                Ok(lease) => {
                    update(&entries, &job_id, |s| s.phase = "running");
                    // Looked up in the job's own turn, so that an earlier job's engine is found.
                    match engine {
                        Some(Ok((root, target))) => match engine_files::open(&ai, &root, target, &mut notes).await {
                            Ok(used) => {
                                job.input["engineCacheDir"] = json!(used.dir);
                                cached = Some(used);
                            }
                            Err(why) => notes.push(format!("engine cache: off ({why})")),
                        },
                        Some(Err(why)) => notes.push(format!("engine cache: off ({why})")),
                        None => {}
                    }
                    let runner = Runner::new(ai.clone());
                    // A panic of the run is caught by its task and reported like any other failure.
                    let ran = match tokio::spawn(async move { runner.run(job).await }).await {
                        Ok(result) => result.map_err(|e| format!("{e:?}")),
                        Err(e) => Err(e.to_string()),
                    };
                    // Given back before anyone can see the job finished.
                    lease.release().await;
                    ran
                }
            }
        };
        let (phase, output, error) = match ended {
            Ok(Finished::Succeeded(mut output)) => match output.as_object_mut().and_then(|o| o.remove("report")) {
                Some(value) => match serde_json::from_value::<ExecutionReport>(value) {
                    Ok(worker) => {
                        report.compile_ms = worker.compile_ms;
                        report.inference_ms = worker.inference_ms;
                        report.peak_ram_bytes = worker.peak_ram_bytes;
                        report.peak_vram_bytes = worker.peak_vram_bytes;
                        report.precision = worker.precision;
                        report.diagnostics = worker.diagnostics;
                        report.device_used = Some(device);
                        ("succeeded", Some(output), None)
                    }
                    Err(e) => ("failed", None, Some(RuntimeError::EngineCrashed(format!("unreadable worker report: {e}")))),
                },
                None => ("failed", None, Some(RuntimeError::EngineCrashed("the worker sent no report".into()))),
            },
            Ok(Finished::Cancelled) => ("cancelled", None, Some(RuntimeError::Cancelled)),
            Ok(Finished::Failed(kind)) => ("failed", None, Some(refused.unwrap_or_else(|| runtime_error(kind)))),
            Ok(Finished::AlreadyClaimed { phase }) => ("failed", None, Some(RuntimeError::Internal(format!("the job was already claimed ({phase})")))),
            Err(e) => ("failed", None, Some(RuntimeError::Internal(e))),
        };
        if let Some(used) = cached {
            used.finish(&ai, phase == "succeeded", report.compile_ms, &mut notes).await;
        }
        report.diagnostics.extend(notes);
        report.error_code = error.as_ref().map(|e| e.code().to_owned());
        // Written before the status changes: whoever sees the job finished can read its outcome.
        let mut outcome = DecisionOutcome::from_report(decision_id, 1, &report);
        outcome.estimated_vram_bytes = estimated_vram_bytes;
        if phase == "cancelled" {
            outcome.status = OutcomeStatus::Cancelled;
            outcome.failure_class = None;
        }
        if let Err(e) = ai.put_decision_outcome(&outcome).await {
            // The job keeps its result; the next service start fills the gap from `ai.job`.
            eprintln!("cfa4-ai-service: the outcome of decision {} was not recorded: {e}", outcome.decision_id);
        }
        update(&entries, &job_id, |s| {
            s.phase = phase;
            s.output = output;
            s.error = error.map(|e| e.to_string());
            s.report = Some(report);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_onnx_breakdown_knows_the_weights_and_leaves_the_rest_unknown() {
        let items = onnx_vram(7);
        assert_eq!((items.weights_bytes, items.kv_cache_bytes, items.expert_cache_bytes, items.context_bytes), (Some(7), Some(0), Some(0), Some(0)));
        assert_eq!((items.scratch_bytes, items.driver_bytes), (None, None));
        assert_eq!(items.known_total(), Some(7));
    }
}

#[cfg(test)]
mod floor_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const GIB: u64 = 1 << 30;

    fn machine(ram: Option<u64>, vram: Option<u64>, display: Option<bool>) -> Vec<DeviceProfile> {
        let mut cpu = DeviceProfile::empty("cpu:0".into(), DeviceKind::Cpu, Vendor::Unknown, "cpu".into());
        cpu.memory.total_ram_bytes = ram;
        let mut gpu = DeviceProfile::empty("gpu:0".into(), DeviceKind::Gpu, Vendor::Unknown, "gpu".into());
        gpu.memory.dedicated_vram_total_bytes = vram;
        gpu.topology.display_attached = display.unwrap_or(false);
        gpu.topology.display_attached_known = display.is_some();
        vec![cpu, gpu]
    }

    #[test]
    fn the_floor_needs_ram_and_a_usable_gpu() {
        let floor = AiHardwareFloor::default();
        let (ram, vram) = (Some(15 * GIB), Some(12 * GIB));
        assert!(check_floor(floor, &machine(ram, vram, Some(false)), false).is_ok());
        assert!(check_floor(floor, &machine(ram, vram, Some(true)), true).is_ok());
        assert!(check_floor(floor, &machine(ram, vram, None), true).is_ok());
        for (profiles, allow) in [
            (machine(Some(15 * GIB - 1), vram, Some(false)), true),
            (machine(None, vram, Some(false)), true),
            (machine(ram, Some(12 * GIB - 1), Some(false)), true),
            (machine(ram, None, Some(false)), true),
            (machine(ram, vram, Some(true)), false),
            (machine(ram, vram, None), false),
            (machine(ram, vram, Some(false))[..1].to_vec(), true),
        ] {
            assert!(matches!(check_floor(floor, &profiles, allow), Err(RuntimeError::ResourceRejected(_))), "{profiles:?} {allow}");
        }
    }
}

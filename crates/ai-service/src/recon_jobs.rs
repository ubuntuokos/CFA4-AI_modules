//! 3D reconstruction jobs (CFA4-AI-JOBS-001 chapter 17, WP9a): the job runner starts the
//! `cfa4-recon-worker`, which starts the engine the user installed. The service does not read or
//! extend the worker's `params` and `input`; the worker refuses what it does not know.
//!
//! One job of the service runs at a time: a reconstruction waits in the queue of the ONNX jobs.
//! While a job is this process's own, it holds a lock file named after its task. A lock file that
//! nobody holds belongs to a service that is gone, and [`ReconJobs::recover`] closes its job.

use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cfa4_ai_jobs::{FailureKind, JobClass, JobProfile};
use cfa4_ai_runner::{Finished, JobRun, RunWatch, Runner, failure_name};
use cfa4_ai_runtime_api::{JobId, RuntimeError};
use cfa4_ai_store::{AiStore, NewAiJob, PhaseResult};
use cfa4_ai_workers::{Timeouts, WorkerCommand};
use cfa4_recon::adapter::{ENGINES, EngineSpec};
use cfa4_store::StoreConfig;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{OnceCell, Semaphore};

/// Where the `cfa4-recon-worker` package puts the worker.
pub const RECON_WORKER: &str = "/usr/lib/cfa4/ai/cfa4-recon-worker";
/// The capability name the jobs are recorded under.
pub const CAPABILITY: &str = "spatial.reconstruct.splat";
/// Most jobs kept; the oldest finished one makes room, else a new job is refused.
const MAX_JOBS: usize = 16;
/// How long one job may run: a training takes hours.
const DEADLINE: Duration = Duration::from_secs(12 * 60 * 60);
/// How often a waiting job looks whether it was cancelled.
const LOOK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconStart {
    pub job_id: JobId,
    /// The worker's `params`.
    pub params: Value,
    /// The worker's `input`.
    pub input: Value,
    #[serde(default)]
    pub seed: u64,
}

/// What `status` answers.
#[derive(Debug, Clone, Serialize)]
pub struct ReconStatus {
    pub job_id: JobId,
    /// `pending` (waiting for its turn), `running`, `succeeded`, `failed` or `cancelled`.
    pub phase: &'static str,
    /// Thousandths done.
    pub permille: u32,
    pub output: Option<Value>,
    pub error: Option<String>,
}

/// What the worker says while it runs.
#[derive(Default)]
struct Watch {
    permille: AtomicU32,
    failure: Mutex<Option<String>>,
}

impl RunWatch for Watch {
    fn progress(&self, permille: u32) {
        self.permille.fetch_max(permille.min(1000), Ordering::SeqCst);
    }

    fn failed(&self, detail: &str) {
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(detail.to_owned());
    }
}

struct Entry {
    status: ReconStatus,
    cancel: Arc<AtomicBool>,
    watch: Arc<Watch>,
}

impl Entry {
    fn finished(&self) -> bool {
        !matches!(self.status.phase, "pending" | "running")
    }

    fn status(&self) -> ReconStatus {
        let mut status = self.status.clone();
        status.permille = self.watch.permille.load(Ordering::SeqCst);
        status
    }
}

/// The reconstruction jobs of one service process.
pub struct ReconJobs {
    database: Option<StoreConfig>,
    ai: OnceCell<AiStore>,
    worker: PathBuf,
    locks: PathBuf,
    worker_env: Vec<(String, String)>,
    engines: &'static [EngineSpec],
    entries: Arc<Mutex<VecDeque<Entry>>>,
    one_at_a_time: Arc<Semaphore>,
    counter: AtomicU64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn lock(entries: &Mutex<VecDeque<Entry>>) -> MutexGuard<'_, VecDeque<Entry>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}

fn database_error(e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::StartupFailed(format!("the CFA4 database is not available: {e}"))
}

fn lock_error(e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::Internal(format!("the job's lock file: {e}"))
}

/// The name an engine is recorded and accepted under.
fn implementation(engine: &EngineSpec) -> String {
    format!("{}-{}", engine.name.to_ascii_lowercase(), engine.version)
}

impl ReconJobs {
    /// `one_at_a_time` is the queue shared with the ONNX jobs; `locks` is a folder of this user.
    #[must_use]
    pub fn new(database: Option<StoreConfig>, worker: PathBuf, one_at_a_time: Arc<Semaphore>, locks: PathBuf) -> Self {
        Self {
            database,
            ai: OnceCell::new(),
            worker,
            locks,
            worker_env: Vec::new(),
            engines: ENGINES,
            entries: Arc::default(),
            one_at_a_time,
            counter: AtomicU64::new(0),
        }
    }

    /// Replaces the known engines (tests bring their own).
    #[must_use]
    pub fn with_engines(mut self, engines: &'static [EngineSpec]) -> Self {
        self.engines = engines;
        self
    }

    /// The environment the worker gets (tests tell their own binary to be the worker).
    #[must_use]
    pub fn with_worker_env(mut self, env: Vec<(String, String)>) -> Self {
        self.worker_env = env;
        self
    }

    async fn store(&self) -> Result<&AiStore, RuntimeError> {
        let config = self.database.as_ref().ok_or_else(|| database_error("no db.toml was found"))?;
        self.ai.get_or_try_init(|| async { crate::database::open(config).await.map_err(database_error) }).await
    }

    fn uuid(&self) -> String {
        // The second random part differs from the ONNX jobs', which count from zero too.
        cfa4_ctx::uuid_v7(now_ms(), self.counter.fetch_add(1, Ordering::Relaxed), u64::from(std::process::id()) ^ 0x5265_636f)
    }

    fn engine(&self, sha256: &str) -> Option<&EngineSpec> {
        self.engines.iter().find(|e| e.sha256 == sha256)
    }

    /// Records that the user accepted the licence of a known engine.
    ///
    /// # Errors
    /// An unknown engine, or no database.
    pub async fn accept_engine(&self, sha256: &str) -> Result<(), RuntimeError> {
        let engine = self.engine(sha256).ok_or_else(|| RuntimeError::InvalidRequest("not an engine version CFA4 knows".into()))?;
        let ai = self.store().await?;
        ai.accept_license(&self.uuid(), &implementation(engine), sha256, "", "").await.map_err(database_error)?;
        Ok(())
    }

    /// Checks and records the job, then starts it in the background.
    ///
    /// # Errors
    /// Every case that cannot run is an explicit error; nothing is started then.
    pub async fn start(&self, request: ReconStart) -> Result<ReconStatus, RuntimeError> {
        let invalid = |why: &str| Err(RuntimeError::InvalidRequest(why.into()));
        if request.job_id.is_empty() || request.job_id.len() > 128 {
            return invalid("job_id must have 1 to 128 characters");
        }
        if self.has(&request.job_id) {
            return Err(RuntimeError::InvalidRequest(format!("job id already used: {}", request.job_id)));
        }
        if !request.params.is_object() || !request.input.is_object() {
            return invalid("params and input must be JSON objects");
        }
        let Some(program) = request.input.get("engine").and_then(Value::as_str).map(PathBuf::from) else {
            return invalid("input.engine must be the engine's program file");
        };
        if !self.worker.is_file() {
            return Err(RuntimeError::StartupFailed(format!("missing dependency: the reconstruction worker is not installed ({})", self.worker.display())));
        }
        if !program.is_absolute() || !program.is_file() {
            return invalid("input.engine must be the absolute path of the engine's program file");
        }
        let sha256 = tokio::task::spawn_blocking(move || cfa4_recon::prepare::hash(&program))
            .await
            .map_err(|e| RuntimeError::Internal(e.to_string()))?
            .map_err(|e| RuntimeError::ModelIntegrity(format!("the engine cannot be read: {e}")))?;
        let engine = self.engine(&sha256).ok_or_else(|| RuntimeError::ModelIntegrity(format!("the engine is not a version CFA4 knows (SHA-256 {sha256})")))?;
        let implementation = implementation(engine);
        let mut input_hash = Sha256::new();
        input_hash.update(request.input.to_string().as_bytes());
        let profile = JobProfile {
            capability: CAPABILITY.into(),
            implementation: implementation.clone(),
            class: JobClass::Final,
            seed: request.seed,
            params: request.params,
            model_sha256: sha256,
            input_sha256: input_hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
            // The service makes no reservation for these jobs: the shared queue keeps them apart.
            ram_bytes: 1 << 30,
            cpu_milli: 1000,
            vram_bytes: None,
            vendor: None,
        };
        // Refused now, not after the job is recorded.
        profile.cache_key().map_err(|e| RuntimeError::InvalidRequest(e.to_string()))?;

        let ai = self.store().await?;
        let task_id = self.uuid();
        std::fs::create_dir_all(&self.locks).map_err(lock_error)?;
        let held = File::create(self.locks.join(&task_id)).map_err(lock_error)?;
        held.lock().map_err(lock_error)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let watch = Arc::new(Watch::default());
        let status = ReconStatus { job_id: request.job_id.clone(), phase: "pending", permille: 0, output: None, error: None };
        self.remember(Entry { status: status.clone(), cancel: cancel.clone(), watch: watch.clone() })?;
        let recorded = ai
            .put_job(&NewAiJob {
                id: self.uuid(),
                task_id: task_id.clone(),
                capability: CAPABILITY.into(),
                implementation,
                route_decision: json!({"engine": engine.name, "version": engine.version}),
            })
            .await;
        if let Err(e) = recorded {
            lock(&self.entries).retain(|x| x.status.job_id != request.job_id);
            let _ = std::fs::remove_file(self.locks.join(&task_id));
            return Err(database_error(e));
        }
        let run = Run { ai: ai.clone(), entries: self.entries.clone(), watch, job_id: request.job_id, lock_file: self.locks.join(&task_id), _held: held };
        let job = JobRun {
            task_id,
            profile,
            project_ref: String::new(),
            worker: WorkerCommand { program: self.worker.clone(), args: Vec::new(), env: self.worker_env.clone() },
            timeouts: Timeouts::default(),
            deadline: DEADLINE,
            input: request.input,
            cancel,
        };
        tokio::spawn(run.watch_job(job, self.one_at_a_time.clone()));
        Ok(status)
    }

    fn remember(&self, entry: Entry) -> Result<(), RuntimeError> {
        let mut entries = lock(&self.entries);
        if entries.iter().any(|e| e.status.job_id == entry.status.job_id) {
            return Err(RuntimeError::InvalidRequest(format!("job id already used: {}", entry.status.job_id)));
        }
        if entries.len() >= MAX_JOBS {
            let Some(oldest) = entries.iter().position(Entry::finished) else {
                return Err(RuntimeError::ResourceRejected("too many reconstructions are waiting".into()));
            };
            entries.remove(oldest);
        }
        entries.push_back(entry);
        Ok(())
    }

    /// Whether the job id is a reconstruction of this service.
    #[must_use]
    pub fn has(&self, job_id: &str) -> bool {
        lock(&self.entries).iter().any(|e| e.status.job_id == job_id)
    }

    /// Whether a job is waiting or running.
    #[must_use]
    pub fn busy(&self) -> bool {
        lock(&self.entries).iter().any(|e| !e.finished())
    }

    /// # Errors
    /// When the job id is unknown.
    pub fn status(&self, job_id: &str) -> Result<ReconStatus, RuntimeError> {
        lock(&self.entries)
            .iter()
            .find(|e| e.status.job_id == job_id)
            .map(Entry::status)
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

    /// Closes as `worker_crash` the jobs whose service is gone. Nothing is started again.
    /// Returns how many were closed.
    ///
    /// # Errors
    /// When the database cannot be used; the lock files stay for the next start.
    pub async fn recover(&self) -> Result<usize, RuntimeError> {
        let left: Vec<PathBuf> = match std::fs::read_dir(&self.locks) {
            Ok(files) => files.filter_map(Result::ok).map(|f| f.path()).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(lock_error(e)),
        };
        let mut closed = 0usize;
        for path in left {
            let Some(task) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            let Ok(file) = File::open(&path) else { continue };
            // Held: another running service has this job.
            if file.try_lock().is_err() {
                continue;
            }
            if close(self.store().await?, &task, FailureKind::WorkerCrash).await.map_err(database_error)? {
                closed = closed.saturating_add(1);
            }
            remove(&path);
        }
        Ok(closed)
    }
}

fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        eprintln!("cfa4-ai-service: {} was not removed: {e}", path.display());
    }
}

/// Moves an unfinished job to `failed`; `false` when there is none.
async fn close(ai: &AiStore, task: &str, kind: FailureKind) -> Result<bool, cfa4_store::StoreError> {
    let mut from = "pending".to_owned();
    // A job only moves forward, so this ends within the number of its phases.
    for _ in 0..6 {
        match ai.advance_phase(task, &from, "failed", Some(failure_name(kind))).await? {
            PhaseResult::Changed(_) => return Ok(true),
            PhaseResult::NoJob => break,
            PhaseResult::Stale { current } if matches!(current.as_str(), "succeeded" | "failed" | "cancelled") => break,
            PhaseResult::Stale { current } => from = current,
        }
    }
    Ok(false)
}

/// The background half of one job.
struct Run {
    ai: AiStore,
    entries: Arc<Mutex<VecDeque<Entry>>>,
    watch: Arc<Watch>,
    job_id: JobId,
    lock_file: PathBuf,
    /// The lock lasts as long as this handle.
    _held: File,
}

impl Run {
    fn set(&self, change: impl FnOnce(&mut ReconStatus)) {
        if let Some(entry) = lock(&self.entries).iter_mut().find(|e| e.status.job_id == self.job_id) {
            change(&mut entry.status);
        }
    }

    async fn watch_job(self, job: JobRun, one_at_a_time: Arc<Semaphore>) {
        let (task, cancel) = (job.task_id.clone(), job.cancel.clone());
        let turn = {
            let wanted = one_at_a_time.acquire_owned();
            tokio::pin!(wanted);
            loop {
                if cancel.load(Ordering::SeqCst) {
                    break None;
                }
                if let Ok(turn) = tokio::time::timeout(LOOK, &mut wanted).await {
                    break turn.ok();
                }
            }
        };
        let ended: Result<Finished, String> = if cancel.load(Ordering::SeqCst) {
            self.ai.advance_phase(&task, "pending", "cancelled", None).await.map(|_| Finished::Cancelled).map_err(|e| e.to_string())
        } else {
            self.set(|s| s.phase = "running");
            let (runner, watch) = (Runner::new(self.ai.clone()), self.watch.clone() as Arc<dyn RunWatch>);
            // A panic of the run is caught by its task and reported like any other failure.
            match tokio::spawn(async move { runner.run_watched(job, Some(watch)).await }).await {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            }
        };
        drop(turn);
        let detail = self.watch.failure.lock().unwrap_or_else(PoisonError::into_inner).take();
        // Whether the database has the job's end; else the next start of the service closes it.
        let mut recorded = true;
        let (phase, output, error) = match ended {
            Ok(Finished::Succeeded(output)) => {
                self.watch.progress(1000);
                ("succeeded", Some(output), None)
            }
            Ok(Finished::Cancelled) => ("cancelled", None, None),
            Ok(Finished::Failed(kind)) => {
                let name = failure_name(kind);
                ("failed", None, Some(detail.map_or_else(|| name.to_owned(), |d| format!("{name}: {d}"))))
            }
            Ok(Finished::AlreadyClaimed { phase }) => ("failed", None, Some(format!("the job was already claimed ({phase})"))),
            Err(e) => {
                recorded = close(&self.ai, &task, FailureKind::WorkerCrash).await.is_ok();
                ("failed", None, Some(e))
            }
        };
        if recorded {
            remove(&self.lock_file);
        }
        self.set(|s| {
            s.phase = phase;
            s.output = output;
            s.error = error;
        });
    }
}

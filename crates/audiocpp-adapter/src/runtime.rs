//! `InferenceRuntime` over the isolated audio worker process.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::Mutex as AsyncMutex;

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio_util::sync::CancellationToken;

use crate::floor::{HardwareSnapshot, admit_ai};
use crate::protocol::{PROTOCOL, ToWorker, WorkerEvent};
use crate::shm::read_pcm;

/// Which backend the worker should start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerBackend {
    Mock,
    Native,
}

/// How to reach the worker. Paths must be absolute.
#[derive(Debug, Clone)]
pub struct AudioRuntimeConfig {
    pub worker_bin: PathBuf,
    pub backend: WorkerBackend,
    pub library: Option<PathBuf>,
    pub shm_dir: PathBuf,
    pub hardware: HardwareSnapshot,
    pub startup_timeout: Duration,
}

struct Inner {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: AtomicU64,
    models: HashMap<ModelId, PathBuf>,
    /// Models registered for the `gen` task.
    generation: HashSet<ModelId>,
    resident: HashMap<ModelId, ()>,
}

/// Isolated audio runtime. Dropping it kills the worker.
pub struct AudioRuntime {
    config: AudioRuntimeConfig,
    state: Mutex<RuntimeState>,
    inner: AsyncMutex<Option<Inner>>,
}

impl AudioRuntime {
    pub fn new(config: AudioRuntimeConfig) -> Result<Self, RuntimeError> {
        if !config.worker_bin.is_absolute() {
            return Err(RuntimeError::InvalidRequest("worker_bin must be absolute".into()));
        }
        if !config.shm_dir.is_absolute() {
            return Err(RuntimeError::InvalidRequest("shm_dir must be absolute".into()));
        }
        if config.backend == WorkerBackend::Native {
            let Some(lib) = &config.library else {
                return Err(RuntimeError::InvalidRequest("native backend needs an explicit library path".into()));
            };
            if !lib.is_absolute() {
                return Err(RuntimeError::InvalidRequest("library path must be absolute".into()));
            }
        }
        if config.startup_timeout.is_zero() {
            return Err(RuntimeError::InvalidRequest("startup_timeout must be non-zero".into()));
        }
        Ok(Self { config, state: Mutex::new(RuntimeState::Disabled), inner: AsyncMutex::new(None) })
    }

    fn set_state(&self, next: RuntimeState) -> Result<(), RuntimeError> {
        let mut g = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *g = g.transition(next)?;
        Ok(())
    }

    fn current_state(&self) -> RuntimeState {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn version() -> RuntimeVersion {
        RuntimeVersion {
            cfa4_adapter_version: env!("CARGO_PKG_VERSION").into(),
            upstream_magnitude_revision: crate::AUDIOCPP_GIT_COMMIT.into(),
            engine_abi: Some(format!("{}.{}", crate::AUDIOCPP_ABI_MAJOR, crate::AUDIOCPP_ABI_MINOR_MIN)),
            build_profile: "audio-worker".into(),
        }
    }

    async fn spawn_worker(&self) -> Result<Inner, RuntimeError> {
        admit_ai(self.config.hardware)?;
        let mut cmd = Command::new(&self.config.worker_bin);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        cmd.arg("--backend").arg(match self.config.backend {
            WorkerBackend::Mock => "mock",
            WorkerBackend::Native => "native",
        });
        cmd.arg("--shm-dir").arg(&self.config.shm_dir);
        if let Some(lib) = &self.config.library {
            cmd.arg("--lib").arg(lib);
        }
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|e| RuntimeError::StartupFailed(e.to_string()))?;
        let stdin = child.stdin.take().ok_or_else(|| RuntimeError::StartupFailed("worker stdin missing".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| RuntimeError::StartupFailed("worker stdout missing".into()))?;
        let mut inner = Inner {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: AtomicU64::new(1),
            models: HashMap::new(),
            generation: HashSet::new(),
            resident: HashMap::new(),
        };
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        write_msg(&mut inner.stdin, &ToWorker::Hello { id, protocol: PROTOCOL }).await?;
        let ev = tokio::time::timeout(self.config.startup_timeout, read_event(&mut inner.stdout))
            .await
            .map_err(|_| RuntimeError::StartupFailed("worker ready timeout".into()))??;
        match ev {
            WorkerEvent::Ready { protocol, .. } if protocol == PROTOCOL => Ok(inner),
            WorkerEvent::Error { message, .. } => Err(RuntimeError::StartupFailed(message)),
            other => Err(RuntimeError::StartupFailed(format!("unexpected ready: {other:?}"))),
        }
    }
}

impl Drop for AudioRuntime {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.inner.try_lock()
            && let Some(mut inner) = guard.take()
        {
            let _ = inner.child.start_kill();
        }
    }
}

async fn write_msg(stdin: &mut ChildStdin, msg: &ToWorker) -> Result<(), RuntimeError> {
    let mut line = serde_json::to_vec(msg).map_err(|e| RuntimeError::Internal(e.to_string()))?;
    if line.len() > crate::protocol::MAX_LINE {
        return Err(RuntimeError::InvalidRequest("worker message too large".into()));
    }
    line.push(b'\n');
    stdin.write_all(&line).await.map_err(|e| RuntimeError::EngineCrashed(e.to_string()))?;
    stdin.flush().await.map_err(|e| RuntimeError::EngineCrashed(e.to_string()))
}

async fn read_event(stdout: &mut BufReader<ChildStdout>) -> Result<WorkerEvent, RuntimeError> {
    let mut line = String::new();
    let n = stdout.read_line(&mut line).await.map_err(|e| RuntimeError::EngineCrashed(e.to_string()))?;
    if n == 0 {
        return Err(RuntimeError::EngineCrashed("worker closed stdout".into()));
    }
    if line.len() > crate::protocol::MAX_LINE {
        return Err(RuntimeError::EngineCrashed("worker line too large".into()));
    }
    serde_json::from_str(line.trim()).map_err(|e| RuntimeError::EngineCrashed(format!("bad worker json: {e}")))
}

fn map_worker_error(code: &str, message: String) -> RuntimeError {
    match code {
        "cancelled" => RuntimeError::Cancelled,
        "model_missing" => RuntimeError::ModelIntegrity(message),
        "license" => RuntimeError::LicenseRequired(message),
        "invalid" => RuntimeError::InvalidRequest(message),
        "unavailable" => RuntimeError::RuntimeUnavailable,
        "abi" => RuntimeError::AdapterIncompatible(message),
        "resource" => RuntimeError::ResourceRejected(message),
        _ => RuntimeError::Internal(message),
    }
}

fn task_token(task: &InferenceTask) -> Result<&'static str, RuntimeError> {
    match task {
        InferenceTask::AudioTts => Ok("tts"),
        InferenceTask::AudioVad => Ok("vad"),
        InferenceTask::AudioAlign => Ok("align"),
        InferenceTask::VoiceDesign => Ok("vdes"),
        InferenceTask::AudioSfxGen => Ok("gen"),
        InferenceTask::AudioTranscription => Ok("asr"),
        InferenceTask::AudioGeneration => Ok("gen"),
        other => Err(RuntimeError::InvalidRequest(format!("audio runtime does not serve {other:?}"))),
    }
}

fn default_rate() -> u32 {
    48_000
}

#[async_trait]
impl InferenceRuntime for AudioRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        admit_ai(self.config.hardware)?;
        cfa4_runtime_supervisor::HardwareFloor { ram_bytes: self.config.hardware.ram_bytes, vram_bytes: self.config.hardware.vram_bytes }
            .admit()
            .map_err(|e| RuntimeError::ResourceRejected(e.to_string()))?;
        self.set_state(RuntimeState::Starting)?;
        let inner = match self.spawn_worker().await {
            Ok(i) => i,
            Err(e) => {
                let _ = self.set_state(RuntimeState::Failed { code: "start".into(), message: e.to_string() });
                return Err(e);
            }
        };
        *self.inner.lock().await = Some(inner);
        self.set_state(RuntimeState::Ready)?;
        self.health().await
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        let resident = self.inner.lock().await.as_ref().map(|i| i.resident.len()).unwrap_or(0);
        Ok(RuntimeHealth {
            state: self.current_state(),
            version: Self::version(),
            active_jobs: 0,
            resident_models: resident,
            available_devices: vec![cpu_device()],
            warnings: Vec::new(),
        })
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        Ok(vec![cpu_device()])
    }

    async fn load_model(&self, model_id: &ModelId, _device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        admit_ai(self.config.hardware)?;
        let mut guard = self.inner.lock().await;
        let inner = guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?;
        let path = inner.models.get(model_id).cloned().ok_or_else(|| RuntimeError::ModelIntegrity(format!("model {model_id} is not registered")))?;
        let generation = inner.generation.contains(model_id);
        if !(path.is_file() || generation && path.is_dir()) {
            return Err(RuntimeError::ModelIntegrity(format!("missing model file {}", path.display())));
        }
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        write_msg(
            &mut inner.stdin,
            &ToWorker::Load { id, model_id: model_id.clone(), path: path.display().to_string(), task: if generation { "gen" } else { "tts" }.into() },
        )
        .await?;
        match read_event(&mut inner.stdout).await? {
            WorkerEvent::Loaded { .. } => {
                inner.resident.insert(model_id.clone(), ());
                Ok(model_status(model_id, &path, ModelState::Resident))
            }
            WorkerEvent::Error { code, message, .. } => Err(map_worker_error(&code, message)),
            other => Err(RuntimeError::Internal(format!("unexpected load reply: {other:?}"))),
        }
    }

    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        let mut guard = self.inner.lock().await;
        let inner = guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?;
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        write_msg(&mut inner.stdin, &ToWorker::Unload { id, model_id: model_id.clone() }).await?;
        match read_event(&mut inner.stdout).await? {
            WorkerEvent::Unloaded { .. } => {
                inner.resident.remove(model_id);
                Ok(())
            }
            WorkerEvent::Error { code, message, .. } => Err(map_worker_error(&code, message)),
            other => Err(RuntimeError::Internal(format!("unexpected unload reply: {other:?}"))),
        }
    }

    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        admit_ai(self.config.hardware)?;
        let token = task_token(&request.task)?;
        let (text, language, shm_in) = extract_input(&request, &self.config.shm_dir)?;
        let options = request_options(&request)?;
        let shm_out = format!("cfa4-ai-out-{}", sanitize_id(&request.job_id));
        let mut guard = self.inner.lock().await;
        let inner = guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?;
        if !inner.resident.contains_key(&request.model_id) {
            return Err(RuntimeError::InvalidRequest("model is not resident".into()));
        }
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        write_msg(
            &mut inner.stdin,
            &ToWorker::Run {
                id,
                job_id: request.job_id.clone(),
                model_id: request.model_id.clone(),
                task: token.into(),
                text,
                language,
                shm_in,
                shm_out: Some(shm_out.clone()),
                sample_rate: default_rate(),
                channels: 1,
                options,
            },
        )
        .await?;
        tokio::select! {
            _ = cancel.cancelled() => {
                let cid = inner.next_id.fetch_add(1, Ordering::Relaxed);
                let _ = write_msg(&mut inner.stdin, &ToWorker::Cancel { id: cid, job_id: request.job_id.clone() }).await;
                Err(RuntimeError::Cancelled)
            }
            ev = read_event(&mut inner.stdout) => {
                match ev? {
                    WorkerEvent::Result { job_id, shm_out, text, json, sample_rate, channels, frames, .. } => {
                        let mut meta = serde_json::json!({
                            "sample_rate": sample_rate,
                            "channels": channels,
                            "frames": frames,
                            "shm": shm_out,
                        });
                        if let Some(j) = json {
                            meta["result"] = j;
                        }
                        if let Some(name) = shm_out.as_deref()
                            && let Ok((_, pcm_meta)) = read_pcm(&self.config.shm_dir, name)
                        {
                            meta["pcm"] = serde_json::to_value(pcm_meta).unwrap_or(serde_json::Value::Null);
                        }
                        Ok(InferenceResponse {
                            job_id,
                            output: InferenceOutput::Mixed { text, files: Vec::new(), metadata: meta },
                            finish_reason: FinishReason::Completed,
                            usage: None,
                            device_used: Some("cpu0".into()),
                            device_requested: Some(request.device_preference),
                            warnings: Vec::new(),
                        })
                    }
                    WorkerEvent::Cancelled { .. } => Err(RuntimeError::Cancelled),
                    WorkerEvent::Error { code, message, .. } => Err(map_worker_error(&code, message)),
                    other => Err(RuntimeError::Internal(format!("unexpected run reply: {other:?}"))),
                }
            }
        }
    }

    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        let response = self.submit(request, cancel).await?;
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let text = match &response.output {
            InferenceOutput::Mixed { text, .. } => text.clone().unwrap_or_default(),
            InferenceOutput::Text { content } => content.clone(),
            _ => String::new(),
        };
        tokio::spawn(async move {
            let _ = tx.send(Ok(InferenceChunk::Text { delta: text })).await;
            let _ = tx
                .send(Ok(InferenceChunk::Final {
                    finish_reason: response.finish_reason,
                    usage: response.usage,
                    device_used: response.device_used,
                    warnings: response.warnings,
                }))
                .await;
        });
        Ok(rx)
    }

    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError> {
        let mut guard = self.inner.lock().await;
        let inner = guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?;
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        write_msg(&mut inner.stdin, &ToWorker::Cancel { id, job_id: job_id.clone() }).await?;
        match read_event(&mut inner.stdout).await? {
            WorkerEvent::Cancelled { .. } => Ok(()),
            WorkerEvent::Error { code, message, .. } => Err(map_worker_error(&code, message)),
            other => Err(RuntimeError::Internal(format!("unexpected cancel reply: {other:?}"))),
        }
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        self.set_state(RuntimeState::Stopping)?;
        if let Some(mut inner) = self.inner.lock().await.take() {
            let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
            let _ = write_msg(&mut inner.stdin, &ToWorker::Shutdown { id }).await;
            let _ = inner.child.start_kill();
        }
        self.set_state(RuntimeState::Stopped)?;
        Ok(())
    }
}

impl AudioRuntime {
    /// Registers a user-installed local model path. Never downloads.
    pub async fn register_local_path(&self, model_id: ModelId, path: PathBuf) -> Result<(), RuntimeError> {
        if !path.is_absolute() {
            return Err(RuntimeError::InvalidRequest("model path must be absolute".into()));
        }
        let mut guard = self.inner.lock().await;
        let inner = guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?;
        inner.models.insert(model_id, path);
        Ok(())
    }

    /// Registers a user-installed music or sound generation model (ACE-Step is a
    /// directory). Its session is opened for the `gen` task. Never downloads.
    pub async fn register_generation_path(&self, model_id: ModelId, path: PathBuf) -> Result<(), RuntimeError> {
        self.register_local_path(model_id.clone(), path).await?;
        let mut guard = self.inner.lock().await;
        guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?.generation.insert(model_id);
        Ok(())
    }

    /// Test helper: ask the worker to abort so crash isolation can be observed.
    pub async fn crash_test(&self) -> Result<(), RuntimeError> {
        let mut guard = self.inner.lock().await;
        let inner = guard.as_mut().ok_or(RuntimeError::RuntimeUnavailable)?;
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        write_msg(&mut inner.stdin, &ToWorker::CrashTest { id }).await?;
        match read_event(&mut inner.stdout).await {
            Err(RuntimeError::EngineCrashed(_)) => Ok(()),
            Ok(WorkerEvent::Error { code, .. }) if code == "crashed" => Ok(()),
            Ok(other) => Err(RuntimeError::Internal(format!("crash test unexpected: {other:?}"))),
            Err(e) => Err(e),
        }
    }
}

fn cpu_device() -> DeviceDescriptor {
    DeviceDescriptor {
        id: "cpu0".into(),
        backend: BackendKind::Cpu,
        name: "audio-worker".into(),
        vendor: None,
        total_memory_bytes: None,
        available_memory_bytes: None,
        is_available: true,
        capability_tags: vec!["tts".into(), "vad".into(), "align".into(), "asr".into()],
    }
}

fn model_status(id: &str, path: &Path, state: ModelState) -> ModelStatus {
    ModelStatus {
        manifest: ModelManifest {
            id: id.into(),
            display_name: id.into(),
            local_path: path.to_path_buf(),
            format: "audiocpp".into(),
            file_size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            sha256: None,
            source_uri: None,
            model_license: Some("user-supplied".into()),
            accepted_license: true,
            user_installed: true,
            runtime_compatibility: vec!["audiocpp".into()],
            task_capabilities: vec!["tts".into(), "vad".into(), "align".into()],
        },
        state,
        estimate: None,
        resident_devices: vec!["cpu0".into()],
        last_error: None,
    }
}

/// Most request options one generation job may carry, and the longest value.
const MAX_OPTIONS: usize = 32;
const MAX_OPTION_VALUE: usize = 64 * 1024;

/// The model options of a request: the `options` object of a structured input, plus the seed.
/// Only `gen` jobs take options; anything that is not a short scalar is refused.
fn request_options(request: &InferenceRequest) -> Result<BTreeMap<String, String>, RuntimeError> {
    let mut out = BTreeMap::new();
    if task_token(&request.task)? != "gen" {
        return Ok(out);
    }
    let bad = |what: &str| RuntimeError::InvalidRequest(format!("generation option {what}"));
    if let InferenceInput::Structured { payload } = &request.input
        && let Some(options) = payload.get("options")
    {
        let map = options.as_object().ok_or_else(|| bad("list is not an object"))?;
        if map.len() > MAX_OPTIONS {
            return Err(bad("list is too long"));
        }
        for (key, value) in map {
            let value = match value {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => b.to_string(),
                _ => return Err(bad(key)),
            };
            let plain_key = !key.is_empty() && key.len() <= 64 && key.chars().all(|c| c.is_ascii_lowercase() || c == '_');
            if !plain_key || value.len() > MAX_OPTION_VALUE || value.contains('\0') {
                return Err(bad("name or value"));
            }
            out.insert(key.clone(), value);
        }
    }
    if let Some(seed) = request.options.seed {
        out.insert("seed".into(), seed.to_string());
    }
    Ok(out)
}

fn sanitize_id(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(64).collect()
}

fn extract_input(request: &InferenceRequest, shm_dir: &Path) -> Result<(Option<String>, Option<String>, Option<String>), RuntimeError> {
    match &request.input {
        InferenceInput::Text { prompt } => Ok((Some(prompt.clone()), None, None)),
        InferenceInput::Structured { payload } => {
            let text = payload.get("text").and_then(|v| v.as_str()).map(str::to_string);
            let language = payload.get("language").and_then(|v| v.as_str()).map(str::to_string);
            let shm = payload.get("shm").and_then(|v| v.as_str()).map(str::to_string);
            if let Some(name) = &shm {
                read_pcm(shm_dir, name).map_err(|e| RuntimeError::InvalidRequest(e.to_string()))?;
            }
            Ok((text, language, shm))
        }
        InferenceInput::LocalFiles { paths, instruction } => {
            let path = paths.first().ok_or_else(|| RuntimeError::InvalidRequest("audio file missing".into()))?;
            let bytes = std::fs::read(path).map_err(|e| RuntimeError::InvalidRequest(e.to_string()))?;
            if bytes.len() > 1 << 20 {
                return Err(RuntimeError::InvalidRequest("F2 local file input is limited to 1 MiB; use SHM".into()));
            }
            Ok((Some(instruction.clone()), None, None))
        }
        InferenceInput::Chat { .. } => Err(RuntimeError::InvalidRequest("chat input is not an audio task".into())),
    }
}

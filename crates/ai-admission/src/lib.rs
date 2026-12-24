//! Resource admission (AC-07): decide, before a model is loaded, whether RAM, VRAM and disk
//! suffice, and reserve them, so that a shortfall is a controlled `Defer`/`Reject` and never an OOM
//! or an editor lock-up. Pure logic over a [`ResourceProbe`]; no network, no engine, no `unsafe`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod probe;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use cfa4_ai_llmfit::{Fit, Hardware, ModelKind, Verdict};
use cfa4_ai_runtime_api::{EstimateConfidence, JobId, JobState, ResourceEstimate, ResourcePolicy, RuntimeError};

pub use probe::{SystemProbe, parse_meminfo};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Hard cap on simultaneous reservations (a bound on memory, never an error source in practice).
pub const MAX_RESERVATIONS: usize = 1024;

/// What the machine has right now, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceSnapshot {
    pub ram_total: u64,
    pub ram_available: u64,
    /// `None`: no VRAM figure (no usable GPU, or the probe cannot measure it).
    pub vram_total: Option<u64>,
    pub vram_available: Option<u64>,
    pub disk_available: u64,
    pub cpu_cores: usize,
}

/// Measures the machine. Implemented by [`SystemProbe`] and by test doubles.
pub trait ResourceProbe: Send + Sync {
    fn snapshot(&self) -> Result<ResourceSnapshot, RuntimeError>;
}

/// The language-model verdict source (llmfit in production, a stub in tests).
pub trait FitAdvisor: Send + Sync {
    fn verdict(&self, query: &str, kind: ModelKind, hw: &Hardware) -> Verdict;
}

/// llmfit through `cfa4-ai-llmfit`.
pub struct LlmfitAdvisor(cfa4_ai_llmfit::Engine);

impl LlmfitAdvisor {
    pub fn new() -> Self {
        Self(cfa4_ai_llmfit::Engine::new())
    }
}

impl Default for LlmfitAdvisor {
    fn default() -> Self {
        Self::new()
    }
}

impl FitAdvisor for LlmfitAdvisor {
    fn verdict(&self, query: &str, kind: ModelKind, hw: &Hardware) -> Verdict {
        self.0.verdict(query, kind, hw).0
    }
}

/// Memory the machine keeps for itself and the editor; admission never hands it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reserve {
    pub ram: u64,
    pub vram: u64,
    pub disk: u64,
}

impl Default for Reserve {
    fn default() -> Self {
        Self { ram: 2 << 30, vram: 512 << 20, disk: 1 << 30 }
    }
}

/// What the caller asks for.
#[derive(Debug, Clone)]
pub struct AdmissionRequest {
    pub job_id: JobId,
    /// Name or slug llmfit knows the model by; unknown names are simply not advised on.
    pub model_name: String,
    pub model_kind: ModelKind,
    pub estimate: ResourceEstimate,
    pub policy: ResourcePolicy,
    /// True when the job runs on a GPU (VRAM is then checked); false for CPU-only.
    pub uses_gpu: bool,
}

/// What the user can do about a shortfall (the function stays available, plan AC-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferOption {
    /// Wait in the queue until the resources free up.
    Queue,
    /// Run at a scheduled time (for example overnight).
    RunScheduled,
}

/// How much is missing, per resource, in bytes (0 = enough).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shortfall {
    pub ram: u64,
    pub vram: u64,
    pub disk: u64,
}

impl Shortfall {
    fn any(&self) -> bool {
        self.ram > 0 || self.vram > 0 || self.disk > 0
    }
}

/// The answer of [`AdmissionController::admit`].
#[derive(Debug)]
pub enum Decision {
    /// It fits. The resources stay reserved until the [`Reservation`] is dropped.
    Admit { reservation: Reservation, warnings: Vec<String> },
    /// It does not fit now, but could later.
    Defer { reason: String, shortfall: Shortfall, options: Vec<DeferOption>, warnings: Vec<String> },
    /// It can never fit, or the policy forbids it. `error` is the matching runtime error.
    Reject { reason: String, error: RuntimeError, warnings: Vec<String> },
}

impl Decision {
    /// The Job Manager state this decision leads to (plan section 7 state machine).
    pub fn job_state(&self) -> JobState {
        match self {
            Self::Admit { .. } => JobState::LoadingModel,
            Self::Defer { .. } => JobState::WaitingForResources,
            Self::Reject { .. } => JobState::BlockedByPolicy,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Amounts {
    ram: u64,
    vram: u64,
    disk: u64,
}

type Book = HashMap<JobId, Amounts>;

/// Held while a job may use the reserved resources; dropping it releases them.
#[derive(Debug)]
pub struct Reservation {
    book: Arc<Mutex<Book>>,
    job_id: JobId,
}

impl Reservation {
    pub fn job_id(&self) -> &str {
        &self.job_id
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        lock(&self.book).remove(&self.job_id);
    }
}

fn lock(m: &Mutex<Book>) -> MutexGuard<'_, Book> {
    // A poisoned lock is not fatal (R2.5): the book is plain data.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Decides and reserves. Share it (`Arc`) between all callers so reservations are seen by all.
pub struct AdmissionController {
    probe: Box<dyn ResourceProbe>,
    advisor: Box<dyn FitAdvisor>,
    reserve: Reserve,
    book: Arc<Mutex<Book>>,
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / GIB
}

fn options_for(policy: &ResourcePolicy) -> Vec<DeferOption> {
    match policy {
        ResourcePolicy::Interactive | ResourcePolicy::Balanced | ResourcePolicy::Strict { .. } => vec![DeferOption::Queue, DeferOption::RunScheduled],
        ResourcePolicy::Background => vec![DeferOption::Queue],
        ResourcePolicy::Scheduled => vec![DeferOption::RunScheduled],
    }
}

impl AdmissionController {
    pub fn new(probe: Box<dyn ResourceProbe>, advisor: Box<dyn FitAdvisor>, reserve: Reserve) -> Self {
        Self { probe, advisor, reserve, book: Arc::new(Mutex::new(Book::new())) }
    }

    /// Number of jobs that currently hold a reservation.
    pub fn reserved_jobs(&self) -> usize {
        lock(&self.book).len()
    }

    /// Decides for one job. `Err` only when the machine cannot be measured (then nothing is
    /// admitted: unmeasured is not safe) or the job id is already reserved.
    pub fn admit(&self, req: &AdmissionRequest) -> Result<Decision, RuntimeError> {
        let mut warnings = req.estimate.warnings.clone();
        let est = &req.estimate;
        let unknown = est.confidence == EstimateConfidence::Unknown;
        if unknown {
            warnings.push("resource estimate unknown: the model file size is used".into());
        }
        let need_ram = est.estimated_ram_bytes.unwrap_or(est.model_bytes);
        let need_vram = if req.uses_gpu { est.estimated_vram_bytes.unwrap_or(est.model_bytes) } else { 0 };
        let need_disk = est.required_disk_bytes;

        // Policy first: a hard cap is a decision of the user, not of the machine.
        if let ResourcePolicy::Strict { max_ram_bytes, max_vram_bytes } = req.policy {
            if unknown {
                return Ok(reject(format!("strict policy: the estimate for {} is unknown", req.job_id), warnings));
            }
            if need_ram > max_ram_bytes || need_vram > max_vram_bytes {
                return Ok(reject(
                    format!(
                        "strict policy: needs {:.2} GiB RAM / {:.2} GiB VRAM, caps are {:.2} / {:.2}",
                        gb(need_ram),
                        gb(need_vram),
                        gb(max_ram_bytes),
                        gb(max_vram_bytes)
                    ),
                    warnings,
                ));
            }
        }

        let mut book = lock(&self.book);
        if book.contains_key(&req.job_id) {
            return Err(RuntimeError::InvalidRequest(format!("job {} already holds a reservation", req.job_id)));
        }
        if book.len() >= MAX_RESERVATIONS {
            return Err(RuntimeError::ResourceRejected("too many concurrent reservations".into()));
        }
        // The snapshot is taken under the lock, so two jobs never decide on the same free memory.
        let snap = self.probe.snapshot()?;

        if req.uses_gpu && snap.vram_total.is_none() {
            return Ok(reject("no VRAM figure for the device: a GPU job cannot be admitted safely; use the CPU device".into(), warnings));
        }
        // Can it ever fit? Then waiting is pointless.
        let vram_total = snap.vram_total.unwrap_or(0);
        if need_ram > snap.ram_total || (req.uses_gpu && need_vram > vram_total) || (req.uses_gpu && need_vram > 0 && vram_total == 0) {
            return Ok(reject(
                format!(
                    "needs {:.2} GiB RAM / {:.2} GiB VRAM, the machine has {:.2} / {:.2}: choose a smaller model or quantization",
                    gb(need_ram),
                    gb(need_vram),
                    gb(snap.ram_total),
                    gb(vram_total)
                ),
                warnings,
            ));
        }

        // llmfit knows language models only; a model it does not know is decided by the estimate.
        let hw = Hardware { ram_gb: gb(snap.ram_total), cpu_cores: snap.cpu_cores, vram_gb: snap.vram_total.filter(|_| req.uses_gpu).map(gb) };
        match self.advisor.verdict(&req.model_name, req.model_kind, &hw) {
            Verdict::Fit { fit: Fit::TooTight, .. } => {
                return Ok(reject(format!("llmfit: {} is too tight for this hardware", req.model_name), warnings));
            }
            Verdict::Fit { fit: Fit::Marginal, .. } => warnings.push(format!("llmfit: {} fits only marginally; expect slow output", req.model_name)),
            Verdict::Fit { .. } | Verdict::Unknown | Verdict::NotApplicable => {}
        }

        let held = book.values().fold(Amounts::default(), |a, h| Amounts {
            ram: a.ram.saturating_add(h.ram),
            vram: a.vram.saturating_add(h.vram),
            disk: a.disk.saturating_add(h.disk),
        });
        let free_ram = snap.ram_available.saturating_sub(held.ram).saturating_sub(self.reserve.ram);
        let free_vram = if req.uses_gpu { snap.vram_available.unwrap_or(0).saturating_sub(held.vram).saturating_sub(self.reserve.vram) } else { u64::MAX };
        let free_disk = snap.disk_available.saturating_sub(held.disk).saturating_sub(self.reserve.disk);
        let shortfall =
            Shortfall { ram: need_ram.saturating_sub(free_ram), vram: need_vram.saturating_sub(free_vram), disk: need_disk.saturating_sub(free_disk) };

        if shortfall.any() {
            warnings.push(format!(
                "not enough free resources now (missing {:.2} GiB RAM, {:.2} GiB VRAM, {:.2} GiB disk): queue the job or schedule it",
                gb(shortfall.ram),
                gb(shortfall.vram),
                gb(shortfall.disk)
            ));
            return Ok(Decision::Defer { reason: "insufficient free resources".into(), shortfall, options: options_for(&req.policy), warnings });
        }

        book.insert(req.job_id.clone(), Amounts { ram: need_ram, vram: need_vram, disk: need_disk });
        Ok(Decision::Admit { reservation: Reservation { book: Arc::clone(&self.book), job_id: req.job_id.clone() }, warnings })
    }
}

fn reject(reason: String, warnings: Vec<String>) -> Decision {
    Decision::Reject { error: RuntimeError::ResourceRejected(reason.clone()), reason, warnings }
}

#[cfg(test)]
mod tests;

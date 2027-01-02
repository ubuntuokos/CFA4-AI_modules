//! One stem job on the supervised PyTorch worker (audio master plan 18.5, S3): admission, the run
//! with progress, cancel and deadline, the check of every written file, and the provenance.
//!
//! One worker process per job, so its memory is free again when the job ends. On any failure the
//! job folder is left without stems and without the worker's scratch folder.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cfa4_ai_jobs::AudioJobProvenance;
use cfa4_ai_models::sha256_file;
use cfa4_ai_workers::{FailureKind, RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand, WorkerFailure};
use cfa4_audiocpp_adapter::HardwareSnapshot;
use chrono::Utc;
use serde_json::json;

use crate::stems::{StemError, StemRequest, StemResponse, StemResult};

/// Prefix of the worker's scratch folder inside the job folder.
const SCRATCH: &str = "scratch-";

/// How the worker is started: the interpreter of the pinned environment, `-m cfa4_pytorch_worker`,
/// with `PYTHONPATH` and no network.
#[derive(Debug, Clone)]
pub struct StemRunner {
    pub command: WorkerCommand,
    /// Time the worker may take to start.
    pub ready: Duration,
}

/// A finished job.
#[derive(Debug, Clone, PartialEq)]
pub struct StemRun {
    pub response: StemResponse,
    pub provenance: AudioJobProvenance,
}

fn failure(f: WorkerFailure) -> StemError {
    match f.kind {
        FailureKind::OutOfMemory => StemError::OutOfMemory(f.detail),
        FailureKind::Timeout => StemError::Timeout,
        FailureKind::LicenseMissing => StemError::LicenseMissing,
        FailureKind::ModelIntegrity => StemError::ModelIntegrity(f.detail),
        FailureKind::InvalidRequest => StemError::Invalid("the worker refused the request"),
        _ => StemError::WorkerCrash,
    }
}

impl StemRunner {
    /// Runs `request` in `job_dir`, which holds the decoded input and no stem file yet.
    /// `progress` gets thousandths.
    pub fn run(
        &self,
        request: &StemRequest,
        job_dir: &Path,
        hardware: HardwareSnapshot,
        free_disk_bytes: u64,
        cancel: &AtomicBool,
        progress: impl FnMut(u32),
    ) -> StemResult<StemRun> {
        request.admit(hardware, free_disk_bytes)?;
        if !job_dir.is_absolute() || !fs::symlink_metadata(job_dir.join(&request.input.file)).is_ok_and(|m| m.is_file()) {
            return Err(StemError::Invalid("the job folder does not hold the input"));
        }
        let finals: Vec<_> = request.stems.iter().map(|s| job_dir.join(format!("{}.f32", s.token()))).collect();
        // `symlink_metadata`: a dangling link is in the way too
        if finals.iter().any(|p| fs::symlink_metadata(p).is_ok()) {
            return Err(StemError::Invalid("a stem file already exists in the job folder"));
        }
        let done = self.run_worker(request, job_dir, cancel, progress);
        if done.is_err() {
            // what a killed worker leaves; the stem names were free before the run
            for path in &finals {
                let _ = fs::remove_file(path);
            }
        }
        remove_scratch(job_dir);
        done
    }

    fn run_worker(&self, request: &StemRequest, job_dir: &Path, cancel: &AtomicBool, progress: impl FnMut(u32)) -> StemResult<StemRun> {
        let folder = job_dir.to_str().ok_or(StemError::Invalid("the job folder is not valid UTF-8"))?;
        let input = serde_json::to_value(request).map_err(|_| StemError::Invalid("the request cannot be written"))?;
        let timeouts = Timeouts { ready: self.ready, grace: Duration::from_secs(request.cancel_grace_seconds()) };
        let mut worker = Worker::start(&self.command, timeouts).map_err(failure)?;
        let run = RunRequest { job_id: request.job_id.clone(), seed: 0, params: json!({ "jobDir": folder }), input };
        let outcome = worker.run(&run, Duration::from_secs(request.timeout_seconds()), cancel, progress);
        worker.shutdown();
        let output = match outcome.map_err(failure)? {
            RunOutcome::Done(output) => output,
            RunOutcome::Cancelled => return Err(StemError::Cancelled),
        };
        let response: StemResponse = serde_json::from_value(output).map_err(|_| StemError::BadResult("not a stem response"))?;
        // also checks names, lengths, format and device against the request
        let provenance = response.provenance(request, Utc::now())?;
        verify_files(&response, job_dir)?;
        Ok(StemRun { response, provenance })
    }
}

/// Every stem is the file the answer describes: a regular file, the input's size, that hash.
fn verify_files(response: &StemResponse, job_dir: &Path) -> StemResult<()> {
    for out in &response.outputs {
        if out.file != format!("{}.f32", out.stem.token()) {
            return Err(StemError::BadResult("unexpected file name"));
        }
        let path = job_dir.join(&out.file);
        let size = out.frames.checked_mul(u64::from(out.channels)).and_then(|n| n.checked_mul(4));
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && Some(m.len()) == size) {
            return Err(StemError::BadResult("a stem file is missing or has another size"));
        }
        let (sha256, _) = sha256_file(&path).map_err(|_| StemError::BadResult("a stem file cannot be read"))?;
        if sha256.as_str() != out.sha256 {
            return Err(StemError::BadResult("a stem file has another content"));
        }
    }
    Ok(())
}

fn remove_scratch(job_dir: &Path) {
    let Ok(entries) = fs::read_dir(job_dir) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(SCRATCH) && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

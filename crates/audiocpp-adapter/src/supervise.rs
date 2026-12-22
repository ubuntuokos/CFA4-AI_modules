//! F3 binding: the adapter starts the worker through `cfa4-runtime-supervisor`
//! and records [`cfa4_ai_jobs::AudioJobProvenance`] after a successful job.

use std::path::PathBuf;
use std::time::Duration;

use cfa4_ai_jobs::{AudioJobProvenance, ProvenanceStore};
use cfa4_ai_runtime_api::RuntimeError;
use cfa4_runtime_supervisor::{AudioWorkerConfig, HardwareFloor, RunningAudioWorker, start_audio_worker};

use crate::floor::{HardwareSnapshot, admit_ai};

/// Starts a supervised persistent mock/native worker. Never downloads.
pub fn start_supervised(worker_bin: PathBuf, shm_dir: PathBuf, backend: &str, hardware: HardwareSnapshot) -> Result<RunningAudioWorker, RuntimeError> {
    admit_ai(hardware)?;
    let config = AudioWorkerConfig {
        worker_bin,
        shm_dir,
        backend: backend.into(),
        hardware: HardwareFloor { ram_bytes: hardware.ram_bytes, vram_bytes: hardware.vram_bytes },
        startup_timeout: Duration::from_secs(5),
        allow_crash_test: false,
    };
    start_audio_worker(&config).map_err(|e| RuntimeError::StartupFailed(e.to_string()))
}

/// Writes AC-17 provenance after a finished audio job.
pub fn record_provenance(store: &dyn ProvenanceStore, rec: AudioJobProvenance) -> Result<(), RuntimeError> {
    rec.validate().map_err(|e| RuntimeError::InvalidRequest(e.to_string()))?;
    store.put(rec).map_err(|e| RuntimeError::Internal(e.to_string()))
}

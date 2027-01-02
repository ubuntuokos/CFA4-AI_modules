// SPDX-License-Identifier: GPL-3.0-or-later
//! Local model registry (plan F3, `ModelRegistry` of `cfa4-ai-runtime-api`).
//!
//! This crate is an adapter over the model manager (`cfa4-ai-models`, plan chapter 7, O1): every
//! registered file is one [`ModelRecord`] (identity by SHA-256, pinned local revision, licence
//! parts) and the user's licence acceptance is one entry of [`Acceptances`], tied to the weight
//! hash. There is no second licence or state store here; the runtime-facing [`ModelState`] is only
//! derived from the file and from that acceptance.
//!
//! Only user-supplied local files are registered. Nothing is downloaded and `source_uri` is
//! never opened. The state is derived from the file on every `inspect`: a missing file,
//! a changed size or hash and a pending licence are reported, in that order of severity.
//! Every `inspect` re-hashes the file so a same-size overwrite cannot hide behind a cached digest.

pub mod manifest;
pub mod route;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use cfa4_ai_models::{
    Acceptances, Artifact, LicenseInfo, LicenseText, ModelFormat, ModelRecord, Revision, Scope, Sha256Hex, Source, SourceStatus, SourceTrust,
};
use cfa4_ai_runtime_api::{
    DeviceId, EstimateConfidence, ModelId, ModelManifest, ModelRegistry, ModelState, ModelStatus, ResourceEstimate, RuntimeError, sha256_file,
    validate_registration,
};

/// Most models one registry holds (hostile input cannot grow it without bound).
pub const MAX_MODELS: usize = 1024;

/// Extra memory a loaded model needs beyond its file, in percent (context, buffers). A heuristic.
const OVERHEAD_PERCENT: u64 = 20;

/// The text recorded with an acceptance (the acceptance itself is the user's own gesture).
const ACCEPTANCE_NOTE: &str = "accepted by the user for a local model file";

/// The source of a local file: never opened, never downloaded (the file is the user's own).
const LOCAL_SOURCE_URL: &str = "https://local.invalid/user-supplied";

#[derive(Debug, Clone)]
struct Entry {
    manifest: ModelManifest,
    /// The model manager's record of this file (identity, licence, artifact).
    record: ModelRecord,
    /// Cached hash with the (size, mtime) it was computed for.
    hash: Option<(u64, Option<SystemTime>, String)>,
}

/// In-memory registry. Persistence belongs to the job/model store and is not part of F3.
#[derive(Debug, Default)]
pub struct LocalModelRegistry {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    models: BTreeMap<ModelId, Entry>,
    /// The only licence acceptances: one per model and weight hash (`cfa4-ai-models`).
    acceptances: Acceptances,
}

impl LocalModelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the user's licence acceptance. Called only by the user's own gesture (never by
    /// automation); the registry does not decide it.
    pub fn accept_license(&self, id: &str) -> Result<(), RuntimeError> {
        let mut inner = self.lock();
        let Inner { models, acceptances } = &mut *inner;
        let e = models.get(id).ok_or_else(|| not_found(id))?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if acceptances.accept(&e.record, Scope::Everywhere, now, ACCEPTANCE_NOTE) {
            Ok(())
        } else {
            Err(RuntimeError::Internal("model record has no artifact to accept".into()))
        }
    }

    fn status_of(entry: &mut Entry, acceptances: &Acceptances) -> ModelStatus {
        let state = Self::evaluate(entry, acceptances);
        let accepted = acceptances.is_accepted(&entry.record, None);
        let mut manifest = entry.manifest.clone();
        manifest.accepted_license = accepted;
        let estimate = estimate(&manifest, None);
        ModelStatus { manifest, state, estimate: Some(estimate), resident_devices: Vec::new(), last_error: None }
    }

    fn evaluate(entry: &mut Entry, acceptances: &Acceptances) -> ModelState {
        let m = &entry.manifest;
        let Ok(meta) = std::fs::metadata(&m.local_path) else {
            return ModelState::MissingFiles;
        };
        if !meta.is_file() || meta.len() != m.file_size_bytes {
            return ModelState::HashMismatch;
        }
        if let Some(expected) = m.sha256.clone() {
            // Always re-hash: size+mtime can stay unchanged after a same-second overwrite.
            let actual = match sha256_file(&m.local_path) {
                Ok(h) => {
                    entry.hash = Some((meta.len(), meta.modified().ok(), h.clone()));
                    h
                }
                Err(_) => return ModelState::MissingFiles,
            };
            if !actual.eq_ignore_ascii_case(&expected) {
                return ModelState::HashMismatch;
            }
        }
        if acceptances.is_accepted(&entry.record, None) { ModelState::Ready } else { ModelState::LicensePending }
    }
}

/// Builds the model manager's record for a user-supplied file. The weight hash is the manifest's
/// (checked on the first `inspect`) or, when the caller gave none, the file's own SHA-256 now.
fn record_of(m: &ModelManifest) -> Result<ModelRecord, RuntimeError> {
    let bad = |what: &str, e: &dyn std::fmt::Display| RuntimeError::InvalidRequest(format!("{what}: {e}"));
    let id = cfa4_ai_models::ModelId::new(&m.id).map_err(|e| bad("model id", &e))?;
    let format = match m.format.to_ascii_lowercase().as_str() {
        "gguf" => ModelFormat::Gguf,
        "ggml" => ModelFormat::Ggml,
        "basalt" => ModelFormat::Basalt,
        "onnx" => ModelFormat::Onnx,
        "safetensors" => ModelFormat::Safetensors,
        other => return Err(RuntimeError::InvalidRequest(format!("model format not supported: {other}"))),
    };
    let audio = m.task_capabilities.iter().any(|c| matches!(c.as_str(), "tts" | "asr" | "vad" | "align" | "voice_design" | "sfx_gen"));
    let hash = match &m.sha256 {
        Some(h) if !h.trim().is_empty() => h.to_ascii_lowercase(),
        _ if audio => return Err(RuntimeError::ModelIntegrity("audio model registration requires a SHA-256 pin".into())),
        _ => sha256_file(&m.local_path)?,
    };
    if format == ModelFormat::Basalt {
        cfa4_ai_models::basalt::check_pack(&m.local_path).map_err(RuntimeError::ModelIntegrity)?;
    }
    let sha256 = Sha256Hex::parse(&hash).map_err(|e| bad("sha256", &e))?;
    let file_name = m.local_path.file_name().and_then(|n| n.to_str()).ok_or_else(|| RuntimeError::InvalidRequest("model path has no file name".into()))?;
    let revision = Revision::new(&format!("local-{}", hash.get(..12).unwrap_or(&hash))).map_err(|e| bad("revision", &e))?;
    // What a GGUF file says about its own precision or quantization is recorded, so that
    // validation evidence for another scheme never matches it (G2). Unreadable stays unknown.
    let (precision, quantization) = match format {
        ModelFormat::Gguf => cfa4_ai_models::gguf::inspect(&m.local_path).map(|r| r.declared_labels()).unwrap_or_default(),
        _ => (None, None),
    };
    // A missing or empty licence is "unknown": it asks for the user's acceptance and never blocks.
    let text = |s: &str| LicenseText::new(s).map_err(|e| bad("licence", &e));
    let weights = text(m.model_license.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("unknown"))?;
    let unknown = text("unknown")?;
    let record = ModelRecord {
        id,
        family: "local".into(),
        revision,
        source: Source { url: LOCAL_SOURCE_URL.into(), trust: SourceTrust::Unverified, status: SourceStatus::Ok },
        license: LicenseInfo { weights, dataset: unknown.clone(), code: unknown.clone(), dependencies: unknown },
        artifacts: vec![Artifact {
            file_name: file_name.into(),
            format,
            sha256,
            size_bytes: m.file_size_bytes,
            precision: precision.map(str::to_owned),
            quantization: quantization.map(str::to_owned),
        }],
        capabilities: m.task_capabilities.clone(),
        state: cfa4_ai_models::ModelState::Installed,
        vram_mib: None,
        behaviour: None,
        ram_mib: None,
    };
    record.validate().map_err(|e| bad("model record", &e))?;
    Ok(record)
}

fn not_found(id: &str) -> RuntimeError {
    RuntimeError::InvalidRequest(format!("unknown model id: {id}"))
}

/// A size-based estimate. Honest about being a heuristic: exact figures need the engine's own
/// assessment (F4), so the confidence is `Heuristic` and there is no VRAM figure without a device.
fn estimate(m: &ModelManifest, device: Option<&DeviceId>) -> ResourceEstimate {
    let bytes = m.file_size_bytes;
    let with_overhead = bytes.saturating_add(bytes / 100 * OVERHEAD_PERCENT);
    let mut warnings = vec!["size-based heuristic; the engine's own assessment replaces it once the model is loaded".to_string()];
    let vram = device.map(|_| with_overhead);
    if device.is_none() {
        warnings.push("no device given: no VRAM estimate".to_string());
    }
    ResourceEstimate {
        model_bytes: bytes,
        estimated_ram_bytes: Some(with_overhead),
        estimated_vram_bytes: vram,
        required_disk_bytes: 0,
        confidence: EstimateConfidence::Heuristic,
        warnings,
    }
}

#[async_trait]
impl ModelRegistry for LocalModelRegistry {
    async fn register_local(&self, manifest: ModelManifest) -> Result<ModelId, RuntimeError> {
        validate_registration(&manifest)?;
        let record = record_of(&manifest)?;
        let mut inner = self.lock();
        if inner.models.contains_key(&manifest.id) {
            return Err(RuntimeError::InvalidRequest(format!("model id already registered: {}", manifest.id)));
        }
        if inner.models.len() >= MAX_MODELS {
            return Err(RuntimeError::ResourceRejected("model registry is full".into()));
        }
        let id = manifest.id.clone();
        // The caller cannot pre-accept: acceptance is recorded only by `accept_license`.
        let mut manifest = manifest;
        manifest.accepted_license = false;
        manifest.sha256 = record.artifacts.first().map(|a| a.sha256.as_str().to_owned());
        inner.models.insert(id.clone(), Entry { manifest, record, hash: None });
        Ok(id)
    }

    async fn inspect(&self, model_id: &ModelId) -> Result<ModelStatus, RuntimeError> {
        let mut inner = self.lock();
        let Inner { models, acceptances } = &mut *inner;
        let e = models.get_mut(model_id).ok_or_else(|| not_found(model_id))?;
        Ok(Self::status_of(e, acceptances))
    }

    async fn assess(&self, model_id: &ModelId, device: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
        let inner = self.lock();
        let e = inner.models.get(model_id).ok_or_else(|| not_found(model_id))?;
        Ok(estimate(&e.manifest, device.as_ref()))
    }

    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
        let mut inner = self.lock();
        let Inner { models, acceptances } = &mut *inner;
        Ok(models.values_mut().map(|e| Self::status_of(e, acceptances)).collect())
    }

    async fn unregister(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        // Only the registry entry goes; the user's file is never touched.
        let mut inner = self.lock();
        let Inner { models, acceptances } = &mut *inner;
        let entry = models.remove(model_id).ok_or_else(|| not_found(model_id))?;
        // The acceptance goes with the registration; a later registration starts unaccepted.
        acceptances.revoke(&entry.record, Scope::Everywhere);
        Ok(())
    }
}

/// Whether a path names an existing regular file (helper for callers that pre-check).
pub fn is_regular_file(path: &Path) -> bool {
    std::fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
}

#[cfg(test)]
mod tests;

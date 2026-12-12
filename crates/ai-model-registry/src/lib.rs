// SPDX-License-Identifier: GPL-3.0-or-later
//! Local model registry (plan F3, `ModelRegistry` of `cfa4-ai-runtime-api`).
//!
//! Only user-supplied local files are registered. Nothing is downloaded and `source_uri` is
//! never opened. The state is derived from the file on every `inspect`: a missing file,
//! a changed size or hash and a pending licence are reported, in that order of severity.
//! A file's SHA-256 is cached per (size, modified time) so a large model is not re-hashed on
//! every call.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use async_trait::async_trait;
use cfa4_ai_runtime_api::{
    DeviceId, EstimateConfidence, ModelId, ModelManifest, ModelRegistry, ModelState, ModelStatus, ResourceEstimate, RuntimeError, sha256_file,
    validate_registration,
};

/// Most models one registry holds (hostile input cannot grow it without bound).
pub const MAX_MODELS: usize = 1024;

/// Extra memory a loaded model needs beyond its file, in percent (context, buffers). A heuristic.
const OVERHEAD_PERCENT: u64 = 20;

#[derive(Debug, Clone)]
struct Entry {
    manifest: ModelManifest,
    /// Cached hash with the (size, mtime) it was computed for.
    hash: Option<(u64, Option<SystemTime>, String)>,
}

/// In-memory registry. Persistence belongs to the job/model store and is not part of F3.
#[derive(Debug, Default)]
pub struct LocalModelRegistry {
    inner: Mutex<BTreeMap<ModelId, Entry>>,
}

impl LocalModelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<ModelId, Entry>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the user's licence acceptance. Called only by the user's own gesture (never by
    /// automation); the registry does not decide it.
    pub fn accept_license(&self, id: &str) -> Result<(), RuntimeError> {
        let mut map = self.lock();
        let e = map.get_mut(id).ok_or_else(|| not_found(id))?;
        e.manifest.accepted_license = true;
        Ok(())
    }

    fn status_of(entry: &mut Entry) -> ModelStatus {
        let state = Self::evaluate(entry);
        ModelStatus { manifest: entry.manifest.clone(), state, estimate: Some(estimate(&entry.manifest, None)), resident_devices: Vec::new(), last_error: None }
    }

    fn evaluate(entry: &mut Entry) -> ModelState {
        let m = &entry.manifest;
        let Ok(meta) = std::fs::metadata(&m.local_path) else {
            return ModelState::MissingFiles;
        };
        if !meta.is_file() || meta.len() != m.file_size_bytes {
            return ModelState::HashMismatch;
        }
        if let Some(expected) = m.sha256.clone() {
            let key = (meta.len(), meta.modified().ok());
            let actual = match &entry.hash {
                Some((size, mtime, h)) if (*size, *mtime) == key => h.clone(),
                _ => match sha256_file(&m.local_path) {
                    Ok(h) => {
                        entry.hash = Some((key.0, key.1, h.clone()));
                        h
                    }
                    Err(_) => return ModelState::MissingFiles,
                },
            };
            if !actual.eq_ignore_ascii_case(&expected) {
                return ModelState::HashMismatch;
            }
        }
        let m = &entry.manifest;
        if m.model_license.as_deref().is_none_or(str::is_empty) || !m.accepted_license { ModelState::LicensePending } else { ModelState::Ready }
    }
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
        let mut map = self.lock();
        if map.contains_key(&manifest.id) {
            return Err(RuntimeError::InvalidRequest(format!("model id already registered: {}", manifest.id)));
        }
        if map.len() >= MAX_MODELS {
            return Err(RuntimeError::ResourceRejected("model registry is full".into()));
        }
        let id = manifest.id.clone();
        map.insert(id.clone(), Entry { manifest, hash: None });
        Ok(id)
    }

    async fn inspect(&self, model_id: &ModelId) -> Result<ModelStatus, RuntimeError> {
        let mut map = self.lock();
        let e = map.get_mut(model_id).ok_or_else(|| not_found(model_id))?;
        Ok(Self::status_of(e))
    }

    async fn assess(&self, model_id: &ModelId, device: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
        let map = self.lock();
        let e = map.get(model_id).ok_or_else(|| not_found(model_id))?;
        Ok(estimate(&e.manifest, device.as_ref()))
    }

    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
        let mut map = self.lock();
        Ok(map.values_mut().map(Self::status_of).collect())
    }

    async fn unregister(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        // Only the registry entry goes; the user's file is never touched.
        self.lock().remove(model_id).map(|_| ()).ok_or_else(|| not_found(model_id))
    }
}

/// Whether a path names an existing regular file (helper for callers that pre-check).
pub fn is_regular_file(path: &Path) -> bool {
    std::fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
}

#[cfg(test)]
mod tests;

//! What the editor's Inference Runtime views show (CFA4-MODEL-RUNTIME-MANAGER-001 18. fejezet,
//! MR-13): the registry of runtimes and their evidence, the engine cache and the latest decisions
//! with how they ended. Read from the CFA4 database; nothing here plans, loads or approves.
//! Devices come from `/v1/hardware`.

use std::path::{Component, Path};

use cfa4_ai_runtime_api::{CompatibilityMatrixRow, RuntimeError, TechnologyManifest};
use cfa4_ai_store::{AiStore, DecisionOutcome, EngineCacheEntry, OutcomeStatus};
use serde_json::{Value, json};

use crate::onnx_jobs::database_error;

/// Decisions listed, newest first.
const DECISIONS: u32 = 50;
/// Matrix cells listed per technology version.
const MATRIX_ROWS: usize = 200;

fn matrix_row(row: &CompatibilityMatrixRow) -> Value {
    json!({
        "deviceId": row.device_id,
        "modelId": row.model_id,
        "quantization": row.quantization,
        "driverVersion": row.driver_version,
        "runtimeVersion": row.runtime_version,
        "status": row.status.as_str(),
        "validationLevel": row.validation_level.map(cfa4_ai_runtime_api::ValidationLevel::as_str),
        "approvedForAutoSelection": row.approved_for_auto_selection,
        "reason": row.reason,
    })
}

fn technology(manifest: &TechnologyManifest, matrix: &[CompatibilityMatrixRow]) -> Value {
    let d = &manifest.descriptor;
    json!({
        "id": d.id,
        "version": d.version,
        "buildId": d.build_id,
        "name": d.name,
        "backend": d.backend,
        "license": d.license,
        "securityStatus": manifest.security_status,
        "maintenanceStatus": manifest.maintenance_status,
        "blocker": d.blocker,
        "knownLimitations": d.known_limitations,
        "modelFormats": d.supported_model_formats,
        "precisions": d.supported_precisions,
        "matrix": matrix.iter().take(MATRIX_ROWS).map(matrix_row).collect::<Vec<_>>(),
    })
}

/// The artifact path stays on this side: the editor needs no file names.
fn cache_entry(e: &EngineCacheEntry) -> Value {
    json!({
        "key": e.key_sha256,
        "modelId": e.model_id,
        "providerId": e.provider_id,
        "deviceArch": e.device_arch,
        "runtimeVersion": e.runtime_version,
        "precision": e.precision,
        "profile": e.profile,
        "sizeBytes": e.size_bytes,
        "compileMs": e.compile_ms,
        "createdMs": e.created_ms,
        "lastUsedMs": e.last_used_ms,
        "state": e.state,
    })
}

fn outcome(o: &DecisionOutcome) -> Value {
    let status = match o.status {
        OutcomeStatus::Succeeded => "succeeded",
        OutcomeStatus::Failed => "failed",
        OutcomeStatus::Cancelled => "cancelled",
    };
    json!({
        "attempt": o.attempt,
        "status": status,
        "errorCode": o.failure_class,
        "device": o.device,
        "peakVramBytes": o.peak_vram_bytes,
        "peakRamBytes": o.peak_ram_bytes,
        "estimatedVramBytes": o.estimated_vram_bytes,
        "runMs": o.run_ms,
        "loadMs": o.load_ms,
        "fallback": o.fallback,
    })
}

/// Runtimes, technologies with their compatibility matrix, the cache and the latest decisions.
///
/// # Errors
/// When the database fails.
pub async fn overview(ai: &AiStore) -> Result<Value, RuntimeError> {
    let providers = ai.runtime_providers().await.map_err(database_error)?;
    let mut technologies = Vec::new();
    for manifest in ai.technology_manifests().await.map_err(database_error)? {
        let matrix = ai.compatibility_matrix(&manifest.descriptor.id, &manifest.descriptor.version).await.map_err(database_error)?;
        technologies.push(technology(&manifest, &matrix));
    }
    let entries = ai.engine_cache_entries().await.map_err(database_error)?;
    let total = ai.engine_cache_total_bytes().await.map_err(database_error)?;
    let mut decisions = Vec::new();
    for record in ai.recent_decision_records(DECISIONS).await.map_err(database_error)? {
        let outcomes = ai.decision_outcomes(&record.decision_id).await.map_err(database_error)?;
        decisions.push(json!({
            "decisionId": record.decision_id,
            "planId": record.plan_id,
            "backend": record.chosen_backend,
            "rejected": record.rejected_candidates,
            "rationale": record.rationale,
            "timestampMs": record.timestamp_ms,
            "inputs": record.inputs,
            "outcomes": outcomes.iter().map(outcome).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({
        "providers": providers,
        "technologies": technologies,
        "cache": {"totalBytes": total, "entries": entries.iter().map(cache_entry).collect::<Vec<_>>()},
        "decisions": decisions,
    }))
}

/// Removes the compiled file of a deleted row. Only a regular file inside a directory named after
/// the entry's key (the layout of the cache) is touched: a database row cannot name any other file.
fn remove_artifact(entry: &EngineCacheEntry) -> bool {
    let path = Path::new(&entry.artifact_path);
    let ours = path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
        && path.parent().and_then(Path::file_name).is_some_and(|d| d == entry.key_sha256.as_str());
    ours && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) && std::fs::remove_file(path).is_ok()
}

fn removed(entries: &[EngineCacheEntry]) -> Value {
    let files = entries.iter().filter(|e| remove_artifact(e)).count();
    json!({"removed": entries.len(), "filesRemoved": files})
}

/// Deletes one cache entry, the row first so that nothing loads it any more.
///
/// # Errors
/// When the entry does not exist or the database fails.
pub async fn delete_cache_entry(ai: &AiStore, key: &str) -> Result<Value, RuntimeError> {
    let entry = ai.engine_cache_entry(key).await.map_err(database_error)?;
    let entry = entry.ok_or_else(|| RuntimeError::InvalidRequest("no such cache entry".into()))?;
    if !ai.delete_engine_cache(key).await.map_err(database_error)? {
        return Err(RuntimeError::InvalidRequest("no such cache entry".into()));
    }
    Ok(removed(std::slice::from_ref(&entry)))
}

/// Brings the cache under `limit_bytes`, least recently used first.
///
/// # Errors
/// When the database fails.
pub async fn limit_cache(ai: &AiStore, limit_bytes: u64) -> Result<Value, RuntimeError> {
    let entries = ai.evict_engine_cache(limit_bytes).await.map_err(database_error)?;
    Ok(removed(&entries))
}

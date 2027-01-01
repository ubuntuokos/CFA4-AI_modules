//! Capability and Technology Registry persistence (CFA4-AMPERITE-INTEGRATION-001
//! FINAL 3.4, F2, plan §2.4, §12).
//!
//! The registry extends the existing AHTO contract in `cfa4-ai-runtime-api` and
//! lives in the existing `ai` schema of the PostgreSQL store — no parallel
//! registry, no second database engine. It never downloads or installs
//! anything: it records technologies the user installed or approved, their
//! concrete versions/builds, and validation evidence bound to concrete
//! hardware/driver/runtime/model combinations. Automatic selection is only
//! possible for an exact `ApprovedForAutoSelection` L6 record; build or device
//! evidence is never inherited by another version, build or device.

use std::collections::{BTreeMap, BTreeSet};

use cfa4_ai_runtime_api::{
    BackendKind, BlockerKind, BuildDependency, CompatibilityMatrixRow, ComponentRole, DriverAccessMode, GpuArchitecture, MaintenanceStatus, SecurityStatus,
    TechnologyBlocker, TechnologyManifest, TechnologyStatus, ValidationEvidence, ValidationLevel, validation_binding_error,
};
use cfa4_store::StoreError;
use cfa4_store::ext::{check_text, query_error};
use serde_json::Value;
use tokio_postgres::{Row, Transaction};

use crate::{AiStore, MAX_ROWS};

const MAX_LIST_ITEMS: usize = 128;
const MAX_LIST_ITEM_CHARS: usize = 512;
const MAX_DEPENDENCIES: usize = 64;
const MAX_NOTES: usize = 64;
const MAX_REASON_CHARS: usize = 1024;

const MANIFEST_COLS: &str = "technology_id, technology_version, name, build_id, backend_kind, backend_other_name, \
    supported_architectures, supported_model_formats, supported_quantizations, supported_tasks, supported_features, supported_precisions, \
    min_driver_version, min_runtime_version, supported_driver_access_modes, license, component_role, blocker_kind, blocker_reason, blocker_evidence, known_limitations, \
    project_url, attribution, source_commit, source_tag, integration_mode, security_status, maintenance_status";
const EVIDENCE_COLS: &str = "technology_id, technology_version, build_id, device_id, driver_version, runtime_version, \
    model_id, quantization, level, status, verified_at_ms, notes";

fn corrupt(id: &str, e: impl std::fmt::Display) -> StoreError {
    StoreError::Corrupt { id: id.to_owned(), detail: e.to_string() }
}

fn check_opt(field: &str, value: &Option<String>, min: usize, max: usize) -> Result<(), StoreError> {
    if let Some(v) = value {
        check_text(field, v, min, max)?;
    }
    Ok(())
}

fn check_list(field: &str, values: &[String], min: usize, max: usize) -> Result<(), StoreError> {
    if values.len() > MAX_LIST_ITEMS {
        return Err(StoreError::Query { detail: format!("{field} has more than {MAX_LIST_ITEMS} entries") });
    }
    for value in values {
        check_text(field, value, min, max)?;
    }
    Ok(())
}

fn check_optional_list(field: &str, values: &[String], max: usize) -> Result<(), StoreError> {
    check_list(field, values, 0, max)
}

fn backend_parts(backend: &BackendKind) -> (&'static str, Option<&str>) {
    match backend {
        BackendKind::Cpu => ("cpu", None),
        BackendKind::Cuda => ("cuda", None),
        BackendKind::Vulkan => ("vulkan", None),
        BackendKind::Rocm => ("rocm", None),
        BackendKind::Metal => ("metal", None),
        BackendKind::Other { name } => ("other", Some(name.as_str())),
    }
}

fn parse_backend(kind: &str, other: Option<String>) -> Result<BackendKind, String> {
    match kind {
        "cpu" => Ok(BackendKind::Cpu),
        "cuda" => Ok(BackendKind::Cuda),
        "vulkan" => Ok(BackendKind::Vulkan),
        "rocm" => Ok(BackendKind::Rocm),
        "metal" => Ok(BackendKind::Metal),
        "other" => other.map(|name| BackendKind::Other { name }).ok_or_else(|| "other backend needs its name".into()),
        other => Err(format!("unknown backend kind `{other}`")),
    }
}

fn driver_mode_text(mode: DriverAccessMode) -> &'static str {
    match mode {
        DriverAccessMode::Native => "native",
        DriverAccessMode::Virtual => "virtual",
        DriverAccessMode::Unknown => "unknown",
    }
}

fn component_role_text(role: ComponentRole) -> &'static str {
    match role {
        ComponentRole::Engine => "engine",
        ComponentRole::Library => "library",
        ComponentRole::CachePolicy => "cache_policy",
        ComponentRole::Reference => "reference",
    }
}

fn parse_component_role(value: &str) -> Option<ComponentRole> {
    match value {
        "engine" => Some(ComponentRole::Engine),
        "library" => Some(ComponentRole::Library),
        "cache_policy" => Some(ComponentRole::CachePolicy),
        "reference" => Some(ComponentRole::Reference),
        _ => None,
    }
}

fn blocker_kind_text(kind: BlockerKind) -> &'static str {
    match kind {
        BlockerKind::License => "license",
        BlockerKind::Security => "security",
        BlockerKind::Safety => "safety",
    }
}

fn parse_blocker_kind(value: &str) -> Option<BlockerKind> {
    match value {
        "license" => Some(BlockerKind::License),
        "security" => Some(BlockerKind::Security),
        "safety" => Some(BlockerKind::Safety),
        _ => None,
    }
}

fn parse_driver_mode(value: &str) -> Option<DriverAccessMode> {
    match value {
        "native" => Some(DriverAccessMode::Native),
        "virtual" => Some(DriverAccessMode::Virtual),
        "unknown" => Some(DriverAccessMode::Unknown),
        _ => None,
    }
}

fn validate_architecture(arch: &GpuArchitecture) -> Result<(), StoreError> {
    match arch {
        GpuArchitecture::AmdGcn { family } => check_text("GPU architecture family", family, 1, 128),
        GpuArchitecture::IntelXe { generation } => check_text("GPU architecture generation", generation, 1, 128),
        GpuArchitecture::Other { name } => check_text("GPU architecture name", name, 1, 128),
        GpuArchitecture::Unknown | GpuArchitecture::NvidiaSm { .. } => Ok(()),
    }
}

fn validate_manifest(manifest: &TechnologyManifest) -> Result<(), StoreError> {
    let d = &manifest.descriptor;
    check_text("technology id", &d.id, 1, 128)?;
    check_text("technology name", &d.name, 1, 128)?;
    check_text("technology version", &d.version, 1, 64)?;
    check_opt("build id", &d.build_id, 1, 128)?;
    if let BackendKind::Other { name } = &d.backend {
        check_text("backend name", name, 1, 128)?;
    }
    if d.supported_architectures.len() > 32 {
        return Err(StoreError::Query { detail: "a manifest has at most 32 supported architectures".into() });
    }
    for arch in &d.supported_architectures {
        validate_architecture(arch)?;
    }
    check_list("supported model format", &d.supported_model_formats, 1, 64)?;
    check_list("supported quantization", &d.supported_quantizations, 1, 64)?;
    check_list("supported task", &d.supported_tasks, 1, 128)?;
    check_list("supported feature", &d.supported_features, 1, 128)?;
    check_list("supported precision", &d.supported_precisions, 1, 64)?;
    if d.supported_driver_access_modes.len() > 4 {
        return Err(StoreError::Query { detail: "a manifest has at most 4 driver access modes".into() });
    }
    check_opt("minimum driver version", &d.min_driver_version, 1, 64)?;
    check_opt("minimum runtime version", &d.min_runtime_version, 1, 64)?;
    check_opt("license", &d.license, 1, 256)?;
    if let Some(blocker) = &d.blocker {
        check_text("blocker reason", &blocker.reason, 1, 1024)?;
        check_optional_list("blocker evidence", &blocker.evidence, MAX_LIST_ITEM_CHARS)?;
    }
    check_optional_list("known limitation", &d.known_limitations, MAX_LIST_ITEM_CHARS)?;
    if matches!(manifest.security_status, SecurityStatus::Blocked) && d.blocker.is_none() {
        return Err(StoreError::Query { detail: "security status `blocked` needs a blocker".into() });
    }
    check_text("project url", &manifest.project_url, 1, 2048)?;
    check_text("attribution", &manifest.attribution, 1, 2048)?;
    check_opt("source commit", &manifest.source_commit, 1, 128)?;
    check_opt("source tag", &manifest.source_tag, 1, 128)?;
    if manifest.dependencies.len() > MAX_DEPENDENCIES {
        return Err(StoreError::Query { detail: format!("a manifest has at most {MAX_DEPENDENCIES} build dependencies") });
    }
    let mut names = BTreeSet::new();
    for dependency in &manifest.dependencies {
        check_text("dependency name", &dependency.name, 1, 128)?;
        check_opt("dependency version", &dependency.version, 1, 128)?;
        check_opt("dependency license", &dependency.license, 1, 256)?;
        check_opt("dependency source url", &dependency.source_url, 1, 2048)?;
        if !names.insert(dependency.name.clone()) {
            return Err(StoreError::Query { detail: format!("duplicate build dependency `{}`", dependency.name) });
        }
    }
    Ok(())
}

fn validate_evidence(evidence: &ValidationEvidence) -> Result<(), StoreError> {
    check_text("technology id", &evidence.technology_id, 1, 128)?;
    check_text("technology version", &evidence.technology_version, 1, 64)?;
    check_opt("build id", &evidence.build_id, 1, 128)?;
    check_opt("device id", &evidence.device_id, 1, 256)?;
    check_opt("driver version", &evidence.driver_version, 1, 64)?;
    check_opt("runtime version", &evidence.runtime_version, 1, 64)?;
    check_opt("model id", &evidence.model_id, 1, 128)?;
    check_opt("quantization", &evidence.quantization, 1, 64)?;
    if evidence.notes.len() > MAX_NOTES {
        return Err(StoreError::Query { detail: format!("validation evidence has at most {MAX_NOTES} notes") });
    }
    for note in &evidence.notes {
        check_text("validation note", note, 0, MAX_LIST_ITEM_CHARS)?;
    }
    if let Some(ms) = evidence.verified_at_ms
        && (ms == 0 || i64::try_from(ms).is_err())
    {
        return Err(StoreError::Query { detail: "verified_at_ms must be a positive 64-bit signed timestamp".into() });
    }
    Ok(())
}

fn manifest_from_row(row: &Row) -> Result<TechnologyManifest, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt("ai.technology_manifest", e);
    let technology_id = row.try_get::<_, String>("technology_id").map_err(get)?;
    let technology_version = row.try_get::<_, String>("technology_version").map_err(get)?;
    let backend_kind: String = row.try_get("backend_kind").map_err(get)?;
    let backend_other_name: Option<String> = row.try_get("backend_other_name").map_err(get)?;
    let backend = parse_backend(&backend_kind, backend_other_name).map_err(|e| corrupt("ai.technology_manifest", e))?;
    let architecture_value: Value = row.try_get("supported_architectures").map_err(get)?;
    let supported_architectures: Vec<GpuArchitecture> = serde_json::from_value(architecture_value).map_err(|e| corrupt("ai.technology_manifest", e))?;
    let integration_text: String = row.try_get("integration_mode").map_err(get)?;
    let integration_mode = cfa4_ai_runtime_api::IntegrationMode::parse(&integration_text)
        .ok_or_else(|| corrupt("ai.technology_manifest", format!("unknown integration mode `{integration_text}`")))?;
    let security_text: String = row.try_get("security_status").map_err(get)?;
    let security_status =
        SecurityStatus::parse(&security_text).ok_or_else(|| corrupt("ai.technology_manifest", format!("unknown security status `{security_text}`")))?;
    let maintenance_text: String = row.try_get("maintenance_status").map_err(get)?;
    let maintenance_status = MaintenanceStatus::parse(&maintenance_text)
        .ok_or_else(|| corrupt("ai.technology_manifest", format!("unknown maintenance status `{maintenance_text}`")))?;
    Ok(TechnologyManifest {
        descriptor: cfa4_ai_runtime_api::TechnologyDescriptor {
            id: technology_id,
            name: row.try_get("name").map_err(get)?,
            version: technology_version,
            build_id: row.try_get("build_id").map_err(get)?,
            backend,
            supported_architectures,
            supported_model_formats: row.try_get("supported_model_formats").map_err(get)?,
            supported_quantizations: row.try_get("supported_quantizations").map_err(get)?,
            supported_tasks: row.try_get("supported_tasks").map_err(get)?,
            supported_features: row.try_get("supported_features").map_err(get)?,
            supported_precisions: row.try_get("supported_precisions").map_err(get)?,
            min_driver_version: row.try_get("min_driver_version").map_err(get)?,
            min_runtime_version: row.try_get("min_runtime_version").map_err(get)?,
            supported_driver_access_modes: {
                let modes: Vec<String> = row.try_get("supported_driver_access_modes").map_err(get)?;
                modes
                    .iter()
                    .map(|mode| parse_driver_mode(mode).ok_or_else(|| corrupt("ai.technology_manifest", format!("unknown driver access mode `{mode}`"))))
                    .collect::<Result<Vec<_>, StoreError>>()?
            },
            license: row.try_get("license").map_err(get)?,
            role: {
                let text: String = row.try_get("component_role").map_err(get)?;
                parse_component_role(&text).ok_or_else(|| corrupt("ai.technology_manifest", format!("unknown component role `{text}`")))?
            },
            blocker: {
                let kind: Option<String> = row.try_get("blocker_kind").map_err(get)?;
                let reason: Option<String> = row.try_get("blocker_reason").map_err(get)?;
                match (kind, reason) {
                    (Some(kind), Some(reason)) => Some(TechnologyBlocker {
                        kind: parse_blocker_kind(&kind).ok_or_else(|| corrupt("ai.technology_manifest", format!("unknown blocker kind `{kind}`")))?,
                        reason,
                        evidence: row.try_get("blocker_evidence").map_err(get)?,
                    }),
                    (None, None) => None,
                    _ => return Err(corrupt("ai.technology_manifest", "blocker kind and reason must be set together")),
                }
            },
            known_limitations: row.try_get("known_limitations").map_err(get)?,
            validation_evidence: Vec::new(),
        },
        project_url: row.try_get("project_url").map_err(get)?,
        attribution: row.try_get("attribution").map_err(get)?,
        source_commit: row.try_get("source_commit").map_err(get)?,
        source_tag: row.try_get("source_tag").map_err(get)?,
        dependencies: Vec::new(),
        integration_mode,
        security_status,
        maintenance_status,
    })
}

fn evidence_from_row(row: &Row) -> Result<ValidationEvidence, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt("ai.validation_evidence", e);
    let level_text: String = row.try_get("level").map_err(get)?;
    let level = ValidationLevel::parse(&level_text).ok_or_else(|| corrupt("ai.validation_evidence", format!("unknown validation level `{level_text}`")))?;
    let status_text: String = row.try_get("status").map_err(get)?;
    let status =
        TechnologyStatus::parse(&status_text).ok_or_else(|| corrupt("ai.validation_evidence", format!("unknown technology status `{status_text}`")))?;
    Ok(ValidationEvidence {
        technology_id: row.try_get("technology_id").map_err(get)?,
        technology_version: row.try_get("technology_version").map_err(get)?,
        build_id: row.try_get("build_id").map_err(get)?,
        device_id: row.try_get("device_id").map_err(get)?,
        driver_version: row.try_get("driver_version").map_err(get)?,
        runtime_version: row.try_get("runtime_version").map_err(get)?,
        model_id: row.try_get("model_id").map_err(get)?,
        quantization: row.try_get("quantization").map_err(get)?,
        level,
        status,
        verified_at_ms: match row.try_get::<_, Option<i64>>("verified_at_ms").map_err(get)? {
            Some(ms) => Some(u64::try_from(ms).map_err(|e| corrupt("ai.validation_evidence", e))?),
            None => None,
        },
        notes: row.try_get("notes").map_err(get)?,
    })
}

fn matrix_from_row(row: &Row) -> Result<CompatibilityMatrixRow, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt("ai.compatibility_matrix", e);
    let status_text: String = row.try_get("status").map_err(get)?;
    let status =
        TechnologyStatus::parse(&status_text).ok_or_else(|| corrupt("ai.compatibility_matrix", format!("unknown technology status `{status_text}`")))?;
    let level_text: Option<String> = row.try_get("validation_level").map_err(get)?;
    let validation_level = match level_text {
        Some(text) => Some(ValidationLevel::parse(&text).ok_or_else(|| corrupt("ai.compatibility_matrix", format!("unknown validation level `{text}`")))?),
        None => None,
    };
    let matched_json: Option<Value> = row.try_get("matched_evidence").map_err(get)?;
    let matched_evidence = match matched_json {
        Some(value) => Some(serde_json::from_value(value).map_err(|e| corrupt("ai.compatibility_matrix", e))?),
        None => None,
    };
    Ok(CompatibilityMatrixRow {
        technology_id: row.try_get("technology_id").map_err(get)?,
        technology_version: row.try_get("technology_version").map_err(get)?,
        build_id: row.try_get("build_id").map_err(get)?,
        device_id: row.try_get("device_id").map_err(get)?,
        driver_version: row.try_get("driver_version").map_err(get)?,
        runtime_version: row.try_get("runtime_version").map_err(get)?,
        model_id: row.try_get("model_id").map_err(get)?,
        quantization: row.try_get("quantization").map_err(get)?,
        status,
        validation_level,
        approved_for_auto_selection: row.try_get("approved_for_auto_selection").map_err(get)?,
        matched_evidence,
        reason: row.try_get("reason").map_err(get)?,
    })
}

fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn matrix_reason(blocked: bool, row: &CompatibilityMatrixRow) -> String {
    let reason = if blocked {
        let note = row.matched_evidence.as_ref().and_then(|e| e.notes.first()).map(String::as_str).unwrap_or("");
        if note.is_empty() { "blocked by validation evidence".to_owned() } else { format!("blocked: {note}") }
    } else if row.approved_for_auto_selection {
        "exact approved_for_auto_selection evidence at L6 stability for this version/build/device/driver/runtime/model".to_owned()
    } else {
        format!(
            "highest evidence is {} at {}; automatic selection needs approved_for_auto_selection at L6 stability",
            row.status.as_str(),
            row.validation_level.map(ValidationLevel::as_str).unwrap_or("unknown")
        )
    };
    truncate_chars(&reason, MAX_REASON_CHARS)
}

type MatrixKey = (Option<String>, String, Option<String>, Option<String>, Option<String>, Option<String>);

async fn refresh_compatibility_matrix(tx: &Transaction<'_>, technology_id: &str, technology_version: &str) -> Result<Vec<CompatibilityMatrixRow>, StoreError> {
    let manifest = tx
        .query_one(
            "SELECT security_status, blocker_reason FROM ai.technology_manifest WHERE technology_id = $1 AND technology_version = $2",
            &[&technology_id, &technology_version],
        )
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
    let security_status: String = manifest.try_get("security_status").map_err(cfa4_store::ext::postgres_error)?;
    let blocked_reason: Option<String> = manifest.try_get("blocker_reason").map_err(cfa4_store::ext::postgres_error)?;
    let manifest_block_reason = blocked_reason.or_else(|| (security_status == "blocked").then(|| "security status is blocked".to_owned()));
    let rows = tx
        .query(
            &format!("SELECT {EVIDENCE_COLS} FROM ai.validation_evidence WHERE technology_id = $1 AND technology_version = $2 ORDER BY id"),
            &[&technology_id, &technology_version],
        )
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
    let mut cells: BTreeMap<MatrixKey, Vec<ValidationEvidence>> = BTreeMap::new();
    for row in &rows {
        let evidence = evidence_from_row(row)?;
        let Some(device_id) = evidence.device_id.clone() else { continue };
        let key = (
            evidence.build_id.clone(),
            device_id,
            evidence.driver_version.clone(),
            evidence.runtime_version.clone(),
            evidence.model_id.clone(),
            evidence.quantization.clone(),
        );
        cells.entry(key).or_default().push(evidence);
    }
    let mut matrix = Vec::with_capacity(cells.len());
    for ((build_id, device_id, driver_version, runtime_version, model_id, quantization), candidates) in cells {
        let blocked = candidates.iter().filter(|e| e.status.is_blocked()).max_by_key(|e| e.level.rank()).cloned();
        let is_blocked = blocked.is_some() || manifest_block_reason.is_some();
        let best = match &blocked {
            Some(evidence) => evidence.clone(),
            None => candidates
                .iter()
                .max_by_key(|e| (e.status.rank(), e.level.rank()))
                .cloned()
                .ok_or_else(|| StoreError::Query { detail: "compatibility matrix cell has no evidence".into() })?,
        };
        let status = if is_blocked { TechnologyStatus::Blocked } else { best.status };
        let approved_for_auto_selection = !is_blocked
            && status == TechnologyStatus::ApprovedForAutoSelection
            && best.level.at_least(ValidationLevel::L6Stability)
            && validation_binding_error(&best).is_none();
        let mut row = CompatibilityMatrixRow {
            technology_id: technology_id.to_owned(),
            technology_version: technology_version.to_owned(),
            build_id,
            device_id,
            driver_version,
            runtime_version,
            model_id,
            quantization,
            status,
            validation_level: Some(best.level),
            approved_for_auto_selection,
            matched_evidence: Some(best),
            reason: String::new(),
        };
        row.reason = match &manifest_block_reason {
            Some(reason) => truncate_chars(&format!("manifest blocked: {reason}"), MAX_REASON_CHARS),
            None => matrix_reason(blocked.is_some(), &row),
        };
        matrix.push(row);
    }
    tx.execute("DELETE FROM ai.compatibility_matrix WHERE technology_id = $1 AND technology_version = $2", &[&technology_id, &technology_version])
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
    for row in &matrix {
        let matched = row.matched_evidence.as_ref().map(serde_json::to_value).transpose().map_err(query_error)?;
        tx.execute(
            "INSERT INTO ai.compatibility_matrix (technology_id, technology_version, build_id, device_id, driver_version, runtime_version, \
             model_id, quantization, status, validation_level, approved_for_auto_selection, matched_evidence, reason) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
            &[
                &row.technology_id,
                &row.technology_version,
                &row.build_id,
                &row.device_id,
                &row.driver_version,
                &row.runtime_version,
                &row.model_id,
                &row.quantization,
                &row.status.as_str(),
                &row.validation_level.map(ValidationLevel::as_str),
                &row.approved_for_auto_selection,
                &matched,
                &row.reason,
            ],
        )
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
    }
    Ok(matrix)
}

impl AiStore {
    /// Create or update one technology manifest (concrete technology version,
    /// optionally a concrete build). Existing validation evidence is kept:
    /// updating metadata never deletes or inherits validation proof.
    pub async fn put_technology_manifest(&self, manifest: &TechnologyManifest) -> Result<TechnologyManifest, StoreError> {
        validate_manifest(manifest)?;
        let d = &manifest.descriptor;
        let (backend_kind, backend_other_name) = backend_parts(&d.backend);
        let architectures = serde_json::to_value(&d.supported_architectures).map_err(query_error)?;
        let driver_modes: Vec<String> = d.supported_driver_access_modes.iter().map(|mode| driver_mode_text(*mode).to_owned()).collect();
        let integration_mode = manifest.integration_mode.as_str();
        let security_status = manifest.security_status.as_str();
        let maintenance_status = manifest.maintenance_status.as_str();
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        if !d.validation_evidence.is_empty() {
            let rows = tx
                .query(
                    &format!("SELECT {EVIDENCE_COLS} FROM ai.validation_evidence WHERE technology_id = $1 AND technology_version = $2 ORDER BY id"),
                    &[&d.id, &d.version],
                )
                .await
                .map_err(cfa4_store::ext::postgres_error)?;
            let stored = rows.iter().map(evidence_from_row).collect::<Result<Vec<_>, StoreError>>()?;
            if stored != d.validation_evidence {
                return Err(StoreError::Query {
                    detail: "a manifest cannot change or embed validation evidence; record each record with put_validation_evidence".into(),
                });
            }
        }
        if let Some(existing) = tx
            .query_opt("SELECT build_id FROM ai.technology_manifest WHERE technology_id = $1 AND technology_version = $2 FOR UPDATE", &[&d.id, &d.version])
            .await
            .map_err(cfa4_store::ext::postgres_error)?
        {
            let old_build: Option<String> = existing.try_get("build_id").map_err(cfa4_store::ext::postgres_error)?;
            if old_build != d.build_id {
                let has_evidence: bool = tx
                    .query_one(
                        "SELECT EXISTS (SELECT 1 FROM ai.validation_evidence WHERE technology_id = $1 AND technology_version = $2)",
                        &[&d.id, &d.version],
                    )
                    .await
                    .map_err(cfa4_store::ext::postgres_error)?
                    .try_get(0)
                    .map_err(cfa4_store::ext::postgres_error)?;
                if has_evidence {
                    return Err(StoreError::Query {
                        detail: "a manifest with validation evidence cannot change its build id; register a new version or build".into(),
                    });
                }
            }
        }
        let sql = "INSERT INTO ai.technology_manifest (technology_id, technology_version, name, build_id, backend_kind, backend_other_name, \
            supported_architectures, supported_model_formats, supported_tasks, supported_features, supported_precisions, \
            min_driver_version, min_runtime_version, supported_driver_access_modes, license, component_role, blocker_kind, blocker_reason, blocker_evidence, known_limitations, \
            project_url, attribution, source_commit, source_tag, integration_mode, security_status, maintenance_status, supported_quantizations) \
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28) \
            ON CONFLICT (technology_id, technology_version) DO UPDATE SET name = EXCLUDED.name, build_id = EXCLUDED.build_id, \
            backend_kind = EXCLUDED.backend_kind, backend_other_name = EXCLUDED.backend_other_name, \
            supported_architectures = EXCLUDED.supported_architectures, supported_model_formats = EXCLUDED.supported_model_formats, \
            supported_tasks = EXCLUDED.supported_tasks, supported_features = EXCLUDED.supported_features, \
            supported_precisions = EXCLUDED.supported_precisions, min_driver_version = EXCLUDED.min_driver_version, \
            min_runtime_version = EXCLUDED.min_runtime_version, supported_driver_access_modes = EXCLUDED.supported_driver_access_modes, \
            license = EXCLUDED.license, component_role = EXCLUDED.component_role, blocker_kind = EXCLUDED.blocker_kind, \
            blocker_reason = EXCLUDED.blocker_reason, blocker_evidence = EXCLUDED.blocker_evidence, known_limitations = EXCLUDED.known_limitations, \
            project_url = EXCLUDED.project_url, attribution = EXCLUDED.attribution, source_commit = EXCLUDED.source_commit, \
            source_tag = EXCLUDED.source_tag, integration_mode = EXCLUDED.integration_mode, security_status = EXCLUDED.security_status, \
            maintenance_status = EXCLUDED.maintenance_status, \
            supported_quantizations = EXCLUDED.supported_quantizations, updated_at = now()";
        tx.execute(
            sql,
            &[
                &d.id,
                &d.version,
                &d.name,
                &d.build_id,
                &backend_kind,
                &backend_other_name,
                &architectures,
                &d.supported_model_formats,
                &d.supported_tasks,
                &d.supported_features,
                &d.supported_precisions,
                &d.min_driver_version,
                &d.min_runtime_version,
                &driver_modes,
                &d.license,
                &component_role_text(d.role),
                &d.blocker.as_ref().map(|b| blocker_kind_text(b.kind)),
                &d.blocker.as_ref().map(|b| b.reason.as_str()),
                &d.blocker.as_ref().map(|b| b.evidence.clone()).unwrap_or_default(),
                &d.known_limitations,
                &manifest.project_url,
                &manifest.attribution,
                &manifest.source_commit,
                &manifest.source_tag,
                &integration_mode,
                &security_status,
                &maintenance_status,
                &d.supported_quantizations,
            ],
        )
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
        tx.execute("DELETE FROM ai.technology_dependency WHERE technology_id = $1 AND technology_version = $2", &[&d.id, &d.version])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        for dependency in &manifest.dependencies {
            tx.execute(
                "INSERT INTO ai.technology_dependency (technology_id, technology_version, name, version, license, source_url) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
                &[&d.id, &d.version, &dependency.name, &dependency.version, &dependency.license, &dependency.source_url],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        }
        refresh_compatibility_matrix(&tx, &d.id, &d.version).await?;
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        self.technology_manifest(&d.id, &d.version).await?.ok_or_else(|| corrupt("ai.technology_manifest", "manifest vanished after commit"))
    }

    /// One technology manifest with its dependencies and validation evidence.
    pub async fn technology_manifest(&self, technology_id: &str, technology_version: &str) -> Result<Option<TechnologyManifest>, StoreError> {
        check_text("technology id", technology_id, 1, 128)?;
        check_text("technology version", technology_version, 1, 64)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt(
                &format!("SELECT {MANIFEST_COLS} FROM ai.technology_manifest WHERE technology_id = $1 AND technology_version = $2"),
                &[&technology_id, &technology_version],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let Some(row) = row else { return Ok(None) };
        let mut manifest = manifest_from_row(&row)?;
        let dependencies = client
            .query(
                "SELECT name, version, license, source_url FROM ai.technology_dependency WHERE technology_id = $1 AND technology_version = $2 \
                 ORDER BY name",
                &[&technology_id, &technology_version],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        manifest.dependencies = dependencies
            .iter()
            .map(|row| {
                let get = |e: tokio_postgres::Error| corrupt("ai.technology_dependency", e);
                Ok(BuildDependency {
                    name: row.try_get("name").map_err(get)?,
                    version: row.try_get("version").map_err(get)?,
                    license: row.try_get("license").map_err(get)?,
                    source_url: row.try_get("source_url").map_err(get)?,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        manifest.descriptor.validation_evidence = self.validation_evidence(technology_id, technology_version).await?;
        Ok(Some(manifest))
    }

    /// All registered technology versions, ordered by id and version (at most 1000).
    pub async fn technology_manifests(&self) -> Result<Vec<TechnologyManifest>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT technology_id, technology_version FROM ai.technology_manifest ORDER BY technology_id, technology_version LIMIT $1", &[&MAX_ROWS])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let keys = rows
            .iter()
            .map(|row| {
                let get = |e: tokio_postgres::Error| corrupt("ai.technology_manifest", e);
                Ok((row.try_get::<_, String>("technology_id").map_err(get)?, row.try_get::<_, String>("technology_version").map_err(get)?))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        let mut manifests = Vec::with_capacity(keys.len());
        for (id, version) in keys {
            if let Some(manifest) = self.technology_manifest(&id, &version).await? {
                manifests.push(manifest);
            }
        }
        Ok(manifests)
    }

    /// Validation evidence of one technology version, oldest first (at most 1000).
    pub async fn validation_evidence(&self, technology_id: &str, technology_version: &str) -> Result<Vec<ValidationEvidence>, StoreError> {
        check_text("technology id", technology_id, 1, 128)?;
        check_text("technology version", technology_version, 1, 64)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                &format!(
                    "SELECT {EVIDENCE_COLS} FROM ai.validation_evidence WHERE technology_id = $1 AND technology_version = $2 \
                     ORDER BY id LIMIT $3"
                ),
                &[&technology_id, &technology_version, &MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(evidence_from_row).collect()
    }

    /// Record one concrete validation evidence record and refresh the
    /// technology version's compatibility matrix in the same transaction.
    ///
    /// The mandatory lifecycle chain (plan §2.4) is enforced per exact
    /// version/build/device/driver/runtime/model/quantization context: a new
    /// context starts at `Discovered` (or `Blocked`), each status follows the
    /// previous one step, `Blocked` may follow any status and is terminal for
    /// that context. A different version, build or device never inherits
    /// evidence. Returns the matrix cell for device-bound evidence.
    pub async fn put_validation_evidence(&self, evidence: &ValidationEvidence) -> Result<Option<CompatibilityMatrixRow>, StoreError> {
        validate_evidence(evidence)?;
        if let Some(reason) = validation_binding_error(evidence) {
            return Err(StoreError::Query { detail: reason });
        }
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(cfa4_store::ext::postgres_error)?;
        let row = tx
            .query_opt(
                "SELECT build_id FROM ai.technology_manifest WHERE technology_id = $1 AND technology_version = $2 FOR UPDATE",
                &[&evidence.technology_id, &evidence.technology_version],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let Some(row) = row else {
            return Err(StoreError::Query {
                detail: format!("unknown technology manifest `{}` version `{}`", evidence.technology_id, evidence.technology_version),
            });
        };
        let manifest_build: Option<String> = row.try_get("build_id").map_err(cfa4_store::ext::postgres_error)?;
        match (&manifest_build, &evidence.build_id) {
            (Some(manifest_build), Some(evidence_build)) if manifest_build != evidence_build => {
                return Err(StoreError::Query {
                    detail: format!("validation evidence is bound to build `{evidence_build}`, the manifest to build `{manifest_build}`"),
                });
            }
            (Some(manifest_build), None) if !evidence.status.is_blocked() => {
                return Err(StoreError::Query { detail: format!("validation evidence for a manifest build `{manifest_build}` needs that build id") });
            }
            _ => {}
        }
        let current_rows = tx
            .query(
                "SELECT status, level FROM ai.validation_evidence WHERE technology_id = $1 AND technology_version = $2 \
                 AND build_id IS NOT DISTINCT FROM $3 AND device_id IS NOT DISTINCT FROM $4 AND driver_version IS NOT DISTINCT FROM $5 \
                 AND runtime_version IS NOT DISTINCT FROM $6 AND model_id IS NOT DISTINCT FROM $7 AND quantization IS NOT DISTINCT FROM $8",
                &[
                    &evidence.technology_id,
                    &evidence.technology_version,
                    &evidence.build_id,
                    &evidence.device_id,
                    &evidence.driver_version,
                    &evidence.runtime_version,
                    &evidence.model_id,
                    &evidence.quantization,
                ],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        let mut blocked = false;
        let mut current: Option<(TechnologyStatus, ValidationLevel)> = None;
        for row in &current_rows {
            let status_text: String = row.try_get("status").map_err(cfa4_store::ext::postgres_error)?;
            let level_text: String = row.try_get("level").map_err(cfa4_store::ext::postgres_error)?;
            let status = TechnologyStatus::parse(&status_text).ok_or_else(|| corrupt("ai.validation_evidence", format!("unknown status `{status_text}`")))?;
            let level =
                ValidationLevel::parse(&level_text).ok_or_else(|| corrupt("ai.validation_evidence", format!("unknown validation level `{level_text}`")))?;
            if status.is_blocked() {
                blocked = true;
            } else if current.as_ref().is_none_or(|(best, _)| status.rank() > best.rank()) {
                current = Some((status, level));
            }
        }
        if blocked {
            if !evidence.status.is_blocked() {
                return Err(StoreError::Query { detail: format!("status `{}` cannot follow a blocked validation context", evidence.status.as_str()) });
            }
        } else if !evidence.status.is_blocked() {
            match current {
                None => {
                    if evidence.status != TechnologyStatus::Discovered {
                        return Err(StoreError::Query {
                            detail: format!("a new validation context starts at `discovered`, not `{}`", evidence.status.as_str()),
                        });
                    }
                }
                Some((current_status, current_level)) if current_status == evidence.status => {
                    if evidence.level.rank() < current_level.rank() {
                        return Err(StoreError::Query {
                            detail: format!(
                                "validation level `{}` is weaker than the recorded `{}` for `{}`",
                                evidence.level.as_str(),
                                current_level.as_str(),
                                current_status.as_str()
                            ),
                        });
                    }
                }
                Some((current_status, _)) => {
                    if !current_status.can_follow(evidence.status) {
                        return Err(StoreError::Query {
                            detail: format!(
                                "status `{}` may not follow `{}` in the mandatory lifecycle chain",
                                evidence.status.as_str(),
                                current_status.as_str()
                            ),
                        });
                    }
                }
            }
        }
        let verified_ms = evidence.verified_at_ms.map(|ms| ms as i64);
        tx.execute(
            "INSERT INTO ai.validation_evidence (technology_id, technology_version, build_id, device_id, driver_version, runtime_version, \
             model_id, quantization, level, status, verified_at_ms, notes) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
             ON CONFLICT DO NOTHING",
            &[
                &evidence.technology_id,
                &evidence.technology_version,
                &evidence.build_id,
                &evidence.device_id,
                &evidence.driver_version,
                &evidence.runtime_version,
                &evidence.model_id,
                &evidence.quantization,
                &evidence.level.as_str(),
                &evidence.status.as_str(),
                &verified_ms,
                &evidence.notes,
            ],
        )
        .await
        .map_err(cfa4_store::ext::postgres_error)?;
        let matrix = refresh_compatibility_matrix(&tx, &evidence.technology_id, &evidence.technology_version).await?;
        tx.commit().await.map_err(cfa4_store::ext::postgres_error)?;
        Ok(evidence.device_id.as_ref().and_then(|_| {
            matrix.into_iter().find(|row| {
                row.build_id == evidence.build_id
                    && row.device_id == evidence.device_id.clone().unwrap_or_default()
                    && row.driver_version == evidence.driver_version
                    && row.runtime_version == evidence.runtime_version
                    && row.model_id == evidence.model_id
                    && row.quantization == evidence.quantization
            })
        }))
    }

    /// The persisted compatibility matrix of one technology version, one cell
    /// per concrete version/build/device/driver/runtime/model/quantization context.
    pub async fn compatibility_matrix(&self, technology_id: &str, technology_version: &str) -> Result<Vec<CompatibilityMatrixRow>, StoreError> {
        check_text("technology id", technology_id, 1, 128)?;
        check_text("technology version", technology_version, 1, 64)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT technology_id, technology_version, build_id, device_id, driver_version, runtime_version, model_id, quantization, \
                 status, validation_level, approved_for_auto_selection, matched_evidence, reason FROM ai.compatibility_matrix \
                 WHERE technology_id = $1 AND technology_version = $2 ORDER BY device_id, build_id NULLS FIRST, driver_version NULLS FIRST, \
                 runtime_version NULLS FIRST, model_id NULLS FIRST, quantization NULLS FIRST LIMIT $3",
                &[&technology_id, &technology_version, &MAX_ROWS],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter().map(matrix_from_row).collect()
    }
}

impl AiStore {
    /// Record the vendor runtimes a hardware probe found (MR-16): a manifest per runtime version, kept as it is when it
    /// already exists (a curated manifest is never overwritten by a probe), and one `Discovered` evidence record per
    /// device, skipped when that device and driver were recorded before. Returns the number of rows written
    /// (manifests plus evidence). Probes validate nothing: see [`cfa4_ai_runtime_api::discovered_runtimes`].
    pub async fn record_discovered_runtimes(&self, devices: &[cfa4_ai_runtime_api::DeviceProfile]) -> Result<usize, StoreError> {
        let mut written = 0;
        for runtime in cfa4_ai_runtime_api::discovered_runtimes(devices) {
            let d = &runtime.manifest.descriptor;
            if self.technology_manifest(&d.id, &d.version).await?.is_none() {
                self.put_technology_manifest(&runtime.manifest).await?;
                written += 1;
            }
            let known = self.validation_evidence(&d.id, &d.version).await?;
            for evidence in &runtime.evidence {
                if known
                    .iter()
                    .any(|e| e.device_id == evidence.device_id && e.driver_version == evidence.driver_version && e.runtime_version == evidence.runtime_version)
                {
                    continue;
                }
                self.put_validation_evidence(evidence).await?;
                written += 1;
            }
        }
        Ok(written)
    }
}

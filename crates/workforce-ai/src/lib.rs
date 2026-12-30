// SPDX-License-Identifier: GPL-3.0-or-later
//! Registry projector (N2, CFA4-AI-ORCHESTRATION-IGAZITAS-001).
//!
//! An installed SDK worker manifest says what a worker *can do* (capability id, languages, resources). It says
//! nothing about what the orchestrator may *let it do*. That part is CFA4-owned and lives in a separate
//! supplement file (`cfa4.workforce-supplement/v1`): authority scope, forbidden authority, anti-capabilities,
//! approval and sandbox profile. [`project`] joins the two into a [`WorkforceRoleManifest`].
//!
//! Rules that never bend:
//! - The supplement pins the SHA-256 of the exact worker manifest text it was written for. Any change to the
//!   worker manifest invalidates the projection ([`ProjectError::WorkerManifestChanged`]); there is no silent
//!   re-trust of a changed manifest.
//! - A projection never claims more than it knows: `evidence_state` is `PENDING` and `health` is `unknown` until
//!   the snapshot providers (N4) report real evidence and health.
//! - The capability must be in the CFA4 capability map; an unknown id is refused (no invented aliases).
//! - Languages come from the worker manifest only, lower-cased and limited to the supported codes; a tag outside
//!   the supported list is dropped, never widened.

pub mod ai_job;
pub mod snapshots;
pub mod task_job;

use std::collections::BTreeSet;

use cfa4_ai_model_registry::manifest::{WorkerManifest, parse};
use cfa4_workforce::{EvidenceState, Health, ROLE_KIND, ResourceProfile, WorkforceError, WorkforceRoleManifest, is_supported_language, sha256_hex};
use serde::Deserialize;

/// Supplement document kind.
pub const SUPPLEMENT_KIND: &str = "cfa4.workforce-supplement/v1";
/// Largest supplement or capability map text read.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// The packaged capability map (N1).
pub const CAPABILITY_MAP: &str = include_str!("../../../docs/ai/capability-map.toml");

const MIB: u64 = 1024 * 1024;
const DEFAULT_CPU_MILLI: u64 = 1000;

/// Why a projection was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProjectError {
    #[error("{0} is larger than {MAX_TEXT_BYTES} bytes")]
    TooLarge(&'static str),
    #[error("worker manifest: {0}")]
    WorkerManifest(String),
    #[error("supplement: {0}")]
    Supplement(String),
    #[error("capability map: {0}")]
    CapabilityMap(String),
    #[error("the worker manifest changed since the supplement was written (pinned {pinned}, found {found})")]
    WorkerManifestChanged { pinned: String, found: String },
    #[error("capability {0} is not in the CFA4 capability map")]
    UnknownCapability(String),
    #[error("worker manifest has no usable resource path: {0}")]
    Resources(&'static str),
    #[error("role manifest refused: {0}")]
    Role(String),
}

/// The CFA4-owned side of a role: what the orchestrator may let the worker do.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Supplement {
    pub kind: String,
    /// SHA-256 (lower-case hex) of the exact worker manifest text this supplement was written for.
    pub worker_manifest_sha256: String,
    pub provider_id: String,
    pub domains: Vec<String>,
    #[serde(default)]
    pub anti_capabilities: Vec<String>,
    pub authority_scope: Vec<String>,
    pub forbidden_authority: Vec<String>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub durability: String,
    pub latency_class: String,
    pub network_policy: String,
    pub sandbox_profile: String,
    pub approval_policy: String,
    #[serde(default)]
    pub cpu_milli: Option<u64>,
    #[serde(default)]
    pub fallbacks: Vec<String>,
    #[serde(default)]
    pub agent_manifest_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CapabilityMap {
    #[serde(default)]
    capability: Vec<MapEntry>,
}

#[derive(Debug, Deserialize)]
struct MapEntry {
    id: String,
    #[serde(default)]
    #[allow(dead_code)]
    aliases: Vec<String>,
}

/// The first alias of a canonical capability id in the packaged map: the lower-case name `AiJobSpec` accepts.
pub(crate) fn first_alias(id: &str) -> Option<String> {
    let map: CapabilityMap = toml::from_str(CAPABILITY_MAP).ok()?;
    map.capability.iter().find(|entry| entry.id == id).and_then(|entry| entry.aliases.first().cloned())
}

fn bounded(what: &'static str, text: &str) -> Result<(), ProjectError> {
    if text.len() > MAX_TEXT_BYTES { Err(ProjectError::TooLarge(what)) } else { Ok(()) }
}

/// Projects one installed worker manifest and its supplement into a role manifest.
///
/// `capability_map` is normally [`CAPABILITY_MAP`]; it is a parameter so a test can use a smaller map.
pub fn project(worker_manifest_text: &str, supplement_text: &str, capability_map: &str) -> Result<WorkforceRoleManifest, ProjectError> {
    bounded("worker manifest", worker_manifest_text)?;
    bounded("supplement", supplement_text)?;
    bounded("capability map", capability_map)?;

    let supplement: Supplement = toml::from_str(supplement_text).map_err(|e| ProjectError::Supplement(e.message().to_owned()))?;
    if supplement.kind != SUPPLEMENT_KIND {
        return Err(ProjectError::Supplement(format!("unknown kind {}", supplement.kind)));
    }
    let found = sha256_hex(worker_manifest_text.as_bytes());
    if supplement.worker_manifest_sha256 != found {
        return Err(ProjectError::WorkerManifestChanged { pinned: supplement.worker_manifest_sha256, found });
    }
    let worker = parse(worker_manifest_text).map_err(ProjectError::WorkerManifest)?;

    let map: CapabilityMap = toml::from_str(capability_map).map_err(|e| ProjectError::CapabilityMap(e.message().to_owned()))?;
    let entry =
        map.capability.iter().find(|entry| entry.id == worker.capability.id).ok_or_else(|| ProjectError::UnknownCapability(worker.capability.id.clone()))?;
    let (ram_bytes, vram_bytes, gpu) = reference_resources(&worker)?;

    let role = WorkforceRoleManifest {
        kind: ROLE_KIND.to_owned(),
        provider_id: supplement.provider_id,
        version: worker.capability.version.clone(),
        domains: supplement.domains,
        capabilities: vec![entry.id.clone()],
        languages: supported_languages(&worker),
        anti_capabilities: supplement.anti_capabilities,
        authority_scope: supplement.authority_scope,
        forbidden_authority: supplement.forbidden_authority,
        inputs: supplement.inputs,
        outputs: supplement.outputs,
        resource_profile: ResourceProfile { cpu_milli: supplement.cpu_milli.unwrap_or(DEFAULT_CPU_MILLI), ram_bytes, gpu, vram_bytes },
        durability: supplement.durability,
        latency_class: supplement.latency_class,
        local_only: true,
        network_policy: supplement.network_policy,
        sandbox_profile: supplement.sandbox_profile,
        approval_policy: supplement.approval_policy,
        fallbacks: supplement.fallbacks,
        evidence_state: EvidenceState::Pending,
        health: Health::Unknown,
        agent_manifest_id: supplement.agent_manifest_id,
        skills: Vec::new(),
    };
    role.validate().map_err(|e: WorkforceError| ProjectError::Role(e.to_string()))?;
    Ok(role)
}

/// Lower-cased language tags of the worker that are in the supported list, sorted and unique.
fn supported_languages(worker: &WorkerManifest) -> Vec<String> {
    let tags: BTreeSet<String> =
        worker.capability.languages.iter().flatten().map(|tag| tag.to_ascii_lowercase()).filter(|tag| is_supported_language(tag)).collect();
    tags.into_iter().collect()
}

/// RAM, VRAM and GPU use of the reference path (the first path marked `reference`, else the first path).
fn reference_resources(worker: &WorkerManifest) -> Result<(u64, u64, bool), ProjectError> {
    let path = worker
        .paths
        .iter()
        .find(|path| path.get("reference").and_then(toml::Value::as_bool) == Some(true))
        .or_else(|| worker.paths.first())
        .ok_or(ProjectError::Resources("no [[paths]] entry"))?;
    let ram_mb = path
        .get("ram_mb")
        .and_then(toml::Value::as_integer)
        .and_then(|v| u64::try_from(v).ok())
        .ok_or(ProjectError::Resources("ram_mb is not a non-negative integer"))?;
    let vram_mb = match path.get("vram_mb") {
        Some(toml::Value::Integer(v)) => u64::try_from(*v).map_err(|_| ProjectError::Resources("vram_mb is negative"))?,
        Some(toml::Value::Table(table)) => table.values().filter_map(toml::Value::as_integer).filter_map(|v| u64::try_from(v).ok()).max().unwrap_or(0),
        _ => return Err(ProjectError::Resources("vram_mb is missing")),
    };
    let ram_bytes = ram_mb.checked_mul(MIB).ok_or(ProjectError::Resources("ram_mb overflows"))?;
    let vram_bytes = vram_mb.checked_mul(MIB).ok_or(ProjectError::Resources("vram_mb overflows"))?;
    let gpu = path.get("provider").and_then(toml::Value::as_str).is_some_and(|provider| provider != "cpu");
    Ok((ram_bytes, vram_bytes, gpu))
}

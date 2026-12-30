//! TOML Workforce Registry (`cfa4.workforce-role/v1`). References `AgentManifest`
//! ids; it does not copy or replace `cfa4-ai-jobs` manifests.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::WorkforceError;
use crate::limits::{MAX_ID_CHARS, MAX_LIST, MAX_MANIFEST_BYTES};
use crate::scan::{is_id, reject_injection};
use crate::snapshot::RoutingCandidate;

/// Kind string of a workforce role manifest.
pub const ROLE_KIND: &str = "cfa4.workforce-role/v1";

/// Authorities a workforce role must never claim.
pub const FORBIDDEN_AUTHORITIES: &[&str] = &[
    "approve",
    "human_only",
    "model_select",
    "model_download",
    "license_accept",
    "resource_allocate",
    "media_backend_select",
    "db_write",
    "shell",
    "project_mutate_direct",
    "kill_switch",
];

/// Evidence state of a registered role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceState {
    Verified,
    Pending,
    Blocked,
    Failed,
}

/// Runtime health of a registered role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Unknown,
    Healthy,
    Degraded,
    Unavailable,
}

/// CPU/RAM/GPU/VRAM profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceProfile {
    pub cpu_milli: u64,
    pub ram_bytes: u64,
    #[serde(default)]
    pub gpu: bool,
    #[serde(default)]
    pub vram_bytes: u64,
}

/// Versioned workforce role / capability manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkforceRoleManifest {
    pub kind: String,
    pub provider_id: String,
    pub version: String,
    pub domains: Vec<String>,
    pub capabilities: Vec<String>,
    /// Languages the candidate serves (supported codes, N8). Missing or empty means the candidate is
    /// language-independent: the language filter does not exclude it (FINAL 1.3 decision 12). A listed
    /// language set must contain every requested language; there is no silent fallback to English.
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub anti_capabilities: Vec<String>,
    pub authority_scope: Vec<String>,
    pub forbidden_authority: Vec<String>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub resource_profile: ResourceProfile,
    pub durability: String,
    pub latency_class: String,
    pub local_only: bool,
    pub network_policy: String,
    pub sandbox_profile: String,
    pub approval_policy: String,
    #[serde(default)]
    pub fallbacks: Vec<String>,
    pub evidence_state: EvidenceState,
    pub health: Health,
    /// Optional reference to a `cfa4-ai-jobs` `AgentManifest` role id.
    #[serde(default)]
    pub agent_manifest_id: Option<String>,
    /// Agent skills this role is allowed to use (FINAL 1.3, 6.4). An allow-list, never an obligation:
    /// missing or empty keeps the earlier behaviour and stays out of the serialized form. Holds no skill text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<RoleSkill>,
}

/// One allowed skill: `skill_id` is the full lowercase 64-hex `input_sha256` (no prefixes).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleSkill {
    pub skill_id: String,
    pub input_sha256: String,
}

/// True for a full lowercase hexadecimal SHA-256.
pub fn is_full_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl WorkforceRoleManifest {
    /// Parses a TOML manifest with a size bound.
    pub fn from_toml(text: &str) -> Result<Self, WorkforceError> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        if text.trim().is_empty() {
            return Err(WorkforceError::Truncated);
        }
        let manifest: Self = toml::from_str(text).map_err(|e| {
            let msg = e.message().to_owned();
            if msg.contains("unknown field") {
                WorkforceError::UnknownField(msg)
            } else if e.span().is_none() && text.ends_with('=') {
                WorkforceError::Truncated
            } else {
                WorkforceError::Parse(msg)
            }
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validates required fields, authorities, capability overlap and injection.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        if self.kind != ROLE_KIND {
            return Err(WorkforceError::Version(self.kind.clone()));
        }
        check_id("provider_id", &self.provider_id)?;
        check_id("version", &self.version)?;
        check_list("domains", &self.domains, true)?;
        check_list("capabilities", &self.capabilities, true)?;
        check_list("anti_capabilities", &self.anti_capabilities, false)?;
        check_list("languages", &self.languages, false)?;
        let mut seen_languages = HashSet::new();
        for language in &self.languages {
            if !crate::language::is_supported_language(language) || !seen_languages.insert(language.as_str()) {
                return Err(WorkforceError::Field("languages"));
            }
        }
        if self.skills.len() > MAX_LIST {
            return Err(WorkforceError::Limit("skills"));
        }
        let mut seen_skills = HashSet::new();
        for skill in &self.skills {
            if !is_full_sha256(&skill.input_sha256) || skill.skill_id != skill.input_sha256 || !seen_skills.insert(skill.input_sha256.as_str()) {
                return Err(WorkforceError::Field("skills"));
            }
        }
        check_list("authority_scope", &self.authority_scope, true)?;
        check_list("forbidden_authority", &self.forbidden_authority, true)?;
        check_list("inputs", &self.inputs, true)?;
        check_list("outputs", &self.outputs, true)?;
        check_id("durability", &self.durability)?;
        check_id("latency_class", &self.latency_class)?;
        check_id("network_policy", &self.network_policy)?;
        check_id("sandbox_profile", &self.sandbox_profile)?;
        check_id("approval_policy", &self.approval_policy)?;
        check_list("fallbacks", &self.fallbacks, false)?;
        if !self.local_only {
            return Err(WorkforceError::Field("local_only"));
        }
        if let Some(manifest) = &self.agent_manifest_id {
            check_id("agent_manifest_id", manifest)?;
        }
        if self.resource_profile.cpu_milli == 0 || self.resource_profile.ram_bytes == 0 {
            return Err(WorkforceError::Limit("resource_profile"));
        }
        let mut caps = HashSet::new();
        for cap in &self.capabilities {
            if !caps.insert(cap.as_str()) {
                return Err(WorkforceError::Field("capabilities"));
            }
        }
        for anti in &self.anti_capabilities {
            if caps.contains(anti.as_str()) {
                return Err(WorkforceError::CapabilityOverlap(anti.clone()));
            }
        }
        for authority in &self.authority_scope {
            if FORBIDDEN_AUTHORITIES.contains(&authority.as_str()) {
                return Err(WorkforceError::ForbiddenAuthority(authority.clone()));
            }
            if self.forbidden_authority.iter().any(|item| item == authority) {
                return Err(WorkforceError::ForbiddenAuthority(authority.clone()));
            }
        }
        for required in ["approve", "human_only", "model_select", "resource_allocate", "media_backend_select"] {
            if !self.forbidden_authority.iter().any(|item| item == required) {
                return Err(WorkforceError::Field("forbidden_authority"));
            }
        }
        Ok(())
    }
}

fn check_list(field: &'static str, items: &[String], required: bool) -> Result<(), WorkforceError> {
    if required && items.is_empty() {
        return Err(WorkforceError::Field(field));
    }
    if items.len() > MAX_LIST {
        return Err(WorkforceError::Limit(field));
    }
    for item in items {
        check_id(field, item)?;
    }
    Ok(())
}

fn check_id(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if !is_id(value) || value.len() > MAX_ID_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}

/// In-memory Workforce Registry of routable candidates. Not a durable store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkforceRegistry {
    candidates: Vec<RoutingCandidate>,
}

impl WorkforceRegistry {
    /// Empty registry.
    pub fn new() -> Self {
        Self { candidates: Vec::new() }
    }

    /// Inserts a validated candidate. Duplicate ids are refused.
    pub fn insert(&mut self, candidate: RoutingCandidate) -> Result<(), WorkforceError> {
        check_id("candidate_id", &candidate.candidate_id)?;
        candidate.manifest.validate()?;
        if self.candidates.iter().any(|item| item.candidate_id == candidate.candidate_id) {
            return Err(WorkforceError::DuplicateId(candidate.candidate_id));
        }
        if self.candidates.len() >= MAX_LIST {
            return Err(WorkforceError::Limit("registry"));
        }
        self.candidates.push(candidate);
        Ok(())
    }

    /// Registered candidates in insertion order.
    pub fn candidates(&self) -> &[RoutingCandidate] {
        &self.candidates
    }

    /// Candidates whose manifest declares `domain`.
    pub fn candidates_for_domain(&self, domain: &str) -> Vec<RoutingCandidate> {
        self.candidates.iter().filter(|item| item.manifest.domains.iter().any(|d| d == domain)).cloned().collect()
    }
}

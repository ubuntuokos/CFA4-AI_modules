//! Adatmodellek az ADR front matter-hez és a validátor eredményéhez.

use serde::{Deserialize, Serialize};

/// Az ADR státuszok (sablon + migrált "legacy").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    Proposed,
    Accepted,
    Rejected,
    Deprecated,
    Superseded,
    #[serde(rename = "legacy")]
    Legacy,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Proposed => "PROPOSED",
            Status::Accepted => "ACCEPTED",
            Status::Rejected => "REJECTED",
            Status::Deprecated => "DEPRECATED",
            Status::Superseded => "SUPERSEDED",
            Status::Legacy => "legacy",
        }
    }

    pub fn is_valid(s: &str) -> bool {
        matches!(s, "PROPOSED" | "ACCEPTED" | "REJECTED" | "DEPRECATED" | "SUPERSEDED" | "legacy")
    }
}

/// Az érvényes kategóriák (16).
pub const CATEGORIES: &[&str] = &["CORE", "DEV", "AI", "RT", "GPU", "ML", "MEM", "MEDIA", "CODEC", "SEARCH", "UI", "DATA", "SEC", "EXT", "OPS", "TEST"];

pub fn is_valid_category(s: &str) -> bool {
    CATEGORIES.contains(&s)
}

/// Az ADR front matter (YAML).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AdrFrontMatter {
    pub id: Option<String>,
    pub title: Option<String>,
    pub category: Option<String>,
    pub version: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub last_reviewed: Option<String>,
    pub owner: Option<String>,
    pub decision_maker: Option<String>,
    #[serde(default)]
    pub modules: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub supersedes: Vec<String>,
    pub superseded_by: Option<String>,
    #[serde(default)]
    pub related_adrs: Vec<String>,
    #[serde(default)]
    pub plans: Vec<String>,
    #[serde(default)]
    pub technologies: Vec<String>,
    #[serde(default)]
    pub scope_keys: Vec<String>,
    #[serde(default)]
    pub security_tags: Vec<String>,
    pub offline_requirement: Option<String>,
    pub approval_event_id: Option<String>,
    #[serde(default)]
    pub legacy: bool,
    // migrált ADR-ek extra mezői
    pub legacy_status_text: Option<String>,
    pub source_repo: Option<String>,
    pub source_path: Option<String>,
    pub content_hash: Option<String>,
}

impl AdrFrontMatter {
    /// A 21 kötelező (core) mező listája.
    pub const CORE_FIELDS: &'static [&'static str] = &[
        "id",
        "title",
        "category",
        "version",
        "status",
        "created",
        "last_reviewed",
        "owner",
        "decision_maker",
        "modules",
        "depends_on",
        "supersedes",
        "superseded_by",
        "related_adrs",
        "plans",
        "technologies",
        "scope_keys",
        "security_tags",
        "offline_requirement",
        "approval_event_id",
        "legacy",
    ];
}

/// Egy beolvasott ADR.
#[derive(Debug, Clone)]
pub struct Adr {
    pub path: String,
    pub front: AdrFrontMatter,
    pub body: String,
}

/// Ismert CFA4-modulok (crate-nevek) az AI és Editor oldalról (F4 leképezés).
/// Forrás: CFA4-GOV-ADR-001 6.1 és 6.2.
pub const KNOWN_MODULES: &[&str] = &[
    "ai-admission",
    "ai-align",
    "ai-comfy",
    "ai-jobs",
    "ai-llmfit",
    "ai-model-registry",
    "ai-models",
    "ai-onnx-worker",
    "ai-provider-nvidia",
    "ai-runner",
    "ai-runtime-api",
    "ai-service",
    "ai-store",
    "ai-train",
    "ai-train-store",
    "ai-workers",
    "accel",
    "tasks",
    "store",
    "route",
    "audit",
    "sandbox",
    "automation",
    "workforce",
    "runtime-supervisor",
    "llm-worker",
    "approval",
    "cfa4-adr",
];

pub fn is_known_module(s: &str) -> bool {
    KNOWN_MODULES.contains(&s)
}

/// Egy tervhivatkozás loose formátum-ellenőrzése (F4 tervkapcsolat).
/// Elfogadott, ha nem üres és tartalmazza a "CFA4-" tokent.
pub fn is_plan_ref_like(s: &str) -> bool {
    !s.trim().is_empty() && s.contains("CFA4-")
}

/// Súlyosság.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Severity {
    Pass,
    Warning,
    Blocker,
}

/// Egy validátori megállapítás (JSON kimenet).
#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub check_id: String,
    pub adr_id: Option<String>,
    pub result: Severity,
    pub rule_id: String,
    pub message: String,
    pub evidence: String,
}

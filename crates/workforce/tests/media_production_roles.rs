//! F4 (first part): the non-overlapping Media Production Director roles (FINAL 1.4, 4.2) load, stay inside the
//! known domains, hold no authority beyond a recommendation, and never duplicate a creative role of
//! `CFA4-CREATIVE-AI-WORKFLOW-001`. The creative branch is one delegated domain (`TARGET_CREATIVE_ENGINE`).

use cfa4_workforce::{KNOWN_DOMAINS, WorkforceRoleManifest};

const ROLES: &[(&str, &str)] = &[
    ("cross-domain-production-manager", include_str!("../roles/media-production/cross-domain-production-manager.toml")),
    ("editorial-supervisor", include_str!("../roles/media-production/editorial-supervisor.toml")),
    ("technical-delivery-supervisor", include_str!("../roles/media-production/technical-delivery-supervisor.toml")),
    ("technical-qc-supervisor", include_str!("../roles/media-production/technical-qc-supervisor.toml")),
    ("vfx-3d-technical-supervisor", include_str!("../roles/media-production/vfx-3d-technical-supervisor.toml")),
    ("caption-localization-supervisor", include_str!("../roles/media-production/caption-localization-supervisor.toml")),
];

/// The ten creative roles that belong exclusively to the Creative Workflow Engine (CREATIVE-AI-WORKFLOW-001 3.2).
const CREATIVE_ROLES: &[&str] = &[
    "creative-director",
    "screenwriter",
    "character-designer",
    "scene-designer",
    "storyboard-artist",
    "cinematographer",
    "sound-director",
    "continuity-supervisor",
    "media-analyst",
    "production-coordinator",
];

fn load() -> Vec<(&'static str, WorkforceRoleManifest)> {
    ROLES.iter().map(|(id, text)| (*id, WorkforceRoleManifest::from_toml(text).unwrap_or_else(|e| panic!("{id}: {}", e.code())))).collect()
}

#[test]
fn every_media_production_role_loads_and_matches_its_file_name() {
    for (id, manifest) in load() {
        assert_eq!(manifest.provider_id, id);
        assert!(manifest.local_only);
        assert_eq!(manifest.approval_policy, "human_only");
    }
}

#[test]
fn no_role_duplicates_a_creative_role_or_capability() {
    for (id, manifest) in load() {
        assert!(!CREATIVE_ROLES.contains(&id), "{id} duplicates a creative role");
        assert!(manifest.capabilities.iter().all(|cap| !cap.starts_with("creative.")), "{id} claims a creative capability");
        assert!(manifest.domains.iter().all(|domain| domain != "creative-ai-workflow"), "{id} sits in the creative domain");
        assert!(manifest.anti_capabilities.iter().any(|cap| cap == "creative.generate"), "{id} must exclude creative generation");
    }
}

#[test]
fn roles_stay_in_known_domains_and_only_recommend() {
    for (id, manifest) in load() {
        assert!(manifest.domains.iter().all(|domain| KNOWN_DOMAINS.contains(&domain.as_str())), "{id}: unknown domain");
        assert!(manifest.authority_scope.iter().all(|scope| scope.ends_with(".recommend")), "{id}: authority beyond a recommendation");
    }
}

#[test]
fn role_ids_are_unique() {
    let manifests = load();
    let mut ids: Vec<&str> = manifests.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), ROLES.len());
}

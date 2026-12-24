use cfa4_workforce::{EvidenceState, Health, sha256_hex};
use cfa4_workforce_ai::{CAPABILITY_MAP, ProjectError, project};

fn worker(languages: &str, id: &str, ram_mb: i64) -> String {
    format!(
        r#"manifest_version = 5
[capability]
id = "{id}"
impl = "align-wav2vec2"
version = "0.2.1"
{languages}
[runtime]
kind = "onnx"
[io]
[resources]
vram_mb = {{ any = 0 }}
[license]
[[paths]]
id = "gpu"
provider = "cuda"
vram_mb = {{ "1080p" = 2000, any = 3000 }}
ram_mb = 4096
[[paths]]
id = "cpu"
reference = true
provider = "cpu"
vram_mb = {{ any = 0 }}
ram_mb = {ram_mb}
"#
    )
}

fn supplement(worker_text: &str, extra: &str) -> String {
    format!(
        r#"kind = "cfa4.workforce-supplement/v1"
worker_manifest_sha256 = "{sha}"
provider_id = "align-wav2vec2"
domains = ["audio"]
anti_capabilities = ["model.select"]
authority_scope = ["audio.align"]
forbidden_authority = ["approve", "human_only", "model_select", "resource_allocate", "media_backend_select"]
inputs = ["audio.clip"]
outputs = ["audio.alignment"]
durability = "durable"
latency_class = "batch"
network_policy = "none"
sandbox_profile = "ai-worker"
approval_policy = "none"
{extra}
"#,
        sha = sha256_hex(worker_text.as_bytes())
    )
}

const LANGS: &str = r#"languages = ["en-GB", "HU", "xx-unknown", "hu"]"#;

#[test]
fn projects_the_worker_and_the_supplement_into_a_pending_role() {
    let w = worker(LANGS, "AU-037", 2048);
    let role = project(&w, &supplement(&w, ""), CAPABILITY_MAP).expect("projection");
    assert_eq!(role.provider_id, "align-wav2vec2");
    assert_eq!(role.version, "0.2.1");
    assert_eq!(role.capabilities, ["audio.align.en", "audio.align.hu", "align.english"]);
    assert_eq!(role.languages, ["en-gb", "hu"], "lower-cased, supported only, sorted, unique");
    assert_eq!(role.resource_profile.ram_bytes, 2048 * 1024 * 1024, "the reference (cpu) path, not the first path");
    assert_eq!(role.resource_profile.vram_bytes, 0);
    assert!(!role.resource_profile.gpu);
    assert_eq!(role.evidence_state, EvidenceState::Pending);
    assert_eq!(role.health, Health::Unknown);
    assert!(role.local_only);
}

#[test]
fn a_changed_worker_manifest_invalidates_the_projection() {
    let w = worker(LANGS, "AU-037", 2048);
    let s = supplement(&w, "");
    let changed = worker(LANGS, "AU-037", 4096);
    assert!(matches!(project(&changed, &s, CAPABILITY_MAP), Err(ProjectError::WorkerManifestChanged { .. })));
    let reordered = format!("{w}\n");
    assert!(matches!(project(&reordered, &s, CAPABILITY_MAP), Err(ProjectError::WorkerManifestChanged { .. })), "even a whitespace change is a change");
}

#[test]
fn a_capability_outside_the_map_is_refused() {
    let w = worker(LANGS, "AU-999", 2048);
    assert_eq!(project(&w, &supplement(&w, ""), CAPABILITY_MAP), Err(ProjectError::UnknownCapability("AU-999".into())));
}

#[test]
fn a_worker_without_languages_projects_language_independent() {
    let w = worker("", "AU-024", 1024);
    let role = project(&w, &supplement(&w, ""), CAPABILITY_MAP).expect("projection");
    assert!(role.languages.is_empty());
    assert_eq!(role.capabilities, ["audio.cleanup", "audio.clean"]);
}

#[test]
fn a_supplement_cannot_grant_forbidden_authority_or_carry_unknown_fields() {
    let w = worker(LANGS, "AU-037", 2048);
    let unknown = supplement(&w, "model_download = true");
    assert!(matches!(project(&w, &unknown, CAPABILITY_MAP), Err(ProjectError::Supplement(_))));
    let granted = supplement(&w, "").replace("authority_scope = [\"audio.align\"]", "authority_scope = [\"approve\"]");
    assert!(matches!(project(&w, &granted, CAPABILITY_MAP), Err(ProjectError::Role(_))));
    let wrong_kind = supplement(&w, "").replace("supplement/v1", "supplement/v9");
    assert!(matches!(project(&w, &wrong_kind, CAPABILITY_MAP), Err(ProjectError::Supplement(_))));
}

#[test]
fn hostile_inputs_are_refused_without_panicking() {
    let w = worker(LANGS, "AU-037", 2048);
    let huge = "x".repeat(300 * 1024);
    assert!(matches!(project(&huge, &supplement(&w, ""), CAPABILITY_MAP), Err(ProjectError::TooLarge(_))));
    assert!(matches!(project(&w, &huge, CAPABILITY_MAP), Err(ProjectError::TooLarge(_))));
    assert!(project("", "", "").is_err());
    let negative = worker(LANGS, "AU-037", -1);
    assert!(matches!(project(&negative, &supplement(&negative, ""), CAPABILITY_MAP), Err(ProjectError::Resources(_))));
    let overflow = worker(LANGS, "AU-037", i64::MAX);
    assert!(matches!(project(&overflow, &supplement(&overflow, ""), CAPABILITY_MAP), Err(ProjectError::Resources(_))));
}

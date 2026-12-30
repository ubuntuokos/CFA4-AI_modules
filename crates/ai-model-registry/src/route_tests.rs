// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use cfa4_ai_jobs::AiJobSpec;
use cfa4_ai_jobs::prepare::{LicenceState, ModelFacts, ScanVerdict, route_capability};
use cfa4_tasks::{Budget, BudgetSettings, Current, Nominal};

use cfa4_ai_models::Behaviour;

use super::*;
use crate::manifest::parse;

const GIB: u64 = 1 << 30;

/// A CPU-only machine: `total` GiB RAM, `free` of it free now.
struct Host {
    snapshot: Snapshot,
    manager: Manager,
    monitor: Monitor,
}

fn host(total: u64, free: u64) -> Host {
    let snapshot = Snapshot {
        nominal: Nominal { ram_physical_bytes: Some(total * GIB), cpus_online: Some(16), ..Nominal::default() },
        current: Current { ram_available_bytes: Some(free * GIB), ..Current::default() },
        notes: vec![],
    };
    let manager = Manager::new(Budget::new(&snapshot.nominal, &BudgetSettings::default()));
    Host { snapshot, manager, monitor: Monitor::default() }
}

/// The model manager: a hash that starts with `a` is accepted, `b` needs acceptance, `c` is
/// missing, anything else is quarantined. It records what it was asked.
#[derive(Default)]
struct Models(Mutex<Vec<String>>);

#[async_trait]
impl ModelCheckPort for Models {
    async fn inspect(&self, sha256: &str) -> Result<ModelFacts, AiJobsError> {
        self.0.lock().unwrap().push(sha256.to_owned());
        let present = !sha256.starts_with('c');
        Ok(ModelFacts {
            present,
            discontinued: false,
            actual_sha256: present.then(|| sha256.to_owned()),
            format: "onnx".into(),
            scan: if sha256.starts_with('a') || sha256.starts_with('b') { ScanVerdict::Clean } else { ScanVerdict::Quarantined },
            licence: LicenceState::Known,
            accepted: !sha256.starts_with('b'),
        })
    }
}

fn worker(implementation: &str, hash: char, ram_gib: u64, languages: &str) -> InstalledManifest {
    let sha = hash.to_string().repeat(64);
    let text = format!(
        r#"manifest_version = 5
[capability]
id = "AU-037"
impl = "{implementation}"
version = "0.1.0"
{languages}
[runtime]
kind = "onnx"
[io]
[resources]
vram_mb = {{ any = 0 }}
[license]
[[weights]]
file = "m/model.onnx"
sha256 = "{sha}"
[[paths]]
id = "cpu"
reference = true
provider = "cpu"
vram_mb = {{ any = 0 }}
ram_mb = {ram}
validated = {{ device = "x", date = "2026-12-01", profile = "minimum" }}
"#,
        ram = ram_gib * 1024
    );
    InstalledManifest { file: PathBuf::from(implementation), manifest: parse(&text).unwrap() }
}

async fn select(installed: &[InstalledManifest], host: &Host, request: RouteRequest) -> Selection {
    let models = Models::default();
    let route = CapabilityRoute { installed, models: &models, manager: &host.manager, snapshot: &host.snapshot, monitor: &host.monitor, request };
    route.select("audio.align.en").await
}

fn codes(s: &Selection) -> Vec<(&str, Code)> {
    s.candidates.iter().map(|c| (c.implementation.as_str(), c.code)).collect()
}

#[tokio::test]
async fn the_order_is_fixed_and_does_not_depend_on_the_input_order() {
    let mut installed = vec![
        worker("missing", 'c', 1, ""),
        worker("zeta", 'a', 1, ""),
        worker("asks", 'b', 1, ""),
        worker("busy", 'a', 12, ""),
        worker("bad", 'd', 1, ""),
        worker("alpha", 'a', 1, ""),
    ];
    let h = host(32, 8);
    let first = select(&installed, &h, RouteRequest::default()).await;
    assert_eq!(
        codes(&first),
        [
            ("alpha", Code::Runnable),
            ("zeta", Code::Runnable),
            ("busy", Code::Waiting),
            ("asks", Code::ModelNeedsAcceptance),
            ("missing", Code::ModelMissing),
            ("bad", Code::ModelBlocked),
        ]
    );
    assert_eq!(first.chosen.as_deref(), Some("alpha"));
    assert_eq!(first.capability, "AU-037");
    installed.reverse();
    assert_eq!(select(&installed, &h, RouteRequest::default()).await, first);
}

#[tokio::test]
async fn a_listed_language_must_cover_the_job_and_no_list_is_independent() {
    let installed = [worker("english", 'a', 1, r#"languages = ["en"]"#), worker("hungarian", 'a', 1, r#"languages = ["hu-HU"]"#), worker("any", 'a', 1, "")];
    let request = RouteRequest { language: Some("hu".into()), ..Default::default() };
    let s = select(&installed, &host(32, 32), request).await;
    assert_eq!(codes(&s), [("any", Code::Runnable), ("hungarian", Code::Runnable), ("english", Code::LanguageNotCovered)]);
}

#[tokio::test]
async fn a_pin_that_cannot_run_gets_no_substitute_and_an_excluded_one_is_never_chosen() {
    let installed = [worker("big", 'a', 64, ""), worker("small", 'a', 1, "")];
    let h = host(32, 32);
    let pin = RouteRequest { pinned: Some("big".into()), ..Default::default() };
    let s = select(&installed, &h, pin).await;
    assert_eq!(codes(&s), [("big", Code::DoesNotFit), ("small", Code::OtherPinned)]);
    assert_eq!(s.chosen, None);

    let excluded = RouteRequest { excluded: vec!["small".into()], ..Default::default() };
    let s = select(&installed, &h, excluded).await;
    assert_eq!((s.chosen.as_deref(), codes(&s)), (None, vec![("big", Code::DoesNotFit), ("small", Code::Excluded)]));
}

// CFA4-LOCALLY-UNCENSORED-ADAPTATION-001 LU-AC-02, 03, 05.
#[tokio::test]
async fn a_restricted_model_runs_only_when_the_user_chose_it_and_is_never_replaced() {
    let installed = [worker("free", 'a', 1, ""), worker("modified", 'd', 1, "")];
    let h = host(32, 32);
    let label = |b: Behaviour| [("d".repeat(64), b)].into_iter().collect::<BTreeMap<_, _>>();
    for b in [Behaviour::LowRestriction, Behaviour::RefusalModified] {
        let s = select(&installed, &h, RouteRequest { behaviour: label(b), ..Default::default() }).await;
        assert_eq!(s.chosen.as_deref(), Some("free"));
        assert_eq!(codes(&s), [("free", Code::Runnable), ("modified", Code::BehaviourNeedsPin)]);
        // an implementation pin alone is not the user's model choice
        let pin = RouteRequest { behaviour: label(b), pinned: Some("modified".into()), ..Default::default() };
        let s = select(&installed, &h, pin).await;
        assert_eq!((s.chosen.as_deref(), codes(&s)), (None, vec![("modified", Code::BehaviourNeedsPin), ("free", Code::OtherPinned)]));
    }
    // the decision record says why, and carries the label
    let s = select(&installed, &h, RouteRequest { behaviour: label(Behaviour::RefusalModified), ..Default::default() }).await;
    let record = s.record();
    assert_eq!(record["policyVersion"], 2);
    assert_eq!(record["candidates"][1]["code"], "behaviour_needs_pin");
    assert_eq!(record["candidates"][1]["behaviour"], "refusal_modified");
}

#[tokio::test]
async fn after_a_failure_another_implementation_needs_approval() {
    let installed = [worker("first", 'a', 1, ""), worker("second", 'a', 1, "")];
    let request = RouteRequest { excluded: vec!["first".into()], failed: Some("first".into()), ..Default::default() };
    let s = select(&installed, &host(32, 32), request).await;
    assert_eq!(s.chosen, None);
    assert_eq!(codes(&s)[0], ("second", Code::NeedsApprovalAfterFailure));
}

#[tokio::test]
async fn the_route_port_answers_every_candidate_with_a_reason() {
    let installed = [worker("small", 'a', 1, ""), worker("missing", 'c', 1, "")];
    let h = host(32, 32);
    let models = Models::default();
    let route = CapabilityRoute {
        installed: &installed,
        models: &models,
        manager: &h.manager,
        snapshot: &h.snapshot,
        monitor: &h.monitor,
        request: RouteRequest::default(),
    };
    let plan = route_capability(&route, "AU-037").await.unwrap();
    assert_eq!(plan.chosen.as_deref(), Some("small"));
    assert_eq!(plan.considered[1].reason, "model_missing: m/model.onnx");
    assert_eq!(models.0.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn the_record_fits_the_job_and_says_what_it_left_out() {
    let installed = [worker("small", 'a', 1, "")];
    let mut s = select(&installed, &host(32, 32), RouteRequest::default()).await;
    let record = s.record();
    assert_eq!(record["chosen"], "small");
    assert_eq!(record["candidates"][0]["code"], "runnable");
    assert_eq!(record["omitted"], 0);

    let one = s.candidates[0].clone();
    s.candidates = (0..1000).map(|_| Candidate { detail: "x".repeat(200), ..one.clone() }).collect();
    let record = s.record();
    let omitted = record["omitted"].as_u64().unwrap();
    assert!(omitted > 0);
    assert_eq!(record["candidates"].as_array().unwrap().len() as u64 + omitted, 1000);
    assert!(AiJobSpec::new("audio.align.en", "small", "cfa4-00000000-0000-0000-0000-000000000000-1", record).is_ok());
}

#[tokio::test]
async fn a_manifest_without_paths_is_never_assumed_to_fit() {
    let mut old = worker("old", 'a', 1, "");
    old.manifest.paths.clear();
    let s = select(&[old], &host(32, 32), RouteRequest::default()).await;
    assert_eq!(codes(&s), [("old", Code::NoValidatedPath)]);
}

#[test]
fn aliases_come_from_the_capability_map() {
    assert_eq!(canonical_capability("audio.tts"), "AU-010");
    assert_eq!(canonical_capability("AU-010"), "AU-010");
    assert_eq!(canonical_capability("unknown.name"), "unknown.name");
}

#[test]
fn the_sdk_example_shape_of_paths_is_read() {
    let text = r#"manifest_version = 5
[capability]
id = "AI-091"
impl = "upscale"
version = "0.1.0"
[runtime]
[io]
[resources]
vram_mb = { "1080p@fp16" = 4200 }
ram_mb = 3000
[license]
[[paths]]
id = "cuda-fp16"
reference = true
provider = "cuda"
precision = "fp16"
vram_mb = { "1080p" = 4200, "2160p" = 9000 }
fps_hint = { "1080p" = 3.5, "2160p" = 1 }
tolerance = { metric = "psnr_db", value = 45, automatic = true }
validated = { device = "x", date = "2026-11-07", profile = "ajanlott" }
"#;
    let m = parse(text).unwrap();
    let at = |r| execution_paths(&m, r).unwrap().remove(0);
    assert_eq!(at(Some("1080p")).vram_bytes, Some(4200 * MIB));
    assert_eq!(at(None).vram_bytes, Some(9000 * MIB));
    assert_eq!(at(None).units_per_second, Some(1.0));
    assert_eq!(at(Some("720p")).vram_bytes, None);
    assert_eq!(at(None).ram_bytes, Some(3000 * MIB));
    assert_eq!(at(None).tolerance.map(|t| t.value), Some(45.0));
}

/// The shipped language model manifest (CFA4-DEV-OPENSET-LLM-002 H5): either model file is
/// enough to run it on the smallest supported memory, on the processor.
#[tokio::test]
async fn the_shipped_language_model_manifest_runs_with_either_model_file() {
    let manifest = parse(include_str!("../../../packaging/linux/workers/llm-llamacpp.toml")).unwrap();
    let installed = [InstalledManifest { file: PathBuf::from("llm-llamacpp.toml"), manifest }];
    let h = host(16, 12);
    for (held, code) in [(&["3561df7a"][..], Code::Runnable), (&["53107f53"][..], Code::Runnable), (&[][..], Code::ModelMissing)] {
        let models = Holds(held);
        let route = CapabilityRoute {
            installed: &installed,
            models: &models,
            manager: &h.manager,
            snapshot: &h.snapshot,
            monitor: &h.monitor,
            request: RouteRequest::default(),
        };
        let s = route.select("AI-199").await;
        assert_eq!(codes(&s), [("llm-llamacpp", code)], "{held:?}");
    }
}

/// A weight without a `variant` stays required beside the alternatives.
#[tokio::test]
async fn a_required_weight_is_still_required_beside_variants() {
    let mut installed = [worker("multi", 'a', 1, "")];
    let extra = |hash: char, variant: bool| {
        let mut w = toml::Table::new();
        w.insert("file".into(), "m/x.onnx".into());
        w.insert("sha256".into(), hash.to_string().repeat(64).into());
        if variant {
            w.insert("variant".into(), "other".into());
        }
        w
    };
    installed[0].manifest.weights.push(extra('c', false));
    installed[0].manifest.weights.push(extra('a', true));
    let s = select(&installed, &host(32, 8), RouteRequest::default()).await;
    assert_eq!(codes(&s), [("multi", Code::ModelMissing)]);
}

/// A model manager that holds, accepted and clean, the files whose hash starts with one of these.
struct Holds(&'static [&'static str]);

#[async_trait]
impl ModelCheckPort for Holds {
    async fn inspect(&self, sha256: &str) -> Result<ModelFacts, AiJobsError> {
        let present = self.0.iter().any(|start| sha256.starts_with(start));
        Ok(ModelFacts {
            present,
            discontinued: false,
            actual_sha256: present.then(|| sha256.to_owned()),
            format: "gguf".into(),
            scan: ScanVerdict::Clean,
            licence: LicenceState::Known,
            accepted: true,
        })
    }
}

//! Route commands (CFA4-MODEL-MANAGER-001 13.3 points 4 and 6; D14; AC-30 to AC-36).
//!
//! | command | what it does |
//! |---|---|
//! | `ai.route.explain` | every installed implementation of a capability, which one would run and why; nothing is run, reserved, downloaded or written |
//! | `ai.route.prefer` | the user pins (`exclude: false`) or excludes (`exclude: true`) an implementation for a capability; `implementation: null` clears the choices |
//!
//! The answer of `ai.route.explain` is the job's `route_decision`
//! ([`cfa4_ai_model_registry::route::Selection::record`]) plus `skippedManifests`.
//! What is known about a model comes from the stores themselves ([`StoreFacts`]).

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use async_trait::async_trait;
use cfa4_ai_jobs::AiJobsError;
use cfa4_ai_jobs::prepare::{LicenceState, ModelCheckPort, ModelFacts, ScanVerdict};
use cfa4_ai_model_registry::route::{CapabilityRoute, RouteRequest, canonical_capability};
use cfa4_ai_models::{Acceptances, FileKind, ModelFormat, Scope, Sha256Hex, StoreLocation, view};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

/// Most capabilities the preferences keep a choice for.
const MAX_CAPABILITIES: usize = 256;
/// Most excluded implementations per capability.
const MAX_EXCLUDED: usize = 64;
/// Longest capability id, implementation name or language tag taken.
const MAX_NAME: usize = 128;

/// The user's choice for one capability.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoutePref {
    pub pinned: Option<String>,
    pub excluded: Vec<String>,
}

/// The model manager's answers read from the user's stores, without writing anything.
///
/// A file reaches a store only through the import steps (hash, format, modelscan, terms), and its
/// name is its hash, so a stored file is taken as that hash, scanned and with known terms; the full
/// hash check before loading stays with the job (J11). Terms accepted for one project only do not
/// count here, because the question carries no project.
struct StoreFacts<'a> {
    roots: &'a [String],
    acceptances: &'a Acceptances,
}

/// `<root>/cfa4-models/…` and the quarantine, without creating the areas
/// (`StoreLocation::choose` would).
fn location(root: &str) -> Option<StoreLocation> {
    serde_json::from_value(json!({ "root": root })).ok().filter(|_| Path::new(root).is_absolute())
}

fn format_name(path: &Path) -> String {
    let mut head = Vec::new();
    let read = File::open(path).and_then(|f| f.take(64).read_to_end(&mut head));
    if read.is_err() {
        return "unknown".into();
    }
    // A stored file has no extension, and ONNX has no magic number: the import has checked that.
    let format = match ModelFormat::detect(&head, None) {
        ModelFormat::Unknown => ModelFormat::detect(&head, Some("onnx")),
        found => found,
    };
    serde_json::to_value(format).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "unknown".into())
}

/// The first weight file of an installed model folder, asked about by its package hash.
fn package_weights(store: &StoreLocation, digest: &Sha256Hex) -> Option<PathBuf> {
    let manifest = view::read_package(store, digest).ok()?;
    let all = manifest.files().iter().all(|f| store.store_path(&f.sha256).is_file());
    let weights = manifest.files().iter().find(|f| matches!(f.kind, FileKind::Weights(_)))?;
    all.then(|| store.store_path(&weights.sha256))
}

#[async_trait]
impl ModelCheckPort for StoreFacts<'_> {
    async fn inspect(&self, model_sha256: &str) -> std::result::Result<ModelFacts, AiJobsError> {
        let hash = Sha256Hex::parse(model_sha256).map_err(|e| AiJobsError::ModelCheck(e.to_string()))?;
        let stores = || self.roots.iter().filter_map(|r| location(r));
        let stored = stores().map(|s| s.store_path(&hash)).find(|p| p.is_file()).or_else(|| stores().find_map(|s| package_weights(&s, &hash)));
        let quarantined = stored.is_none() && stores().any(|s| s.quarantine_dir().join(hash.as_str()).exists());
        let mut scopes = self.acceptances.iter().filter(|(_, h, _, _)| *h == hash.as_str()).map(|(_, _, scope, _)| scope).peekable();
        let accepted = scopes.peek().is_none() || scopes.any(|s| *s == Scope::Everywhere);
        Ok(ModelFacts {
            present: stored.is_some() || quarantined,
            discontinued: false,
            actual_sha256: (stored.is_some() || quarantined).then(|| hash.as_str().to_owned()),
            format: stored.as_deref().map_or_else(|| "unknown".into(), format_name),
            scan: if quarantined { ScanVerdict::Quarantined } else { ScanVerdict::Clean },
            licence: LicenceState::Known,
            accepted,
        })
    }
}

/// What a runner check is told about a model, for tests.
#[cfg(test)]
pub(crate) fn package_facts(roots: &[String], sha256: &str) -> Option<ModelFacts> {
    let acceptances = Acceptances::default();
    now(StoreFacts { roots, acceptances: &acceptances }.inspect(sha256)).and_then(std::result::Result::ok)
}

/// The store answers are ready at once, so the future is polled once; a runtime is not needed and
/// this stays usable from inside one.
fn now<T>(future: impl Future<Output = T>) -> Option<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

fn name_p<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a str> {
    let value = str_p(p, key).ok_or_else(|| bad(cmd, format!("`{key}` is required")))?;
    if value.is_empty() || value.len() > MAX_NAME {
        return Err(bad(cmd, format!("`{key}` must be 1 to {MAX_NAME} bytes")));
    }
    Ok(value)
}

fn explain(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "ai.route.explain";
    let capability = canonical_capability(name_p(p, "capability", C)?).to_owned();
    let language = match p.get("language") {
        None | Some(Value::Null) => None,
        Some(_) => Some(name_p(p, "language", C)?.to_owned()),
    };
    let set = crate::models_catalog::manifests(s);
    let pref = s.prefs.model_routes.get(&capability).cloned().unwrap_or_default();
    let behaviour = crate::models_behaviour::by_weight(s);
    let chosen_weights = crate::models_behaviour::chosen_weights(s, &capability);
    let stores = s.model_stores();
    let models = StoreFacts { roots: &stores, acceptances: &s.prefs.model_acceptances };
    let (manager, snapshot, monitor) = s.tasks.machine();
    let route = CapabilityRoute {
        installed: &set.installed,
        models: &models,
        manager,
        snapshot,
        monitor,
        request: RouteRequest { language, pinned: pref.pinned, excluded: pref.excluded, behaviour, chosen_weights, ..RouteRequest::default() },
    };
    let selection = now(route.select(&capability)).ok_or_else(|| EngineError::Other("the model check did not answer".into()))?;
    let mut out = selection.record();
    if let Some(map) = out.as_object_mut() {
        let skipped: Vec<Value> = set.skipped.iter().map(|k| json!({"file": k.file.to_string_lossy(), "reason": k.reason})).collect();
        map.insert("skippedManifests".into(), Value::Array(skipped));
    }
    Ok(out)
}

fn prefer(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "ai.route.prefer";
    let capability = canonical_capability(name_p(p, "capability", C)?).to_owned();
    let implementation = match p.get("implementation") {
        Some(Value::Null) => None,
        _ => Some(name_p(p, "implementation", C)?.to_owned()),
    };
    let exclude = match p.get("exclude") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(C, "`exclude` must be true or false"))?,
    };
    let mut prefs = s.prefs.clone();
    let mut pref = prefs.model_routes.get(&capability).cloned().unwrap_or_default();
    match implementation {
        None => pref = RoutePref::default(),
        Some(name) => {
            let installed = crate::models_catalog::manifests(s).installed;
            if !installed.iter().any(|i| i.manifest.capability.id == capability && i.manifest.capability.implementation == name) {
                return Err(bad(C, format!("`{name}` is not an installed implementation of `{capability}`")));
            }
            pref.excluded.retain(|x| *x != name);
            if exclude {
                if pref.excluded.len() >= MAX_EXCLUDED {
                    return Err(bad(C, "too many excluded implementations"));
                }
                if pref.pinned.as_ref() == Some(&name) {
                    pref.pinned = None;
                }
                pref.excluded.push(name);
            } else {
                pref.pinned = Some(name);
            }
        }
    }
    let out = json!({"capability": capability, "pinned": pref.pinned, "excluded": pref.excluded});
    if pref == RoutePref::default() {
        prefs.model_routes.remove(&capability);
    } else {
        if prefs.model_routes.len() >= MAX_CAPABILITIES && !prefs.model_routes.contains_key(&capability) {
            return Err(bad(C, "too many capabilities with a choice"));
        }
        prefs.model_routes.insert(capability, pref);
    }
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    Ok(out)
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("ai.route.explain", "Explain Model Route", r#"{"capability":string,"language":string?}"#, explain),
        q("ai.route.prefer", "Pin or Exclude Model Implementation", r#"{"capability":string,"implementation":string|null,"exclude":bool?}"#, prefer),
    ]
}

//! The PostgreSQL side of the model manager (CFA4-MODEL-MANAGER-001 §12.3).
//!
//! `cfa4-engine` hands the user's model stores, licence acceptances and imported models to a
//! [`ModelJournal`]; this one writes them into the `ai` schema through `cfa4-ai-store`. Each call is
//! a user action, so it waits (at most [`WAIT`]) for the database; a failure is one diagnostic line
//! and never fails the command, because the preferences keep the same data. Nothing here downloads.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use cfa4_ai_models::{Acceptance, Behaviour, BehaviourLabel, ClaimSource, ModelId, ModelRecord, ModelState, Scope};
use cfa4_ai_store::{AiStore, Artifact, ModelLicense, NewModel};
use cfa4_engine::models::{
    FileDetail, InstalledFile, InstalledModel, ModelCheck, ModelDetails, ModelEventRow, ModelJournal, ModelLink, SavedAcceptance, SavedModels,
};
use cfa4_engine::models_behaviour::SavedBehaviour;
use cfa4_store::{Store, StoreConfig};

/// Longest a user's command waits for the database.
const WAIT: Duration = Duration::from_secs(10);

enum Change {
    Labelled(String, String, BehaviourLabel),
    Details(String, Sender<Result<ModelDetails, String>>),
    Store(String),
    Accepted(SavedAcceptance),
    Imported(Box<ModelRecord>, String, Vec<FileDetail>),
    Moved(String, String, String),
    Verified(String, Vec<ModelCheck>),
    Copied(String, String),
    Removed(String, Vec<String>, String),
    Used(Box<ModelRecord>, String),
    Retired(String),
    Converted(String, String, String),
    Attached(String, ModelLink),
    Lineage(String, Sender<Result<Vec<ModelLink>, String>>),
    AdaptersOf(String, Sender<Result<Vec<String>, String>>),
    List(Sender<Result<Vec<InstalledModel>, String>>),
    ForCapability(String, Sender<Result<Vec<InstalledModel>, String>>),
    Events(String, Sender<Result<Vec<ModelEventRow>, String>>),
}

type Job = (Change, Sender<Result<(), String>>);

pub struct ModelMirror {
    tx: Sender<Job>,
}

/// A UUID derived from `what`, so that writing the same thing twice names the same row.
fn id_for(what: &str) -> Result<String, String> {
    let (hash, _) = cfa4_ai_models::sha256_reader(what.as_bytes()).map_err(|e| e.to_string())?;
    let h = hash.as_str();
    let part = |r: std::ops::Range<usize>| h.get(r).ok_or_else(|| "short hash".to_owned());
    Ok(format!("{}-{}-{}-{}-{}", part(0..8)?, part(8..12)?, part(12..16)?, part(16..20)?, part(20..32)?))
}

/// The snake_case name a model enum serialises to.
fn name(v: impl serde::Serialize) -> Result<String, String> {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => Ok(s),
        Ok(other) => Err(format!("not a name: {other}")),
        Err(e) => Err(e.to_string()),
    }
}

/// The database row of a record (pure).
fn to_new_model(rec: &ModelRecord) -> Result<NewModel, String> {
    let mib = |v: Option<u64>| v.map(|v| i64::try_from(v).unwrap_or(i64::MAX));
    let artifacts = rec
        .artifacts
        .iter()
        .map(|a| {
            Ok(Artifact {
                sha256: a.sha256.as_str().to_owned(),
                file_name: a.file_name.clone(),
                format: name(a.format)?,
                size_bytes: i64::try_from(a.size_bytes).map_err(|e| e.to_string())?,
                precision: a.precision.clone(),
                quantization: a.quantization.clone(),
                role: None,
                shard_no: None,
                inspection: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(NewModel {
        id: id_for(&format!("model\n{}", rec.id.as_str()))?,
        key: rec.id.as_str().to_owned(),
        family: rec.family.clone(),
        revision: rec.revision.as_str().to_owned(),
        source_url: rec.source.url.clone(),
        source_trust: name(rec.source.trust)?,
        source_status: name(rec.source.status)?,
        license: ModelLicense {
            weights: name(&rec.license.weights)?,
            dataset: name(&rec.license.dataset)?,
            code: name(&rec.license.code)?,
            dependencies: name(&rec.license.dependencies)?,
        },
        vram_mib: mib(rec.vram_mib),
        ram_mib: mib(rec.ram_mib),
        behaviour: rec.behaviour.as_ref().map(|l| l.behaviour.name().to_owned()),
        behaviour_source: rec.behaviour.as_ref().map(|l| l.source.name().to_owned()),
        base_model: rec.behaviour.as_ref().and_then(|l| l.base_model.as_ref()).map(|m| m.as_str().to_owned()),
        state: rec.state.name().to_owned(),
        artifacts,
    })
}

/// The role, shard position and inspection summary of a model folder's files.
fn describe(row: &mut NewModel, rec: &ModelRecord, details: &[FileDetail]) -> Result<(), String> {
    if !rec.is_package() {
        return Ok(());
    }
    let manifest = rec.manifest().map_err(|e| e.to_string())?;
    for a in &mut row.artifacts {
        a.role = manifest.files().iter().find(|f| f.file_name == a.file_name).and_then(|f| f.role).map(name).transpose()?;
        if let Some(d) = details.iter().find(|d| d.file_name == a.file_name) {
            a.shard_no = d.shard_no.and_then(|n| i32::try_from(n).ok());
            a.inspection = d.inspection.clone();
        }
    }
    Ok(())
}

async fn store_id(ai: &AiStore, root: &str) -> Result<String, String> {
    let id = id_for(&format!("store\n{root}"))?;
    Ok(ai.put_store(&id, root, "").await.map_err(|e| e.to_string())?.id)
}

async fn apply(ai: &AiStore, change: Change) -> Result<(), String> {
    let db = |e: cfa4_store::StoreError| e.to_string();
    match change {
        Change::Labelled(model, revision, label) => {
            let base = label.base_model.as_ref().map(|m| m.as_str());
            ai.set_model_behaviour(&model, &revision, label.behaviour.name(), label.source.name(), base).await.map_err(db)?;
        }
        Change::Store(root) => {
            store_id(ai, &root).await?;
        }
        Change::Accepted(a) => {
            let project = match &a.scope {
                Scope::Everywhere => "",
                Scope::Project(p) => p,
            };
            let id = id_for(&format!("acceptance\n{}\n{}\n{project}", a.model, a.weight_sha256))?;
            ai.accept_license(&id, &a.model, &a.weight_sha256, project, &a.acceptance.warning).await.map_err(db)?;
        }
        Change::Imported(rec, root, details) => {
            let store = store_id(ai, &root).await?;
            let mut row = to_new_model(&rec)?;
            describe(&mut row, &rec, &details)?;
            ai.put_model(&row).await.map_err(db)?;
            // a quarantined file is not in the store
            if rec.state == ModelState::Installed {
                for a in &rec.artifacts {
                    ai.set_placement(a.sha256.as_str(), &store).await.map_err(db)?;
                }
            }
        }
        Change::Verified(key, checks) => {
            for c in checks {
                ai.add_verification(&key, &c.sha256, c.kind, c.result, c.claimed.as_deref(), c.measured.as_deref(), &c.detail, c.verdict.as_deref())
                    .await
                    .map_err(db)?;
            }
        }
        Change::Moved(sha256, from, to) => {
            let to = store_id(ai, &to).await?;
            ai.set_placement(&sha256, &to).await.map_err(db)?;
            let from = store_id(ai, &from).await?;
            ai.clear_placement(&sha256, &from).await.map_err(db)?;
        }
        Change::Copied(sha256, to) => {
            let to = store_id(ai, &to).await?;
            ai.set_placement(&sha256, &to).await.map_err(db)?;
        }
        Change::Used(rec, module) => {
            // a built-in model may have no row yet, and `ai.model_use` needs one; an existing row is kept
            match ai.model_by_key(rec.id.as_str()).await.map_err(db)? {
                None => {
                    ai.put_model(&to_new_model(&rec)?).await.map_err(db)?;
                }
                // deleted earlier and in use again
                Some(m) if m.model.state == "removed" => {
                    ai.set_model_state(rec.id.as_str(), rec.state.name()).await.map_err(db)?;
                }
                Some(_) => {}
            }
            ai.link_model_use(rec.id.as_str(), &module).await.map_err(db)?;
        }
        Change::Retired(key) => {
            // no store and possibly no state the state machine could leave from
            ai.set_model_state(&key, "removed").await.map_err(db)?;
        }
        Change::Removed(key, deleted, root) => {
            let store = store_id(ai, &root).await?;
            let state = ai.model_by_key(&key).await.map_err(db)?.map(|m| m.model.state);
            // a model in two stores is reported once per store
            if state.as_deref().is_some_and(|s| s != "removed") {
                ai.transition_model(&key, "removing", "deleted by the user").await.map_err(db)?;
                ai.transition_model(&key, "removed", "deleted by the user").await.map_err(db)?;
            }
            for sha in deleted {
                ai.clear_placement(&sha, &store).await.map_err(db)?;
            }
        }
        Change::Converted(key, source_sha256, tool_version) => {
            let from = cfa4_ai_store::Lineage {
                parent_key: format!("sha256:{source_sha256}"),
                parent_package: Some(source_sha256),
                relation: "converted_from".to_owned(),
                tool: "cfa4 pickle converter (torch)".to_owned(),
                tool_version,
                params: serde_json::json!({}),
            };
            ai.add_lineage(&key, &from).await.map_err(db)?;
        }
        Change::Attached(key, link) => {
            let from = cfa4_ai_store::Lineage {
                parent_key: link.parent_key,
                parent_package: link.parent_package,
                relation: link.relation,
                tool: link.tool,
                tool_version: link.tool_version,
                params: link.params,
            };
            if !ai.add_lineage(&key, &from).await.map_err(db)? {
                return Err("no such model in the database".to_owned());
            }
        }
        Change::Lineage(key, answer) => {
            let rows = ai.lineage(&key).await.map_err(|e| e.to_string()).map(|v| {
                v.into_iter()
                    .map(|l| ModelLink {
                        parent_key: l.parent_key,
                        parent_package: l.parent_package,
                        relation: l.relation,
                        tool: l.tool,
                        tool_version: l.tool_version,
                        params: l.params,
                    })
                    .collect()
            });
            let _ = answer.send(rows);
        }
        Change::AdaptersOf(key, answer) => {
            let _ = answer.send(ai.adapters_of(&key).await.map_err(|e| e.to_string()));
        }
        Change::Details(key, answer) => {
            let _ = answer.send(model_details(ai, &key).await);
        }
        Change::List(answer) => {
            let _ = answer.send(list_models(ai).await);
        }
        Change::ForCapability(capability, answer) => {
            let _ = answer.send(models_for_capability(ai, &capability).await);
        }
        Change::Events(key, answer) => {
            let rows = ai
                .model_events(&key)
                .await
                .map_err(|e| e.to_string())
                .map(|v| v.into_iter().map(|e| ModelEventRow { from_state: e.from_state, to_state: e.to_state, reason: e.reason, at: e.at }).collect());
            let _ = answer.send(rows);
        }
    }
    Ok(())
}

async fn models_for_capability(ai: &AiStore, capability: &str) -> Result<Vec<InstalledModel>, String> {
    let db = |e: cfa4_store::StoreError| e.to_string();
    Ok(ai
        .models_for(capability)
        .await
        .map_err(db)?
        .into_iter()
        .map(|m| m.model)
        .filter(|m| m.state != "removed")
        .map(|m| InstalledModel { id: m.key, family: m.family, revision: m.revision, state: m.state, files: Vec::new() })
        .collect())
}

async fn model_details(ai: &AiStore, key: &str) -> Result<ModelDetails, String> {
    let models = ai.models().await.map_err(|e| e.to_string())?;
    let m = models.into_iter().map(|m| m.model).find(|m| m.key == key && m.state != "removed").ok_or("no such model")?;
    let files = m
        .artifacts
        .into_iter()
        .map(|a| FileDetail { file_name: a.file_name, shard_no: a.shard_no.and_then(|n| u32::try_from(n).ok()), inspection: a.inspection })
        .collect();
    Ok(ModelDetails { source_url: m.source_url, files })
}

async fn list_models(ai: &AiStore) -> Result<Vec<InstalledModel>, String> {
    let db = |e: cfa4_store::StoreError| e.to_string();
    let roots: std::collections::HashMap<String, String> = ai.stores().await.map_err(db)?.into_iter().map(|s| (s.id, s.root)).collect();
    let mut out = Vec::new();
    for m in ai.models().await.map_err(db)? {
        let m = m.model;
        let mut files = Vec::with_capacity(m.artifacts.len());
        for a in m.artifacts {
            let stores = ai.placements(&a.sha256).await.map_err(db)?.iter().filter_map(|id| roots.get(id).cloned()).collect();
            files.push(InstalledFile { sha256: a.sha256, file_name: a.file_name, size_bytes: u64::try_from(a.size_bytes).unwrap_or(0), stores });
        }
        out.push(InstalledModel { id: m.key, family: m.family, revision: m.revision, state: m.state, files });
    }
    Ok(out)
}

async fn load(ai: &AiStore) -> Result<SavedModels, String> {
    let db = |e: cfa4_store::StoreError| e.to_string();
    let stores = ai.stores().await.map_err(db)?.into_iter().map(|s| s.root).collect();
    let acceptances = ai
        .acceptances()
        .await
        .map_err(db)?
        .into_iter()
        .map(|a| SavedAcceptance {
            model: a.implementation,
            weight_sha256: a.weight_sha256,
            scope: if a.project_ref.is_empty() { Scope::Everywhere } else { Scope::Project(a.project_ref) },
            acceptance: Acceptance { accepted_at: u64::try_from(a.accepted_at / 1000).unwrap_or(0), warning: a.commercial_warning },
        })
        .collect();
    let mut behaviours = Vec::new();
    for m in ai.models().await.map_err(db)? {
        let m = m.model;
        let (Some(behaviour), Some(source)) = (m.behaviour.as_deref().and_then(Behaviour::parse), m.behaviour_source.as_deref().and_then(ClaimSource::parse))
        else {
            continue;
        };
        // `<id>@<revision>` keys hold the revision too
        let model = m.key.split('@').next().unwrap_or_default().to_owned();
        let base_model = m.base_model.as_deref().and_then(|b| ModelId::new(b).ok());
        for a in m.artifacts {
            let label = BehaviourLabel { behaviour, source, base_model: base_model.clone() };
            behaviours.push(SavedBehaviour { model: model.clone(), revision: m.revision.clone(), weight_sha256: a.sha256, label });
        }
    }
    Ok(SavedModels { stores, acceptances, behaviours })
}

impl ModelMirror {
    /// Connect, bring the schema up to date, read what is stored and start the writer thread; waits
    /// at most `startup`. An error means there is no mirror and only the preferences keep the data.
    pub fn start(config: StoreConfig, startup: Duration) -> Result<(ModelMirror, SavedModels), String> {
        let (tx, rx) = channel::<Job>();
        let (ready_tx, ready_rx) = channel::<Result<SavedModels, String>>();
        std::thread::Builder::new()
            .name("cfa4-model-mirror".into())
            .spawn(move || {
                // the writer must never take the process down
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(config, rx, ready_tx)));
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(startup) {
            Ok(Ok(saved)) => Ok((ModelMirror { tx }, saved)),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the model mirror did not start in time".to_owned()),
        }
    }

    fn write(&self, change: Change) {
        let (reply_tx, reply_rx) = channel();
        let result = match self.tx.send((change, reply_tx)) {
            Ok(()) => reply_rx.recv_timeout(WAIT).unwrap_or_else(|_| Err("the database did not answer in time".to_owned())),
            Err(_) => Err("the database writer is gone".to_owned()),
        };
        if let Err(e) = result {
            crate::diag(format_args!("cfa4-cli serve: the model manager's record in PostgreSQL was not written ({e}); the preferences keep it"));
        }
    }
}

impl ModelJournal for ModelMirror {
    fn store_chosen(&self, root: &str) {
        self.write(Change::Store(root.to_owned()));
    }
    fn accepted(&self, acceptance: &SavedAcceptance) {
        self.write(Change::Accepted(acceptance.clone()));
    }
    fn labelled(&self, model: &str, revision: &str, label: &BehaviourLabel) {
        self.write(Change::Labelled(model.to_owned(), revision.to_owned(), label.clone()));
    }

    fn attach(&self, key: &str, link: &ModelLink) -> Result<(), String> {
        let (reply_tx, reply_rx) = channel();
        self.tx.send((Change::Attached(key.to_owned(), link.clone()), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        reply_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
    fn lineage(&self, key: &str) -> Result<Vec<ModelLink>, String> {
        let (answer_tx, answer_rx) = channel();
        let (reply_tx, _reply_rx) = channel();
        self.tx.send((Change::Lineage(key.to_owned(), answer_tx), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        answer_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
    fn adapters_of(&self, key: &str) -> Result<Vec<String>, String> {
        let (answer_tx, answer_rx) = channel();
        let (reply_tx, _reply_rx) = channel();
        self.tx.send((Change::AdaptersOf(key.to_owned(), answer_tx), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        answer_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }

    fn converted(&self, key: &str, source_sha256: &str, tool_version: &str) {
        self.write(Change::Converted(key.to_owned(), source_sha256.to_owned(), tool_version.to_owned()));
    }
    fn copied(&self, sha256: &str, root: &str) {
        self.write(Change::Copied(sha256.to_owned(), root.to_owned()));
    }
    fn used(&self, record: &ModelRecord, module: &str) {
        self.write(Change::Used(Box::new(record.clone()), module.to_owned()));
    }
    fn retired(&self, key: &str) {
        self.write(Change::Retired(key.to_owned()));
    }
    fn removed(&self, key: &str, deleted: &[String], root: &str) {
        self.write(Change::Removed(key.to_owned(), deleted.to_vec(), root.to_owned()));
    }
    fn imported(&self, record: &ModelRecord, root: &str) {
        self.write(Change::Imported(Box::new(record.clone()), root.to_owned(), Vec::new()));
    }

    fn imported_package(&self, record: &ModelRecord, root: &str, details: &[FileDetail]) {
        self.write(Change::Imported(Box::new(record.clone()), root.to_owned(), details.to_vec()));
    }
    fn verified(&self, key: &str, checks: &[ModelCheck]) {
        self.write(Change::Verified(key.to_owned(), checks.to_vec()));
    }
    fn moved(&self, sha256: &str, from_root: &str, to_root: &str) {
        self.write(Change::Moved(sha256.to_owned(), from_root.to_owned(), to_root.to_owned()));
    }
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        let (answer_tx, answer_rx) = channel();
        let (reply_tx, _reply_rx) = channel();
        self.tx.send((Change::List(answer_tx), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        answer_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
    fn details(&self, key: &str) -> Result<ModelDetails, String> {
        let (answer_tx, answer_rx) = channel();
        let (reply_tx, _reply_rx) = channel();
        self.tx.send((Change::Details(key.to_owned(), answer_tx), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        answer_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
    fn events(&self, key: &str) -> Result<Vec<ModelEventRow>, String> {
        let (answer_tx, answer_rx) = channel();
        let (reply_tx, _reply_rx) = channel();
        self.tx.send((Change::Events(key.to_owned(), answer_tx), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        answer_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
    fn for_capability(&self, capability: &str) -> Result<Vec<InstalledModel>, String> {
        let (answer_tx, answer_rx) = channel();
        let (reply_tx, _reply_rx) = channel();
        self.tx.send((Change::ForCapability(capability.to_owned(), answer_tx), reply_tx)).map_err(|_| "the database writer is gone".to_owned())?;
        answer_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
}

fn run(config: StoreConfig, rx: Receiver<Job>, ready: Sender<Result<SavedModels, String>>) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let opened: Result<(AiStore, SavedModels), String> = rt.block_on(async {
        let store = Store::connect(&config).await.map_err(|e| e.to_string())?;
        store.migrate().await.map_err(|e| e.to_string())?;
        let ai = AiStore::new(store);
        let saved = load(&ai).await?;
        Ok((ai, saved))
    });
    let ai = match opened {
        Ok((ai, saved)) => {
            let _ = ready.send(Ok(saved));
            ai
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    while let Ok((change, reply)) = rx.recv() {
        let _ = reply.send(rt.block_on(apply(&ai, change)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_ai_models::{Artifact as File, LicenseInfo, LicenseText, ModelFormat, ModelId, Revision, Sha256Hex, Source, SourceStatus, SourceTrust};

    fn record() -> ModelRecord {
        let lic = |s| LicenseText::new(s).expect("licence");
        ModelRecord {
            id: ModelId::new("openai/whisper-tiny").expect("id"),
            family: "whisper".into(),
            revision: Revision::new("v1").expect("revision"),
            source: Source { url: "https://example.org/m".into(), trust: SourceTrust::Canonical, status: SourceStatus::Ok },
            license: LicenseInfo { weights: lic("unknown"), dataset: lic("unknown"), code: lic("MIT"), dependencies: lic("MIT") },
            artifacts: vec![File {
                file_name: "ggml-tiny.bin".into(),
                format: ModelFormat::Ggml,
                sha256: Sha256Hex::parse(&"a".repeat(64)).expect("hash"),
                size_bytes: 10,
                precision: None,
                quantization: None,
            }],
            capabilities: vec!["asr".into()],
            state: ModelState::Installed,
            vram_mib: None,
            behaviour: None,
            ram_mib: Some(512),
        }
    }

    #[test]
    fn a_record_becomes_a_row_and_the_ids_are_stable() {
        let row = to_new_model(&record()).expect("row");
        assert_eq!((row.key.as_str(), row.state.as_str(), row.source_trust.as_str()), ("openai/whisper-tiny", "installed", "canonical"));
        assert_eq!((row.artifacts[0].format.as_str(), row.license.weights.as_str(), row.ram_mib), ("ggml", "unknown", Some(512)));
        assert_eq!(row.id, to_new_model(&record()).expect("row").id);
        assert_eq!(row.id.len(), 36);
    }

    /// The whole path against a throw-away PostgreSQL cluster. Skipped without PostgreSQL.
    #[test]
    fn what_the_journal_writes_is_there_for_the_next_session() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let Some((db, store)) = rt.block_on(cfa4_store::testdb::setup()) else { return };
        let (mirror, saved) = ModelMirror::start(db.config(), Duration::from_secs(20)).expect("the mirror starts");
        assert!(saved.stores.is_empty() && saved.acceptances.is_empty());
        let acceptance = SavedAcceptance {
            model: "openai/whisper-tiny".into(),
            weight_sha256: "a".repeat(64),
            scope: Scope::Project("p1".into()),
            acceptance: Acceptance { accepted_at: 1, warning: "shown".into() },
        };
        mirror.store_chosen("/srv/a");
        mirror.accepted(&acceptance);
        mirror.accepted(&acceptance);
        mirror.imported(&record(), "/srv/a");
        mirror.moved(&"a".repeat(64), "/srv/a", "/srv/b");
        mirror.verified(
            "openai/whisper-tiny",
            &[ModelCheck {
                sha256: "a".repeat(64),
                kind: "hash",
                result: "pass",
                claimed: None,
                measured: Some("a".repeat(64)),
                detail: String::new(),
                verdict: Some("clean".to_owned()),
            }],
        );
        mirror.used(&record(), "audio.vad");
        let ai = AiStore::new(store);
        let model = rt.block_on(ai.model_by_key("openai/whisper-tiny")).expect("query").expect("the model is stored");
        mirror.list().expect("list waits for the queued writes");
        assert_eq!(rt.block_on(ai.models_for("audio.vad")).expect("uses").len(), 1);
        assert_eq!(model.model.state, "installed");
        assert_eq!(rt.block_on(ai.verifications("openai/whisper-tiny")).expect("checks"), [("hash".to_owned(), "pass".to_owned())]);
        let stores = rt.block_on(ai.stores()).expect("stores");
        assert_eq!(stores.iter().map(|s| s.root.as_str()).collect::<Vec<_>>(), ["/srv/a", "/srv/b"]);
        let placed = rt.block_on(ai.placements(&"a".repeat(64))).expect("placements");
        assert_eq!(placed, [stores[1].id.clone()]);
        let listed = mirror.list().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].id.as_str(), listed[0].state.as_str()), ("openai/whisper-tiny", "installed"));
        assert_eq!(listed[0].files[0].stores, ["/srv/b"]);
        drop(mirror);
        let (_again, saved) = ModelMirror::start(db.config(), Duration::from_secs(20)).expect("a second session");
        assert_eq!(saved.stores, ["/srv/a", "/srv/b"]);
        assert_eq!(saved.acceptances.len(), 1);
        assert_eq!((saved.acceptances[0].scope.clone(), saved.acceptances[0].acceptance.warning.as_str()), (acceptance.scope, "shown"));
    }
}

//! Isolation tests of plan 10.1 on a real PostgreSQL: through the API and with direct SQL as the
//! application role.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use cfa4_pmem::{Actor, Category, KnowledgeType, NewRecord, ProjectContext, ProjectUuid, Provenance, Record, RecordId, RecordState};

use serde_json::{Value, json};

use super::{MemoryError, PmemStore, Resolution, require_version};
use crate::testdb::{self, TestDb};
use crate::{ErrorCode, Store, StoreError, pmem_api};

/// A temporary `$XDG_DATA_HOME` with a place for project files.
struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("cfa4-pmem-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home(dir)
    }

    /// A project file that exists.
    fn file(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{}").unwrap();
        path
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn project(n: u32) -> ProjectUuid {
    ProjectUuid::parse(&format!("01900000-0000-7000-8000-{n:012x}")).unwrap()
}

fn note(content: &str) -> NewRecord {
    NewRecord {
        category: Category::Decision,
        knowledge: KnowledgeType::Observation,
        content: content.into(),
        source: "test".into(),
        valid_from: None,
        valid_to: None,
        provenance: Provenance { tool: Some("test".into()), confidence_milli: Some(500), ..Provenance::default() },
    }
}

async fn open(memory: &PmemStore, home: &Home, n: u32, name: &str) -> ProjectContext {
    memory.open(&project(n), &home.file(name), &home.0).await.unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T, MemoryError>) -> String {
    result.unwrap_err().code()
}

/// Rows a statement changes or returns as the application role inside `as_project` (`None`: no
/// setting at all), or the SQLSTATE of the refusal. Always rolled back.
async fn raw(store: &Store, as_project: Option<&str>, sql: &str) -> Result<u64, String> {
    let mut client = store.client().await.unwrap();
    let tx = client.transaction().await.unwrap();
    tx.batch_execute("SET LOCAL ROLE cfa4_app_pmem").await.unwrap();
    if let Some(value) = as_project {
        tx.query_one("SELECT set_config('cfa4.project_uuid', $1, true)", &[&value]).await.unwrap();
    }
    tx.execute(sql, &[]).await.map_err(|e| e.code().map(|c| c.code().to_owned()).unwrap_or_default())
}

async fn setup() -> Option<(TestDb, Store, Home)> {
    let (db, store) = testdb::setup().await?;
    // what `cfa4-db-setup` does as superuser; the second migrate then adds the accent-free search
    let admin = Store::connect(&db.admin_config()).await.unwrap();
    admin.client().await.unwrap().batch_execute("CREATE EXTENSION pg_trgm SCHEMA public; CREATE EXTENSION unaccent SCHEMA public;").await.unwrap();
    store.migrate().await.unwrap();
    Some((db, store, Home::new()))
}

/// Two projects with the same file name and the same content.
async fn twins(store: &Store, home: &Home) -> (PmemStore, ProjectContext, ProjectContext, Record, Record) {
    let memory = store.pmem();
    let a = open(&memory, home, 1, "one/film.fcproj").await;
    let b = open(&memory, home, 2, "two/film.fcproj").await;
    let ra = memory.add(&a, note("Árvíztűrő döntés: 24 fps")).await.unwrap();
    let rb = memory.add(&b, note("Árvíztűrő döntés: 24 fps")).await.unwrap();
    (memory, a, b, ra, rb)
}

const TABLES: [&str; 9] = ["registry", "records", "links", "provenance", "versions", "index_state", "audit", "agent_memory", "transfer"];

#[tokio::test]
async fn same_name_and_same_content_stay_apart() {
    let Some((_db, store, home)) = setup().await else { return };
    let (memory, a, b, ra, rb) = twins(&store, &home).await;
    assert_ne!(a.space(), b.space());
    // the second open finds the same space
    assert_eq!(open(&memory, &home, 1, "one/film.fcproj").await, a);
    assert!(a.memory_dir(&home.0).unwrap().is_dir());
    assert_eq!(memory.search(&a, "arvizturo", 10).await.unwrap(), vec![ra]);
    assert_eq!(memory.search(&b, "24 FPS", 10).await.unwrap(), vec![rb]);
    assert_eq!(memory.search(&a, "%", 10).await.unwrap(), vec![]);
}

#[tokio::test]
async fn another_projects_record_is_out_of_reach() {
    let Some((_db, store, home)) = setup().await else { return };
    let (memory, a, b, ra, rb) = twins(&store, &home).await;
    assert_eq!(memory.get(&a, &rb.record_id).await.unwrap(), None);
    assert_eq!(memory.get(&a, &ra.record_id).await.unwrap(), Some(ra.clone()));
    assert_eq!(memory.history(&a, &rb.record_id).await.unwrap(), vec![]);
    assert_eq!(code(memory.change(&a, &rb.record_id, RecordState::Rejected, Actor::User, false, None).await), "PMEM_INVALID");

    let me = a.project().as_str();
    let theirs = format!("SELECT 1 FROM pmem.records WHERE record_id = '{}'", rb.record_id.as_str());
    assert_eq!(raw(&store, Some(me), &theirs).await, Ok(0));
    assert_eq!(raw(&store, Some(b.project().as_str()), &theirs).await, Ok(1));
    for table in TABLES.iter().filter(|t| **t != "transfer") {
        let foreign = format!("SELECT 1 FROM pmem.{table} WHERE project_uuid <> '{me}'");
        assert_eq!(raw(&store, Some(me), &foreign).await, Ok(0), "{table}");
    }
    let update = format!("UPDATE pmem.records SET content = 'x' WHERE record_id = '{}'", rb.record_id.as_str());
    assert_eq!(raw(&store, Some(me), &update).await, Ok(0));
    // writing into the other project is refused, and so is moving an own row there
    let insert =
        format!("INSERT INTO pmem.audit (memory_space_uuid, project_uuid, operation) VALUES ('{}', '{}', 'x')", b.space().as_str(), b.project().as_str());
    assert_eq!(raw(&store, Some(me), &insert).await, Err("42501".into()));
    let moved = format!("UPDATE pmem.records SET memory_space_uuid = '{}', project_uuid = '{}'", b.space().as_str(), b.project().as_str());
    assert_eq!(raw(&store, Some(me), &moved).await, Err("42501".into()));
}

#[tokio::test]
async fn a_missing_or_false_identity_gets_nothing() {
    let Some((_db, store, home)) = setup().await else { return };
    let (memory, a, ..) = twins(&store, &home).await;
    for table in TABLES {
        let all = format!("SELECT 1 FROM pmem.{table}");
        for identity in [None, Some(""), Some("nonsense"), Some("01900000-0000-7000-8000-00000000ffff")] {
            assert_eq!(raw(&store, identity, &all).await, Ok(0), "{table} {identity:?}");
        }
    }
    let insert = "INSERT INTO pmem.registry (project_uuid, project_path, storage_root) VALUES ('01900000-0000-7000-8000-000000000009', '/x', '/y')";
    assert_eq!(raw(&store, None, insert).await, Err("42501".into()));
    // the setting of one transaction is gone in the next one on the same connection
    assert_eq!(memory.search(&a, "24", 10).await.unwrap().len(), 1);
    let client = store.client().await.unwrap();
    let left: String = client.query_one("SELECT COALESCE(current_setting('cfa4.project_uuid', true), '')", &[]).await.unwrap().get(0);
    assert_eq!(left, "");
    // a context for a project that is not registered cannot be made
    assert_eq!(ProjectContext::verify(&project(7), None).unwrap_err().code(), "PMEM_UNKNOWN_PROJECT");
    assert_eq!(code(memory.open(&project(1), Path::new("relative.fcproj"), &home.0).await), "PMEM_INVALID");
    // neither role can step over row-level security
    let bypass: i64 = client
        .query_one("SELECT count(*) FROM pg_roles WHERE rolname IN ('cfa4_app_pmem', 'cfa4_owner_pmem', 'cfa4_login') AND (rolsuper OR rolbypassrls)", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(bypass, 0);
}

#[tokio::test]
async fn a_link_or_successor_across_projects_is_impossible() {
    let Some((_db, store, home)) = setup().await else { return };
    let (memory, a, b, ra, rb) = twins(&store, &home).await;
    let other = memory.add(&a, note("second")).await.unwrap();
    memory.link(&a, &ra.record_id, &other.record_id).await.unwrap();
    assert_eq!(code(memory.link(&a, &ra.record_id, &rb.record_id).await), "PMEM_INVALID");
    assert_eq!(code(memory.change(&a, &ra.record_id, RecordState::Superseded, Actor::User, false, Some(&rb.record_id)).await), "PMEM_INVALID");
    // direct SQL: the composite key has no such pair
    let link = format!(
        "INSERT INTO pmem.links (memory_space_uuid, project_uuid, from_id, to_id) VALUES ('{}', '{}', '{}', '{}')",
        a.space().as_str(),
        a.project().as_str(),
        ra.record_id.as_str(),
        rb.record_id.as_str()
    );
    assert_eq!(raw(&store, Some(a.project().as_str()), &link).await, Err("23503".into()));
    // and another project's space under one's own project id is no registry row
    let audit =
        format!("INSERT INTO pmem.audit (memory_space_uuid, project_uuid, operation) VALUES ('{}', '{}', 'x')", b.space().as_str(), a.project().as_str());
    assert_eq!(raw(&store, Some(a.project().as_str()), &audit).await, Err("23503".into()));
}

#[tokio::test]
async fn states_keep_history_and_the_history_cannot_be_rewritten() {
    let Some((_db, store, home)) = setup().await else { return };
    let (memory, a, _, ra, _) = twins(&store, &home).await;
    let id = &ra.record_id;
    let pending = memory.change(&a, id, RecordState::PendingValidation, Actor::System, false, None).await.unwrap();
    assert_eq!(code(memory.change(&a, id, RecordState::Validated, Actor::Validator, false, None).await), "PMEM_NO_EVIDENCE");
    let confirmed = memory.change(&a, id, RecordState::UserConfirmed, Actor::User, false, None).await.unwrap();
    assert_eq!(code(memory.change(&a, id, RecordState::Rejected, Actor::Agent, false, None).await), "PMEM_HUMAN_ONLY");
    let next = memory.add(&a, note("25 fps")).await.unwrap();
    let gone = memory.change(&a, id, RecordState::Superseded, Actor::User, false, Some(&next.record_id)).await.unwrap();
    assert_eq!(memory.get(&a, id).await.unwrap(), Some(gone.clone()));
    assert_eq!(gone.superseded_by.as_ref(), Some(&next.record_id));
    assert_eq!(memory.history(&a, id).await.unwrap(), vec![ra.clone(), pending, confirmed]);

    let me = Some(a.project().as_str());
    for sql in [
        "UPDATE pmem.versions SET version = 9",
        "DELETE FROM pmem.versions",
        "DELETE FROM pmem.records",
        "DELETE FROM pmem.audit",
        "UPDATE pmem.audit SET operation = 'x'",
        "UPDATE pmem.transfer SET approved_by = 'user'",
        "DELETE FROM pmem.registry",
        "TRUNCATE pmem.records",
        "CREATE INDEX no ON pmem.records (content)",
        "ALTER TABLE pmem.records DISABLE ROW LEVEL SECURITY",
    ] {
        assert_eq!(raw(&store, me, sql).await, Err("42501".into()), "{sql}");
    }
    // a verified fact needs validation or confirmation, in the database too
    assert_eq!(raw(&store, me, "UPDATE pmem.records SET knowledge = 'verified_fact' WHERE state = 'GENERATED'").await, Err("23514".into()));
}

#[tokio::test]
async fn a_second_path_waits_for_the_user() {
    let Some((_db, store, home)) = setup().await else { return };
    let memory = store.pmem();
    let first = home.file("film.fcproj");
    let ctx = memory.open(&project(1), &first, &home.0).await.unwrap();
    memory.add(&ctx, note("kept")).await.unwrap();
    // moved: the old file is gone, the memory follows
    let moved = home.0.join("moved.fcproj");
    std::fs::rename(&first, &moved).unwrap();
    assert_eq!(memory.open(&project(1), &moved, &home.0).await.unwrap(), ctx);
    // a second file while the first exists: no access from either until the user answers
    let copy = home.file("copy.fcproj");
    assert_eq!(code(memory.open(&project(1), &copy, &home.0).await), "PMEM_SPACE_UNRESOLVED");
    assert_eq!(code(memory.open(&project(1), &moved, &home.0).await), "PMEM_SPACE_UNRESOLVED");
    assert_eq!(code(memory.resolve(Actor::Agent, &project(1), &copy, Resolution::Moved).await), "PMEM_HUMAN_ONLY");
    assert_eq!(code(memory.resolve(Actor::User, &project(1), &moved, Resolution::Moved).await), "PMEM_INVALID");
    memory.resolve(Actor::User, &project(1), &copy, Resolution::Copied).await.unwrap();
    assert_eq!(memory.open(&project(1), &moved, &home.0).await.unwrap(), ctx);
    // the copy gets its own id from the caller and starts empty
    let fresh = memory.open(&project(2), &copy, &home.0).await.unwrap();
    assert_eq!(memory.search(&fresh, "kept", 10).await.unwrap(), vec![]);
    // answered "moved": the second path becomes the project's
    let third = home.file("third.fcproj");
    assert_eq!(code(memory.open(&project(1), &third, &home.0).await), "PMEM_SPACE_UNRESOLVED");
    memory.resolve(Actor::User, &project(1), &third, Resolution::Moved).await.unwrap();
    assert_eq!(memory.open(&project(1), &third, &home.0).await.unwrap(), ctx);
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_memory_directory_is_refused() {
    let Some((_db, store, home)) = setup().await else { return };
    let outside = Home::new();
    std::fs::create_dir_all(home.0.join("cfa4")).unwrap();
    std::os::unix::fs::symlink(&outside.0, home.0.join("cfa4/project-memory")).unwrap();
    assert_eq!(code(store.pmem().open(&project(1), &home.file("film.fcproj"), &home.0).await), "PMEM_INVALID");
    assert_eq!(std::fs::read_dir(&outside.0).unwrap().count(), 0);
}

#[tokio::test]
async fn a_transfer_copies_only_what_the_user_approved() {
    let Some((_db, store, home)) = setup().await else { return };
    let (memory, a, b, ra, rb) = twins(&store, &home).await;
    let ids = [ra.record_id.clone()];
    let preview = memory.transfer_preview(&a, &b, &ids).await.unwrap();
    assert_eq!(code(memory.transfer_apply(Actor::Agent, &a, &b, &ids, &preview).await), "PMEM_HUMAN_ONLY");
    assert_eq!(code(memory.transfer_preview(&a, &b, std::slice::from_ref(&rb.record_id)).await), "PMEM_INVALID");
    // the source changed after the preview
    memory.change(&a, &ra.record_id, RecordState::PendingValidation, Actor::System, false, None).await.unwrap();
    assert_eq!(code(memory.transfer_apply(Actor::User, &a, &b, &ids, &preview).await), "PMEM_PREVIEW_CHANGED");
    assert_eq!(memory.search(&b, "24", 10).await.unwrap().len(), 1);
    let preview = memory.transfer_preview(&a, &b, &ids).await.unwrap();
    let copies = memory.transfer_apply(Actor::User, &a, &b, &ids, &preview).await.unwrap();
    let copy: &RecordId = &copies.first().unwrap().record_id;
    assert_ne!(copy, &ra.record_id);
    assert_eq!(memory.get(&b, copy).await.unwrap().map(|r| r.state), Some(RecordState::Generated));
    assert_eq!(memory.get(&a, copy).await.unwrap(), None);
    assert_eq!(raw(&store, Some(a.project().as_str()), "SELECT 1 FROM pmem.transfer").await, Ok(1));
    assert_eq!(raw(&store, Some(b.project().as_str()), "SELECT 1 FROM pmem.transfer").await, Ok(1));
}

#[tokio::test]
async fn the_schema_goes_down_and_comes_back() {
    let Some((_db, store, _home)) = setup().await else { return };
    assert_eq!(store.migrate().await.unwrap(), vec![]);
    assert_eq!(store.rollback("pmem").await.unwrap(), Some(1));
    assert!(store.migrate().await.unwrap().contains(&("pmem".to_owned(), 1)));
}

#[tokio::test]
async fn without_its_roles_the_schema_waits_for_the_setup() {
    let Some((db, store, _home)) = setup().await else { return };
    assert_eq!(store.rollback("pmem").await.unwrap(), Some(1));
    let admin = Store::connect(&db.admin_config()).await.unwrap();
    admin.client().await.unwrap().batch_execute("DROP OWNED BY cfa4_owner_pmem, cfa4_app_pmem; DROP ROLE cfa4_owner_pmem, cfa4_app_pmem;").await.unwrap();
    assert_eq!(store.migrate().await.unwrap(), vec![]);
    assert_eq!(testdb::count(&store, "SELECT count(*) FROM pg_namespace WHERE nspname = 'pmem'").await, 0);
}

#[test]
fn a_server_older_than_18_is_too_old() {
    assert!(require_version(180_000).is_ok());
    assert!(require_version(190_002).is_ok());
    let Err(StoreError::Unavailable { code, .. }) = require_version(170_009) else { panic!("17 must be refused") };
    assert_eq!(code, ErrorCode::DbServerTooOld);
}

/// Runs only against an old server (`CFA4_PG_BIN`): the memory says why, nothing crashes.
#[tokio::test]
async fn an_old_server_refuses_the_memory() {
    let Some((_db, store, home)) = setup().await else { return };
    let client = store.client().await.unwrap();
    let version: i32 = client.query_one("SELECT current_setting('server_version_num')::int", &[]).await.unwrap().get(0);
    if version >= 180_000 {
        return;
    }
    assert_eq!(code(store.pmem().open(&project(1), &home.file("film.fcproj"), &home.0).await), "DB_SERVER_TOO_OLD");
}

#[tokio::test]
async fn the_memory_methods_stay_in_the_open_project_and_take_the_actor_from_the_host() {
    let Some((_db, store, home)) = setup().await else { return };
    let (_memory, a, b, ra, rb) = twins(&store, &home).await;
    let call = async |ctx: &ProjectContext, actor: Actor, method: &str, params: Value| pmem_api::handle(&store, ctx, actor, method, &params).await;
    let failed = |result: Result<Value, pmem_api::ApiError>| result.unwrap_err().code;

    let added = call(&a, Actor::Agent, "memory.add", json!({ "record": note("Hangsáv: 48 kHz"), "actor": "user" })).await.unwrap();
    assert_eq!(added["state"], "GENERATED");
    let found = call(&a, Actor::Agent, "memory.search", json!({ "text": "" })).await.unwrap();
    assert_eq!(found["records"].as_array().unwrap().len(), 2);
    let status = call(&b, Actor::Agent, "memory.status", json!({})).await.unwrap();
    assert_eq!(status["states"], json!([{ "state": "GENERATED", "count": 1 }]));

    // another project's record is not there, whatever is asked about it
    let theirs = json!({ "id": rb.record_id.as_str() });
    let history = call(&a, Actor::User, "memory.history", theirs.clone()).await.unwrap();
    assert_eq!(history["record"], Value::Null);
    assert_eq!(history["versions"], json!([]));
    for method in ["memory.reject", "memory.confirm"] {
        assert_eq!(failed(call(&a, Actor::User, method, theirs.clone()).await), "PMEM_INVALID", "{method}");
    }
    let across = json!({ "id": ra.record_id.as_str(), "successorId": rb.record_id.as_str() });
    assert_eq!(failed(call(&a, Actor::User, "memory.supersede", across).await), "PMEM_INVALID");

    // confirmation is the user's gesture; a claimed actor in the parameters changes nothing
    let mine = json!({ "id": ra.record_id.as_str(), "actor": "user" });
    assert_eq!(failed(call(&a, Actor::Agent, "memory.confirm", mine.clone()).await), "PMEM_HUMAN_ONLY");
    assert_eq!(call(&a, Actor::User, "memory.confirm", mine.clone()).await.unwrap()["state"], "USER_CONFIRMED");
    assert_eq!(failed(call(&a, Actor::Agent, "memory.reject", mine).await), "PMEM_HUMAN_ONLY");

    assert_eq!(failed(call(&a, Actor::User, "memory.history", json!({ "id": "1' OR true --" })).await), "MEMORY_BAD_PARAMS");
    assert_eq!(failed(call(&a, Actor::User, "memory.search", json!({ "text": "x", "limit": -1 })).await), "MEMORY_BAD_PARAMS");
    assert!(!pmem_api::owns("memory.transfer.apply"));

    let moved = pmem_api::resolve(&store, &project(1), Actor::Agent, &json!({ "path": "/tmp/x.fcproj", "answer": "moved" })).await;
    assert_eq!(moved.unwrap_err().code, "PMEM_HUMAN_ONLY");
}

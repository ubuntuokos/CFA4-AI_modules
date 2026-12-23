//! The `ctx` schema (CFA4-APP-CONTEXT-MODE-001 C2-1): migration up and down, constraints, the
//! application role's rights, and the search helpers that need `pg_trgm` and `unaccent`.

use crate::Store;
use crate::testdb::{count, setup, skip_or_fail};

/// The statement fails, and the message says why.
async fn rejected(store: &Store, sql: &str) -> String {
    let mut client = store.client().await.expect("client");
    let tx = client.transaction().await.expect("transaction");
    let err = tx.batch_execute(sql).await.expect_err(sql);
    let _ = tx.rollback().await;
    err.to_string()
}

const ENTRY: &str = "INSERT INTO ctx.entry (id, project_ref, source, level, title) VALUES ('0190a000-0000-7000-8000-000000000001', '/p/a.fcproj', 'event', 'error', 'Export failed')";

#[tokio::test]
async fn the_migration_creates_three_tables_and_records_version_one() {
    let Some((_db, store)) = setup().await else { return };
    assert_eq!(count(&store, "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'ctx'").await, 3);
    assert_eq!(count(&store, "SELECT max(version)::bigint FROM cfa4_store.migration WHERE component = 'ctx'").await, 1);
    // no extension in a fresh cluster: the migration still runs and the search helpers are absent
    assert_eq!(count(&store, "SELECT (to_regprocedure('ctx.fold(text)') IS NULL)::int::bigint").await, 1);
    assert_eq!(store.migrate().await.expect("again").len(), 0, "a second run applies nothing");
}

#[tokio::test]
async fn a_bad_row_is_refused() {
    let Some((_db, store)) = setup().await else { return };
    let ok = |extra: &str| format!("INSERT INTO ctx.entry (id, project_ref, source, level, title{extra}");
    let cases = [
        format!("{} ) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'bogus', 'info', 't')", ok("")),
        format!("{} ) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'fatal', 't')", ok("")),
        format!("{} ) VALUES ('0190a000-0000-7000-8000-000000000002', '', 'event', 'info', 't')", ok("")),
        format!("{} ) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', '')", ok("")),
        format!("{}, body_sha256) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', 't', 'XYZ')", ok("")),
        format!("{}, anchor_start, anchor_end) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', 't', 5, 5)", ok("")),
        format!("{}, anchor_start) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', 't', 5)", ok("")),
        format!("{}, ref_kind) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', 't', 'job')", ok("")),
        format!("{}, ref_kind, ref_id) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', 't', 'disk', 'x')", ok("")),
        format!("{}, body) VALUES ('0190a000-0000-7000-8000-000000000002', '/p', 'event', 'info', 't', repeat('a', 65537))", ok("")),
        "INSERT INTO ctx.blob (sha256, size) VALUES ('abc', 1)".to_owned(),
        "INSERT INTO ctx.retention (project_ref, days) VALUES ('/p', 0)".to_owned(),
        "INSERT INTO ctx.retention (project_ref, days) VALUES ('/p', 3651)".to_owned(),
    ];
    for sql in &cases {
        let why = rejected(&store, sql).await;
        assert!(!why.is_empty(), "{sql}");
    }
    // the good rows go in, a NULL retention means "never delete automatically"
    let client = store.client().await.expect("client");
    client.batch_execute(ENTRY).await.expect("entry");
    client.batch_execute("INSERT INTO ctx.retention (project_ref, days) VALUES ('/p/a.fcproj', NULL)").await.expect("retention");
    client.batch_execute("INSERT INTO ctx.entry (id, project_ref, source, level, title, anchor_start, anchor_end, ref_kind, ref_id) VALUES ('0190a000-0000-7000-8000-000000000003', '/p/a.fcproj', 'job', 'info', 'Proxy done', 0, 10, 'job', '42')").await.expect("anchored");
    assert_eq!(count(&store, "SELECT count(*) FROM ctx.entry").await, 2);
}

#[tokio::test]
async fn the_application_role_writes_rows_but_changes_nothing_else() {
    let Some((_db, store)) = setup().await else { return };
    let mut client = store.client().await.expect("client");
    let tx = client.transaction().await.expect("transaction");
    tx.batch_execute("SET LOCAL ROLE cfa4_app_ctx").await.expect("role");
    tx.batch_execute(ENTRY).await.expect("the app role inserts");
    tx.batch_execute("DELETE FROM ctx.entry").await.expect("and deletes");
    let _ = tx.rollback().await;
    for sql in [
        "SET LOCAL ROLE cfa4_app_ctx; CREATE TABLE ctx.extra (a int)",
        "SET LOCAL ROLE cfa4_app_ctx; ALTER TABLE ctx.entry ADD COLUMN extra int",
        "SET LOCAL ROLE cfa4_app_ctx; DROP TABLE ctx.blob",
        "SET LOCAL ROLE cfa4_app_ctx; CREATE EXTENSION IF NOT EXISTS pg_trgm",
        "SET LOCAL ROLE cfa4_app_ctx; SELECT count(*) FROM tasks.task",
    ] {
        assert!(!rejected(&store, sql).await.is_empty(), "{sql}");
    }
}

#[tokio::test]
async fn one_step_back_drops_the_schema_and_up_brings_it_again() {
    let Some((_db, store)) = setup().await else { return };
    store.client().await.expect("client").batch_execute(ENTRY).await.expect("entry");
    assert_eq!(store.rollback("ctx").await.expect("down"), Some(1));
    assert_eq!(count(&store, "SELECT count(*) FROM pg_namespace WHERE nspname = 'ctx'").await, 0);
    assert_eq!(count(&store, "SELECT count(*) FROM cfa4_store.migration WHERE component = 'ctx'").await, 0);
    assert_eq!(store.rollback("ctx").await.expect("nothing left"), None);
    let again = store.migrate().await.expect("up");
    assert!(again.iter().any(|(c, v)| c == "ctx" && *v == 1));
    assert_eq!(count(&store, "SELECT count(*) FROM ctx.entry").await, 0, "the data went with the schema");
}

/// Search helpers appear only when both extensions are there, and a second run changes nothing.
#[tokio::test]
async fn the_search_helpers_need_both_extensions() {
    let Some((db, store)) = setup().await else { return };
    let admin = Store::connect(&db.admin_config()).await.expect("admin");
    let su = admin.client().await.expect("su client");
    let available = su.query_one("SELECT count(*) FROM pg_available_extensions WHERE name IN ('pg_trgm', 'unaccent')", &[]).await.expect("available");
    if available.get::<_, i64>(0) != 2 {
        skip_or_fail("ctx schema tests: pg_trgm and unaccent are not installed on this server (postgresql contrib)");
        return;
    }
    let fold = "SELECT (to_regprocedure('ctx.fold(text)') IS NOT NULL)::int::bigint";
    su.batch_execute("CREATE EXTENSION pg_trgm SCHEMA public").await.expect("trgm");
    store.migrate().await.expect("one extension");
    assert_eq!(count(&store, fold).await, 0, "unaccent is missing, so no helper yet");
    su.batch_execute("CREATE EXTENSION unaccent SCHEMA public").await.expect("unaccent");
    store.migrate().await.expect("both extensions");
    assert_eq!(count(&store, fold).await, 1);
    assert_eq!(count(&store, "SELECT count(*) FROM pg_indexes WHERE schemaname = 'ctx' AND indexname = 'entry_trgm'").await, 1);
    store.migrate().await.expect("idempotent");
    assert_eq!(count(&store, "SELECT count(*) FROM pg_indexes WHERE schemaname = 'ctx' AND indexname = 'entry_trgm'").await, 1);
    // accent- and case-insensitive: Hungarian vowels fold to their plain letters
    let client = store.client().await.expect("client");
    let row = client.query_one("SELECT ctx.fold('Árvíztűrő TÜKÖRFÚRÓGÉP őŰ')", &[]).await.expect("fold");
    assert_eq!(row.get::<_, String>(0), "arvizturo tukorfurogep ou");
    client.batch_execute("INSERT INTO ctx.entry (id, project_ref, source, level, title, body) VALUES ('0190a000-0000-7000-8000-000000000009', '/p', 'tool', 'info', 'Árvíztűrő mappa', 'útvonal /Projektek/Élő')").await.expect("insert");
    let hit = "SELECT count(*) FROM ctx.entry WHERE ctx.fold(title || ' ' || body) LIKE '%' || ctx.fold('ARVIZTURO') || '%'";
    assert_eq!(count(&store, hit).await, 1);
    // the application role may call the helper and the index serves the query
    let mut client = store.client().await.expect("client");
    let tx = client.transaction().await.expect("transaction");
    tx.batch_execute("SET LOCAL ROLE cfa4_app_ctx; SET LOCAL enable_seqscan = off").await.expect("role");
    let plan: Vec<String> = tx.query(&format!("EXPLAIN {hit}"), &[]).await.expect("explain").iter().map(|r| r.get::<_, String>(0)).collect();
    assert!(plan.iter().any(|l| l.contains("entry_trgm")), "the trigram index is not used:\n{}", plan.join("\n"));
    let _ = tx.rollback().await;
    // down removes the helper and the index with the schema
    store.rollback("ctx").await.expect("down");
    assert_eq!(count(&store, fold).await, 0);
}

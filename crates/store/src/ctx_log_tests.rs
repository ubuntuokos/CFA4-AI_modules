//! The `ctx` log on PostgreSQL behaves like the in-memory log: one scenario, run on both.

use cfa4_ctx::{CtxBackend, DEFAULT_RETENTION_DAYS, Level, LogEntry, MemoryCtxLog, Query, RefKind, Source};

use crate::Store;
use crate::ctx::CtxLogStore;
use crate::testdb::{count, setup, skip_or_fail};

const DAY: i64 = 86_400_000;

/// What both logs can do, with the same words, so one scenario can drive either.
trait Log {
    async fn put(&mut self, e: LogEntry);
    async fn find(&mut self, q: &Query) -> Vec<String>;
    async fn entry(&mut self, id: &str) -> Option<LogEntry>;
    async fn counts(&mut self, project: &str) -> (usize, usize);
    async fn purge(&mut self, project: &str, before: Option<i64>) -> usize;
    async fn retention(&mut self, project: &str, days: Option<u32>) -> bool;
    async fn retention_of(&mut self, project: &str) -> u32;
    async fn expire(&mut self, now: i64) -> usize;
}

impl Log for MemoryCtxLog {
    async fn put(&mut self, e: LogEntry) {
        self.record(e).expect("record");
    }
    async fn find(&mut self, q: &Query) -> Vec<String> {
        self.search(q).expect("search").into_iter().map(|e| e.id).collect()
    }
    async fn entry(&mut self, id: &str) -> Option<LogEntry> {
        self.get(id).ok()
    }
    async fn counts(&mut self, project: &str) -> (usize, usize) {
        let s = self.stats(project).expect("stats");
        (s.entries, s.bytes)
    }
    async fn purge(&mut self, project: &str, before: Option<i64>) -> usize {
        CtxBackend::purge(self, project, before).expect("purge")
    }
    async fn retention(&mut self, project: &str, days: Option<u32>) -> bool {
        self.set_retention(project, days).is_ok()
    }
    async fn retention_of(&mut self, project: &str) -> u32 {
        self.retention_days(project).expect("days")
    }
    async fn expire(&mut self, now: i64) -> usize {
        CtxBackend::expire(self, now).expect("expire")
    }
}

impl Log for CtxLogStore {
    async fn put(&mut self, e: LogEntry) {
        self.record_batch(&[e]).await.expect("record");
    }
    async fn find(&mut self, q: &Query) -> Vec<String> {
        CtxLogStore::search(self, q).await.expect("search").into_iter().map(|e| e.id).collect()
    }
    async fn entry(&mut self, id: &str) -> Option<LogEntry> {
        CtxLogStore::get(self, id).await.expect("get")
    }
    async fn counts(&mut self, project: &str) -> (usize, usize) {
        let s = self.stats(project).await.expect("stats");
        (s.entries, s.bytes)
    }
    async fn purge(&mut self, project: &str, before: Option<i64>) -> usize {
        CtxLogStore::purge(self, project, before).await.expect("purge")
    }
    async fn retention(&mut self, project: &str, days: Option<u32>) -> bool {
        self.set_retention(project, days).await.is_ok()
    }
    async fn retention_of(&mut self, project: &str) -> u32 {
        self.retention_days(project).await.expect("days")
    }
    async fn expire(&mut self, now: i64) -> usize {
        CtxLogStore::expire(self, now).await.expect("expire")
    }
}

fn uuid(n: u32) -> String {
    format!("0190a000-0000-7000-8000-{n:012x}")
}

fn entry(n: u32, ts: i64, source: Source, level: Level, title: &str, body: &str) -> LogEntry {
    LogEntry::new(uuid(n), "/p/a.fcproj", ts, source, level, title, body).expect("entry")
}

fn ids(v: &[u32]) -> Vec<String> {
    v.iter().map(|n| uuid(*n)).collect()
}

async fn scenario(log: &mut impl Log) {
    let p = "/p/a.fcproj";
    log.put(entry(1, 10, Source::Event, Level::Info, "Árvíztűrő mappa", "útvonal /Projektek/Élő 100%_kész")).await;
    log.put(entry(2, 20, Source::Job, Level::Error, "Export failed", "disk full")).await;
    log.put(entry(3, 30, Source::Job, Level::Info, "Proxy done", "ok").with_reference(RefKind::Job, "42")).await;
    log.put(LogEntry::new(uuid(4), "/p/other.fcproj", 44 * DAY, Source::Tool, Level::Info, "elsewhere", "x").expect("other")).await;

    let all = Query::new(p);
    assert_eq!(log.find(&all).await, ids(&[3, 2, 1]), "newest first, own project only");
    let mut q = Query::new(p);
    q.source = Some(Source::Job);
    assert_eq!(log.find(&q).await, ids(&[3, 2]));
    q.level = Some(Level::Error);
    assert_eq!(log.find(&q).await, ids(&[2]));
    let mut q = Query::new(p);
    (q.since_ms, q.until_ms) = (Some(15), Some(25));
    assert_eq!(log.find(&q).await, ids(&[2]));
    let mut q = Query::new(p);
    q.text = Some("EXPORT  disk".into());
    assert_eq!(log.find(&q).await, ids(&[2]), "every word, any case");
    q.text = Some("export missing".into());
    assert!(log.find(&q).await.is_empty());
    q.text = Some("100%_kész".into());
    assert_eq!(log.find(&q).await, ids(&[1]), "% and _ are literal");
    q.text = Some("100%".into());
    assert_eq!(log.find(&q).await, ids(&[1]));
    q.text = Some("%".into());
    assert_eq!(log.find(&q).await, ids(&[1]), "a lone % is not a wildcard");
    let mut q = Query::new(p);
    q.limit = 0;
    assert_eq!(log.find(&q).await.len(), 1, "limit is at least one");
    q.limit = 2;
    assert_eq!(log.find(&q).await, ids(&[3, 2]));

    let e = log.entry(&uuid(3)).await.expect("get");
    assert_eq!((e.title.as_str(), e.ts_ms, e.source, e.level), ("Proxy done", 30, Source::Job, Level::Info));
    assert_eq!(e.reference.as_ref().map(|r| (r.kind, r.id.as_str())), Some((RefKind::Job, "42")));
    assert_eq!(e.body_sha256.len(), 64);
    assert!(log.entry(&uuid(99)).await.is_none());

    let (n, bytes) = log.counts(p).await;
    assert_eq!(n, 3);
    assert!(bytes > 0);

    // a repeated id replaces the entry
    log.put(entry(2, 21, Source::Job, Level::Error, "Export failed", "disk full again")).await;
    assert_eq!(log.entry(&uuid(2)).await.expect("get").body, "disk full again");
    assert_eq!(log.counts(p).await.0, 3);

    assert_eq!(log.purge(p, Some(15)).await, 1, "older than 15 ms");
    assert_eq!(log.counts(p).await.0, 2);
    assert_eq!(log.purge("/p/none", None).await, 0);

    // retention
    assert_eq!(log.retention_of(p).await, DEFAULT_RETENTION_DAYS);
    assert!(!log.retention(p, Some(0)).await);
    assert!(!log.retention(p, Some(3651)).await);
    assert_eq!(log.expire(45 * DAY).await, 2, "30 days by default: both are old");
    log.put(entry(5, 44 * DAY, Source::Event, Level::Info, "recent", "r")).await;
    log.put(entry(6, 10 * DAY, Source::Event, Level::Info, "old", "o")).await;
    assert!(log.retention(p, Some(2)).await);
    assert_eq!(log.retention_of(p).await, 2);
    assert_eq!(log.expire(45 * DAY).await, 1, "2 days: only the recent one stays");
    assert_eq!(log.find(&Query::new(p)).await, ids(&[5]));
    assert!(log.retention(p, None).await);
    assert_eq!(log.retention_of(p).await, DEFAULT_RETENTION_DAYS);
    assert_eq!(log.purge(p, None).await, 1);
    assert_eq!(log.counts(p).await.0, 0);
    assert_eq!(log.counts("/p/other.fcproj").await.0, 1, "the other project is untouched");
}

#[tokio::test]
async fn memory_log_follows_the_scenario() {
    scenario(&mut MemoryCtxLog::default()).await;
}

#[tokio::test]
async fn postgres_log_follows_the_scenario_without_the_extensions() {
    let Some((_db, store)) = setup().await else { return };
    scenario(&mut store.ctx_log()).await;
}

/// With `pg_trgm` and `unaccent` the search ignores accents, as the memory log does.
#[tokio::test]
async fn postgres_search_ignores_accents_when_the_extensions_exist() {
    let Some((db, store)) = setup().await else { return };
    let admin = Store::connect(&db.admin_config()).await.expect("admin");
    let su = admin.client().await.expect("su client");
    let available: i64 =
        su.query_one("SELECT count(*) FROM pg_available_extensions WHERE name IN ('pg_trgm', 'unaccent')", &[]).await.expect("available").get(0);
    if available != 2 {
        skip_or_fail("ctx log tests: pg_trgm and unaccent are not installed on this server (postgresql contrib)");
        return;
    }
    su.batch_execute("CREATE EXTENSION pg_trgm SCHEMA public; CREATE EXTENSION unaccent SCHEMA public").await.expect("extensions");
    store.migrate().await.expect("search helpers");
    let mut pg = store.ctx_log();
    let mut mem = MemoryCtxLog::default();
    let e = entry(1, 10, Source::Tool, Level::Info, "Árvíztűrő mappa", "útvonal /Projektek/Élő");
    pg.put(e.clone()).await;
    mem.put(e).await;
    for words in ["ARVIZTURO elo", "arvizturo", "ÚTVONAL", "projektek elo", "nincs"] {
        let mut q = Query::new("/p/a.fcproj");
        q.text = Some(words.into());
        assert_eq!(pg.find(&q).await, mem.find(&q).await, "{words}");
    }
    scenario(&mut store.ctx_log()).await;
}

/// A body over the preview size is kept whole in a file, read back whole, and the file goes with its
/// last entry (purge); without a directory only the preview is stored.
#[tokio::test]
async fn a_long_body_is_kept_in_a_file_and_leaves_with_its_entry() {
    use crate::ctx_blob::BlobDir;
    let Some((_db, store)) = setup().await else { return };
    let dir = std::env::temp_dir().join(format!("cfa4-ctx-blobs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let blobs = BlobDir::new(&dir);
    let log = store.ctx_log().with_blobs(blobs.clone());
    let long = "ő".repeat(60_000); // 120 000 bytes
    let e = entry(1, 10, Source::Tool, Level::Info, "nagy kimenet", &long);
    assert!(e.overflow.is_some());
    log.record_batch(std::slice::from_ref(&e)).await.expect("record");
    let stored = log.get(&e.id).await.expect("get").expect("there");
    assert_eq!((stored.body.len() <= cfa4_ctx::MAX_BODY, stored.body_size), (true, long.len()));
    assert_eq!(log.full_body(&e.id).await.expect("full").as_deref(), Some(long.as_str()));
    assert_eq!(blobs.read(&e.body_sha256).expect("file").as_deref(), Some(long.as_str()));
    // the same text twice is one file; a short entry has none
    let twin = entry(2, 11, Source::Tool, Level::Info, "ugyanaz", &long);
    log.record_batch(&[twin.clone(), entry(3, 12, Source::Tool, Level::Info, "rövid", "kicsi")]).await.expect("record");
    assert_eq!(count(&store, "SELECT count(*) FROM ctx.blob").await, 1);
    // the file stays while one entry still uses it, and goes with the last
    log.purge("/p/a.fcproj", Some(11)).await.expect("purge");
    assert!(blobs.read(&e.body_sha256).expect("read").is_some());
    log.purge("/p/a.fcproj", None).await.expect("purge");
    assert_eq!((blobs.read(&e.body_sha256).expect("read"), count(&store, "SELECT count(*) FROM ctx.blob").await), (None, 0));
    // without a directory the preview is all there is
    let plain = store.ctx_log();
    plain.record_batch(&[entry(4, 13, Source::Tool, Level::Info, "nagy", &long)]).await.expect("record");
    let id = entry(4, 13, Source::Tool, Level::Info, "nagy", &long).id;
    assert!(plain.full_body(&id).await.expect("full").is_some_and(|b| b.len() <= cfa4_ctx::MAX_BODY));
    let _ = std::fs::remove_dir_all(&dir);
}

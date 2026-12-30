//! The work log's write-behind (CFA4-APP-CONTEXT-MODE-001 C2-4): the caller hands an entry to a
//! bounded channel and goes on; a thread of its own writes batches to PostgreSQL. It never
//! blocks playback or rendering: a full channel drops the entry and counts it, a refused batch is
//! counted and reported once per kind of error, and nothing is retried. The same thread deletes
//! what each project's retention has outlived, at start and then every hour.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cfa4_ctx::{CtxBackend, LogEntry, LogError, MAX_RETENTION_DAYS, Query, Stats};

use crate::ctx::CtxLogStore;
use crate::ctx_blob::BlobDir;
use crate::{Store, StoreConfig, StoreError};

/// Entries waiting for the writer thread.
const QUEUE: usize = 1024;
/// Most entries written in one transaction.
const BATCH: usize = 128;
/// How often expired entries are deleted.
const EXPIRE_EVERY: Duration = Duration::from_secs(3600);

/// The sink the engine writes into: [`record`](Self::record) never waits for the database.
pub struct CtxMirror {
    tx: SyncSender<LogEntry>,
    dropped: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
    writer: Option<std::thread::JoinHandle<()>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl CtxMirror {
    /// Connect, bring the schema up to date and start the writer thread; waits at most `startup`
    /// for that. An error means there is no durable log and the caller keeps its memory log.
    pub fn start(config: StoreConfig, startup: Duration) -> Result<CtxMirror, StoreError> {
        Self::start_in(config, startup, None)
    }

    /// Like [`start`](Self::start); with `blobs` the complete body of a long entry is kept in files there.
    pub fn start_in(config: StoreConfig, startup: Duration, blobs: Option<BlobDir>) -> Result<CtxMirror, StoreError> {
        Self::start_with(config, startup, EXPIRE_EVERY, blobs)
    }

    pub(crate) fn start_with(config: StoreConfig, startup: Duration, expire_every: Duration, blobs: Option<BlobDir>) -> Result<CtxMirror, StoreError> {
        let (tx, rx) = sync_channel::<LogEntry>(QUEUE);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), StoreError>>();
        let failed = Arc::new(AtomicU64::new(0));
        let thread_failed = failed.clone();
        let writer = std::thread::Builder::new()
            .name("cfa4-ctx-mirror".into())
            .spawn(move || {
                // the writer must never take the process down
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(config, rx, ready_tx, thread_failed, expire_every, blobs)));
            })
            .map_err(StoreError::unavailable)?;
        match ready_rx.recv_timeout(startup) {
            Ok(Ok(())) => Ok(CtxMirror { tx, dropped: Arc::new(AtomicU64::new(0)), failed, writer: Some(writer) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(StoreError::unavailable(std::io::Error::new(std::io::ErrorKind::TimedOut, "the work log writer did not start"))),
        }
    }

    /// Hand an entry over. A full channel drops it and counts it.
    pub fn record(&self, entry: LogEntry) {
        if self.tx.try_send(entry).is_err() && self.dropped.fetch_add(1, Ordering::Relaxed) == 0 {
            log::warn!("work log: the database writer is behind; entries are dropped until it catches up");
        }
    }

    /// Entries dropped because the writer could not keep up.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Batches the database refused.
    pub fn failed(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for CtxMirror {
    fn drop(&mut self) {
        // closing the channel lets the writer write what is left and end; wait for it briefly
        let (dead, _) = sync_channel(1);
        drop(std::mem::replace(&mut self.tx, dead));
        if let Some(h) = self.writer.take() {
            let start = std::time::Instant::now();
            while !h.is_finished() && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn with_blobs(log: CtxLogStore, blobs: Option<BlobDir>) -> CtxLogStore {
    match blobs {
        Some(b) => log.with_blobs(b),
        None => log,
    }
}

fn run(
    config: StoreConfig,
    rx: std::sync::mpsc::Receiver<LogEntry>,
    ready: std::sync::mpsc::Sender<Result<(), StoreError>>,
    failed: Arc<AtomicU64>,
    expire_every: Duration,
    blobs: Option<BlobDir>,
) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(StoreError::unavailable(e)));
            return;
        }
    };
    let opened = rt.block_on(async {
        let store = Store::connect(&config).await?;
        store.migrate().await?;
        Ok::<_, StoreError>(with_blobs(store.ctx_log(), blobs))
    });
    let log = match opened {
        Ok(l) => {
            let _ = ready.send(Ok(()));
            l
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let last_error = Mutex::new(String::new());
    let report = |what: &str, e: &StoreError| {
        // say it once per kind of error, not once per batch
        let text = e.to_string();
        let mut last = last_error.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != text {
            log::warn!("work log: could not {what}: {text}");
            *last = text;
        }
    };
    let expire = |now: i64| match rt.block_on(log.expire(now)) {
        Ok(n) if n > 0 => log::info!("work log: {n} expired entr(ies) deleted"),
        Ok(_) => {}
        Err(e) => report("delete expired entries", &e),
    };
    expire(now_ms());
    loop {
        let first = match rx.recv_timeout(expire_every) {
            Ok(e) => e,
            Err(RecvTimeoutError::Timeout) => {
                expire(now_ms());
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut batch = vec![first];
        let mut closed = false;
        while batch.len() < BATCH {
            match rx.try_recv() {
                Ok(e) => batch.push(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    closed = true;
                    break;
                }
            }
        }
        if let Err(e) = rt.block_on(log.record_batch(&batch)) {
            failed.fetch_add(1, Ordering::Relaxed);
            report(&format!("write {} entr(ies)", batch.len()), &e);
        }
        if closed {
            return;
        }
    }
}

/// How long a read waits for the database before the command reports that it is unavailable.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

type Job = Box<dyn FnOnce(&tokio::runtime::Runtime, &CtxLogStore) + Send>;

/// The durable work log as a [`CtxBackend`]: writes go through the write-behind [`CtxMirror`],
/// reads and deletes through a worker thread with a time limit, so a command never waits for a
/// slow or missing database for long and playback and rendering never wait at all.
pub struct PgCtxLog {
    mirror: CtxMirror,
    jobs: SyncSender<Job>,
    worker: Option<std::thread::JoinHandle<()>>,
}

fn backend(e: impl std::fmt::Display) -> LogError {
    LogError::Backend(e.to_string())
}

impl PgCtxLog {
    /// Start the writer and the reader; waits at most `startup` for each. An error means there is
    /// no durable log and the caller keeps a memory log.
    pub fn start(config: StoreConfig, startup: Duration) -> Result<PgCtxLog, StoreError> {
        Self::start_in(config, startup, None)
    }

    /// Like [`start`](Self::start); with `blobs` the complete body of a long entry is kept in files there.
    pub fn start_in(config: StoreConfig, startup: Duration, blobs: Option<BlobDir>) -> Result<PgCtxLog, StoreError> {
        let mirror = CtxMirror::start_in(config.clone(), startup, blobs.clone())?;
        let (jobs, rx) = sync_channel::<Job>(16);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), StoreError>>();
        let worker = std::thread::Builder::new()
            .name("cfa4-ctx-reader".into())
            .spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_loop(config, rx, ready_tx, blobs)));
            })
            .map_err(StoreError::unavailable)?;
        match ready_rx.recv_timeout(startup) {
            Ok(Ok(())) => Ok(PgCtxLog { mirror, jobs, worker: Some(worker) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(StoreError::unavailable(std::io::Error::new(std::io::ErrorKind::TimedOut, "the work log reader did not start"))),
        }
    }

    /// Entries dropped, batches refused: what the writer could not keep.
    pub fn dropped(&self) -> u64 {
        self.mirror.dropped()
    }

    /// Run `f` on the reader thread and wait for its answer, at most [`READ_TIMEOUT`].
    fn ask<T: Send + 'static>(&self, f: impl FnOnce(&tokio::runtime::Runtime, &CtxLogStore) -> Result<T, StoreError> + Send + 'static) -> Result<T, LogError> {
        let (tx, rx) = std::sync::mpsc::channel();
        let job: Job = Box::new(move |rt, store| {
            let _ = tx.send(f(rt, store));
        });
        self.jobs.try_send(job).map_err(|_| backend("the work log reader is busy or gone"))?;
        match rx.recv_timeout(READ_TIMEOUT) {
            Ok(r) => r.map_err(backend),
            Err(_) => Err(backend("the database did not answer in time")),
        }
    }
}

fn read_loop(config: StoreConfig, rx: std::sync::mpsc::Receiver<Job>, ready: std::sync::mpsc::Sender<Result<(), StoreError>>, blobs: Option<BlobDir>) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(StoreError::unavailable(e)));
            return;
        }
    };
    let store = match rt.block_on(Store::connect(&config)) {
        Ok(s) => with_blobs(s.ctx_log(), blobs),
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    while let Ok(job) = rx.recv() {
        job(&rt, &store);
    }
}

impl Drop for PgCtxLog {
    fn drop(&mut self) {
        let (dead, _) = sync_channel(1);
        drop(std::mem::replace(&mut self.jobs, dead));
        if let Some(h) = self.worker.take() {
            let start = std::time::Instant::now();
            while !h.is_finished() && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

impl CtxBackend for PgCtxLog {
    fn record(&mut self, entry: LogEntry) -> Result<(), LogError> {
        self.mirror.record(entry);
        Ok(())
    }

    fn search(&self, q: &Query) -> Result<Vec<LogEntry>, LogError> {
        let q = q.clone();
        self.ask(move |rt, s| rt.block_on(s.search(&q)))
    }

    fn get(&self, id: &str) -> Result<LogEntry, LogError> {
        let owned = id.to_owned();
        self.ask(move |rt, s| rt.block_on(s.get(&owned)))?.ok_or_else(|| LogError::NotFound(id.to_owned()))
    }

    fn stats(&self, project_ref: &str) -> Result<Stats, LogError> {
        let p = project_ref.to_owned();
        let mut st = self.ask(move |rt, s| rt.block_on(s.stats(&p)))?;
        st.dropped = self.mirror.dropped();
        Ok(st)
    }

    fn purge(&mut self, project_ref: &str, before_ms: Option<i64>) -> Result<usize, LogError> {
        let p = project_ref.to_owned();
        self.ask(move |rt, s| rt.block_on(s.purge(&p, before_ms)))
    }

    fn set_retention(&mut self, project_ref: &str, days: Option<u32>) -> Result<(), LogError> {
        if days.is_some_and(|d| !(1..=MAX_RETENTION_DAYS).contains(&d)) {
            return Err(LogError::BadRetention);
        }
        let p = project_ref.to_owned();
        self.ask(move |rt, s| rt.block_on(s.set_retention(&p, days)))
    }

    fn retention_days(&self, project_ref: &str) -> Result<u32, LogError> {
        let p = project_ref.to_owned();
        self.ask(move |rt, s| rt.block_on(s.retention_days(&p)))
    }

    fn expire(&mut self, now_ms: i64) -> Result<usize, LogError> {
        self.ask(move |rt, s| rt.block_on(s.expire(now_ms)))
    }
}

#[cfg(test)]
mod tests {
    use cfa4_ctx::{Level, Source};

    use super::*;
    use crate::testdb::{count, setup};

    fn entry(n: u32, ts: i64) -> LogEntry {
        LogEntry::new(format!("0190a000-0000-7000-8000-{n:012x}"), "/p/a.fcproj", ts, Source::Event, Level::Info, "t", "b").expect("entry")
    }

    #[tokio::test]
    async fn entries_reach_the_database_through_the_writer_thread_and_expired_ones_are_deleted() {
        let Some((_db, store)) = setup().await else { return };
        let config = store.config.clone();
        let now = now_ms();
        let dropped = tokio::task::spawn_blocking(move || {
            let mirror = CtxMirror::start_with(config, Duration::from_secs(20), Duration::from_millis(100), None).expect("start");
            mirror.record(entry(1, now));
            mirror.record(entry(2, now - 40 * 86_400_000));
            let dropped = mirror.dropped();
            // the periodic delete removes the 40 day old entry (30 days by default)
            std::thread::sleep(Duration::from_millis(800));
            drop(mirror); // writes what is left
            dropped
        })
        .await
        .expect("thread");
        assert_eq!(dropped, 0);
        let got = store.ctx_log().search(&cfa4_ctx::Query::new("/p/a.fcproj")).await.expect("search");
        assert_eq!(got.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["0190a000-0000-7000-8000-000000000001"]);
        assert_eq!(count(&store, "SELECT count(*) FROM ctx.entry").await, 1);
    }

    #[test]
    fn a_full_channel_drops_and_counts_instead_of_blocking() {
        let (tx, _rx) = sync_channel::<LogEntry>(1);
        let mirror = CtxMirror { tx, dropped: Arc::new(AtomicU64::new(0)), failed: Arc::new(AtomicU64::new(0)), writer: None };
        mirror.record(entry(1, 1));
        mirror.record(entry(2, 2));
        mirror.record(entry(3, 3));
        assert_eq!(mirror.dropped(), 2);
    }

    #[test]
    fn without_a_server_there_is_no_log_writer_and_it_says_so_quickly() {
        let config = StoreConfig { host: "/nonexistent/cfa4-socket".into(), connect_timeout_ms: 200, ..StoreConfig::default() };
        let t = std::time::Instant::now();
        assert!(CtxMirror::start(config, Duration::from_secs(10)).is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn the_durable_log_reads_and_writes_as_a_backend() {
        let Some((_db, store)) = setup().await else { return };
        let config = store.config.clone();
        let (found, got, stats, purged, bad_retention, missing) = tokio::task::spawn_blocking(move || {
            let mut log = PgCtxLog::start(config, Duration::from_secs(20)).expect("start");
            log.record(entry(1, now_ms())).expect("record");
            // the write is behind: wait until a read sees it
            let mut q = cfa4_ctx::Query::new("/p/a.fcproj");
            q.limit = 5;
            let mut found = 0;
            for _ in 0..100 {
                found = log.search(&q).expect("search").len();
                if found == 1 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let id = "0190a000-0000-7000-8000-000000000001";
            let got = log.get(id).expect("get").id;
            let stats = log.stats("/p/a.fcproj").expect("stats").entries;
            log.set_retention("/p/a.fcproj", Some(9)).expect("retention");
            assert_eq!(log.retention_days("/p/a.fcproj").expect("days"), 9);
            let bad_retention = log.set_retention("/p/a.fcproj", Some(0));
            let missing = log.get("0190a000-0000-7000-8000-0000000000ff");
            let purged = log.purge("/p/a.fcproj", None).expect("purge");
            (found, got, stats, purged, bad_retention, missing)
        })
        .await
        .expect("thread");
        assert_eq!((found, got.as_str(), stats, purged), (1, "0190a000-0000-7000-8000-000000000001", 1, 1));
        assert_eq!(bad_retention, Err(LogError::BadRetention));
        assert!(matches!(missing, Err(LogError::NotFound(_))));
    }

    #[test]
    fn without_a_server_there_is_no_durable_log_and_it_says_so_quickly() {
        let config = StoreConfig { host: "/nonexistent/cfa4-socket".into(), connect_timeout_ms: 200, ..StoreConfig::default() };
        let t = std::time::Instant::now();
        assert!(PgCtxLog::start(config, Duration::from_secs(10)).is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}

//! The database adapter of the AI result cache (AI-JOBS-001 WP7; J10): a [`CachePort`] over the
//! `cache` schema.
//!
//! `cache.entry` indexes files that stay on disk. So an entry here is one small JSON file
//! (`<dir>/<key>.json`, the asset reference and its scope) and its index row. The row's size is
//! the size of that file, not of the asset: the asset belongs to the asset store. An eviction
//! deletes the file it returns, as for every `cache` row.
//!
//! A row without a readable file, or with a file of another writer, is a miss; the row is dropped.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use cfa4_ai_jobs::AiJobsError;
use cfa4_ai_jobs::cache::{CacheEntry, CacheKey, CachePort};
use cfa4_store::cache::{CacheIndex, Tier};

/// Largest entry file that is read (an asset reference is far shorter).
const MAX_ENTRY_BYTES: u64 = 64 * 1024;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// The result cache of one tier, its entry files under one directory.
pub struct PgResultCache {
    index: CacheIndex,
    dir: PathBuf,
    tier: Tier,
}

impl PgResultCache {
    /// Entries of `tier`, indexed by `index`, their files under `dir` (created on the first store).
    pub fn new(index: CacheIndex, dir: impl Into<PathBuf>, tier: Tier) -> Self {
        Self { index, dir: dir.into(), tier }
    }

    /// The entry file of `key`. A key is 64 lowercase hex characters; a `CacheKey` that was
    /// deserialized from elsewhere must not name a path.
    fn file(&self, key: &CacheKey) -> Result<PathBuf, AiJobsError> {
        let text = key.as_str();
        if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(AiJobsError::Cache("the key is not 64 lowercase hex characters".into()));
        }
        Ok(self.dir.join(format!("{text}.json")))
    }
}

/// Reads a regular file of at most [`MAX_ENTRY_BYTES`]; anything else is `None`.
fn read_entry(path: &Path) -> Option<CacheEntry> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if u64::try_from(bytes.len()).ok()? > MAX_ENTRY_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Writes through a temporary file, so a reader never sees half an entry.
fn write_entry(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".{}-{}.tmp", std::process::id(), NEXT_TEMP.fetch_add(1, Ordering::Relaxed)));
    let written = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        // best effort: the failed write is the error that matters
        let _ = std::fs::remove_file(&temp);
    }
    written
}

fn failed(error: impl std::fmt::Display) -> AiJobsError {
    AiJobsError::Cache(error.to_string())
}

#[async_trait]
impl CachePort for PgResultCache {
    async fn lookup(&self, key: &CacheKey) -> Result<Option<CacheEntry>, AiJobsError> {
        let path = self.file(key)?;
        let Some(row) = self.index.get(key.as_str()).await.map_err(failed)? else { return Ok(None) };
        let entry = if Path::new(&row.file) == path { tokio::task::spawn_blocking(move || read_entry(&path)).await.map_err(failed)? } else { None };
        if entry.is_none() {
            self.index.remove(key.as_str()).await.map_err(failed)?;
        }
        Ok(entry)
    }

    async fn store(&self, key: &CacheKey, entry: &CacheEntry) -> Result<(), AiJobsError> {
        let path = self.file(key)?;
        let Some(name) = path.to_str().map(str::to_owned) else {
            return Err(AiJobsError::Cache("the cache directory is not valid UTF-8".into()));
        };
        let bytes = serde_json::to_vec(entry).map_err(failed)?;
        let size = u64::try_from(bytes.len()).map_err(failed)?;
        if size > MAX_ENTRY_BYTES {
            return Err(AiJobsError::Cache("the entry is too large".into()));
        }
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || write_entry(&dir, &path, &bytes)).await.map_err(failed)?.map_err(failed)?;
        // the file first: a crash here leaves an orphan file, never a row that points at nothing
        self.index.put(key.as_str(), &name, size, self.tier).await.map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_ai_jobs::cache::{AnalysisScope, Scope};
    use cfa4_store::testdb::{count, setup};

    fn key(c: char) -> CacheKey {
        serde_json::from_value(serde_json::Value::String(c.to_string().repeat(64))).expect("key")
    }

    fn entry(asset: &str) -> CacheEntry {
        CacheEntry { asset: asset.into(), scope: AnalysisScope { scope: Scope::Generative, range: None } }
    }

    #[tokio::test]
    async fn an_entry_is_found_again_replaced_and_dropped_when_its_file_is_gone() {
        let Some((_db, store)) = setup().await else { return };
        let dir = tempfile::tempdir().expect("dir");
        let cache = PgResultCache::new(store.cache(), dir.path().join("ai"), Tier::Final);

        assert_eq!(cache.lookup(&key('a')).await.expect("lookup"), None);
        cache.store(&key('a'), &entry("asset-1")).await.expect("store");
        cache.store(&key('a'), &entry("asset-2")).await.expect("replace");
        assert_eq!(cache.lookup(&key('a')).await.expect("lookup"), Some(entry("asset-2")));
        assert_eq!(count(&store, "SELECT count(*) FROM cache.entry WHERE tier = 'final'").await, 1);
        assert_eq!(std::fs::read_dir(dir.path().join("ai")).expect("files").count(), 1, "no temporary file stays");

        // a broken file is a miss and its row goes
        std::fs::write(dir.path().join("ai").join(format!("{}.json", "a".repeat(64))), b"{").expect("break");
        assert_eq!(cache.lookup(&key('a')).await.expect("lookup"), None);
        assert_eq!(count(&store, "SELECT count(*) FROM cache.entry").await, 0);

        // a row of another writer is not read
        store.cache().put(key('b').as_str(), "/etc/hostname", 1, Tier::Final).await.expect("foreign row");
        assert_eq!(cache.lookup(&key('b')).await.expect("lookup"), None);
    }

    #[tokio::test]
    async fn a_key_that_is_not_a_hash_names_no_file() {
        let Some((_db, store)) = setup().await else { return };
        let dir = tempfile::tempdir().expect("dir");
        let cache = PgResultCache::new(store.cache(), dir.path(), Tier::Preview);
        let bad: CacheKey = serde_json::from_value(serde_json::Value::String("../escape".into())).expect("key");
        assert_eq!(cache.store(&bad, &entry("x")).await.expect_err("refused").code(), "AIJOB_CACHE");
        assert_eq!(cache.lookup(&bad).await.expect_err("refused").code(), "AIJOB_CACHE");
    }
}

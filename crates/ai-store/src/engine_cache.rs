//! The shared engine cache (CFA4-MODEL-RUNTIME-MANAGER-001 2.3, MR-17; plan §4 and §11).
//!
//! `ai.engine_cache` is the index; the compiled binaries stay in the file system under
//! `<root>/<vendor>/<key>/` (0700), never in the database. Three rules hold here:
//! - the key is the SHA-256 of the canonical compile inputs, with no timestamp and no path, so equal inputs share one
//!   entry and a changed runtime, compiler, driver or device gives a new key;
//! - an entry is only loaded after its file passed [`verify_engine_artifact`] (inside the cache root, a regular file,
//!   the recorded size and SHA-256); a foreign or damaged file is never loaded (AC-24);
//! - the cache is bounded ([`DEFAULT_ENGINE_CACHE_LIMIT_BYTES`], adjustable): [`AiStore::evict_engine_cache`] removes
//!   the least recently used rows first and returns them, so the caller deletes their files.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use cfa4_ai_models::{sha256_file, sha256_reader};
use cfa4_store::StoreError;
use cfa4_store::ext::{check_sha256, check_text, postgres_error};
use tokio_postgres::Row;

use crate::{AiStore, MAX_ROWS, corrupt};

/// The default size limit of the cache: 20 GiB (plan decision E7), adjustable by the caller.
pub const DEFAULT_ENGINE_CACHE_LIMIT_BYTES: u64 = 20 * 1024 * 1024 * 1024;

const COLS: &str = "key_sha256, model_id, provider_id, device_arch, runtime_version, compiler_version, driver_version, precision, profile, \
    artifact_path, artifact_sha256, size_bytes, compile_ms, (extract(epoch from created_at) * 1000)::bigint AS created_ms, \
    (extract(epoch from last_used_at) * 1000)::bigint AS used_ms, state";

/// What decides the compiled binary. The key covers every field; none is a time or a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCacheKeyInput {
    pub model_sha256: String,
    pub provider_id: String,
    pub runtime_version: String,
    pub compiler_version: String,
    pub driver_version: String,
    pub device_arch: String,
    pub opset: String,
    pub input_shapes: Vec<String>,
    pub precision: String,
    pub profile: String,
    /// The compile options, by name; the order of insertion does not matter.
    pub options: BTreeMap<String, String>,
}

impl EngineCacheKeyInput {
    /// The key: the SHA-256 of the canonical form (`name=<byte length>:<value>` lines, fixed field order, options by
    /// name), so a value cannot slide into its neighbour.
    pub fn key(&self) -> String {
        let mut text = String::new();
        let mut field = |name: &str, value: &str| {
            text.push_str(&format!("{name}={}:{value}\n", value.len()));
        };
        field("model", &self.model_sha256);
        field("provider", &self.provider_id);
        field("runtime", &self.runtime_version);
        field("compiler", &self.compiler_version);
        field("driver", &self.driver_version);
        field("arch", &self.device_arch);
        field("opset", &self.opset);
        field("shapes", &self.input_shapes.len().to_string());
        for shape in &self.input_shapes {
            field("shape", shape);
        }
        field("precision", &self.precision);
        field("profile", &self.profile);
        field("options", &self.options.len().to_string());
        for (name, value) in &self.options {
            field(&format!("option:{name}"), value);
        }
        match sha256_reader(text.as_bytes()) {
            Ok((hash, _)) => hash.as_str().to_owned(),
            // reading a byte slice cannot fail; an all-zero key is never produced and never matches a stored row
            Err(_) => "0".repeat(64),
        }
    }
}

/// A stored cache row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCacheEntry {
    pub key_sha256: String,
    pub model_id: String,
    pub provider_id: String,
    pub device_arch: String,
    pub runtime_version: String,
    pub compiler_version: String,
    pub driver_version: String,
    pub precision: String,
    pub profile: String,
    pub artifact_path: String,
    pub artifact_sha256: String,
    pub size_bytes: i64,
    pub compile_ms: i64,
    pub created_ms: i64,
    pub last_used_ms: i64,
    /// `ready` or `invalid`.
    pub state: String,
}

/// A compiled binary to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEngineCacheEntry {
    pub key_sha256: String,
    pub model_id: String,
    pub provider_id: String,
    pub device_arch: String,
    pub runtime_version: String,
    pub compiler_version: String,
    pub driver_version: String,
    pub precision: String,
    pub profile: String,
    pub artifact_path: String,
    pub artifact_sha256: String,
    pub size_bytes: i64,
    pub compile_ms: i64,
}

fn entry_from(row: &Row) -> Result<EngineCacheEntry, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt("ai.engine_cache", e);
    Ok(EngineCacheEntry {
        key_sha256: row.try_get("key_sha256").map_err(get)?,
        model_id: row.try_get("model_id").map_err(get)?,
        provider_id: row.try_get("provider_id").map_err(get)?,
        device_arch: row.try_get("device_arch").map_err(get)?,
        runtime_version: row.try_get("runtime_version").map_err(get)?,
        compiler_version: row.try_get("compiler_version").map_err(get)?,
        driver_version: row.try_get("driver_version").map_err(get)?,
        precision: row.try_get("precision").map_err(get)?,
        profile: row.try_get("profile").map_err(get)?,
        artifact_path: row.try_get("artifact_path").map_err(get)?,
        artifact_sha256: row.try_get("artifact_sha256").map_err(get)?,
        size_bytes: row.try_get("size_bytes").map_err(get)?,
        compile_ms: row.try_get("compile_ms").map_err(get)?,
        created_ms: row.try_get("created_ms").map_err(get)?,
        last_used_ms: row.try_get("used_ms").map_err(get)?,
        state: row.try_get("state").map_err(get)?,
    })
}

fn check_vendor(vendor: &str) -> Result<(), StoreError> {
    if !vendor.is_empty() && vendor.len() <= 32 && vendor.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-') {
        Ok(())
    } else {
        Err(StoreError::Query { detail: "the cache vendor is 1 to 32 characters of a-z, 0-9, `_` and `-`".into() })
    }
}

/// The directory of one entry, `<root>/<vendor>/<key>`, created with mode 0700 (every missing level). Entries do not
/// move between vendors: the vendor is part of the path.
pub fn prepare_engine_cache_dir(root: &Path, vendor: &str, key: &str) -> Result<PathBuf, StoreError> {
    check_vendor(vendor)?;
    check_sha256("cache key", key)?;
    let dir = root.join(vendor).join(key);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| StoreError::Query { detail: format!("cannot create the cache directory: {e}") })?;
    Ok(dir)
}

/// Check that an entry may be loaded: its file lies inside the cache `root`, is a regular file (not a link), has the
/// recorded size, and its SHA-256 is the recorded one. `Err` names the reason; the caller then marks the entry
/// invalid ([`AiStore::invalidate_engine_cache`]), deletes the file and compiles again.
pub fn verify_engine_artifact(root: &Path, entry: &EngineCacheEntry) -> Result<(), String> {
    let root = fs::canonicalize(root).map_err(|e| format!("the cache root is not readable: {e}"))?;
    let path = Path::new(&entry.artifact_path);
    let meta = fs::symlink_metadata(path).map_err(|e| format!("the cache file is missing: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("the cache entry is not a regular file".into());
    }
    let real = fs::canonicalize(path).map_err(|e| format!("the cache file is not readable: {e}"))?;
    if !real.starts_with(&root) {
        return Err("the cache entry lies outside the cache root".into());
    }
    if i64::try_from(meta.len()).ok() != Some(entry.size_bytes) {
        return Err("the cache file has another size than recorded".into());
    }
    let (hash, _) = sha256_file(&real).map_err(|e| format!("the cache file cannot be hashed: {e}"))?;
    if hash.as_str() != entry.artifact_sha256 {
        return Err("the cache file has another SHA-256 than recorded".into());
    }
    Ok(())
}

impl AiStore {
    /// Record a compiled binary. One instance per key: when the key exists and is `ready`, nothing changes and the
    /// existing row is returned (a second, concurrent compile of the same key loses); an `invalid` row is replaced.
    pub async fn put_engine_cache(&self, new: &NewEngineCacheEntry) -> Result<EngineCacheEntry, StoreError> {
        check_sha256("cache key", &new.key_sha256)?;
        check_sha256("artifact sha256", &new.artifact_sha256)?;
        check_text("model id", &new.model_id, 1, 256)?;
        check_text("provider id", &new.provider_id, 1, 64)?;
        check_text("device architecture", &new.device_arch, 1, 128)?;
        check_text("runtime version", &new.runtime_version, 1, 128)?;
        check_text("compiler version", &new.compiler_version, 1, 128)?;
        check_text("driver version", &new.driver_version, 0, 128)?;
        check_text("precision", &new.precision, 1, 32)?;
        check_text("profile", &new.profile, 1, 64)?;
        check_text("artifact path", &new.artifact_path, 1, 4096)?;
        if new.size_bytes < 0 || new.compile_ms < 0 {
            return Err(StoreError::Query { detail: "the size and the compile time cannot be negative".into() });
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!(
            "INSERT INTO ai.engine_cache (key_sha256, model_id, provider_id, device_arch, runtime_version, compiler_version, driver_version, \
             precision, profile, artifact_path, artifact_sha256, size_bytes, compile_ms) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
             ON CONFLICT (key_sha256) DO UPDATE SET model_id = EXCLUDED.model_id, provider_id = EXCLUDED.provider_id, \
             device_arch = EXCLUDED.device_arch, runtime_version = EXCLUDED.runtime_version, compiler_version = EXCLUDED.compiler_version, \
             driver_version = EXCLUDED.driver_version, precision = EXCLUDED.precision, profile = EXCLUDED.profile, \
             artifact_path = EXCLUDED.artifact_path, artifact_sha256 = EXCLUDED.artifact_sha256, size_bytes = EXCLUDED.size_bytes, \
             compile_ms = EXCLUDED.compile_ms, created_at = now(), last_used_at = now(), state = 'ready' \
             WHERE ai.engine_cache.state = 'invalid' RETURNING {COLS}"
        );
        let written = client
            .query_opt(
                &sql,
                &[
                    &new.key_sha256,
                    &new.model_id,
                    &new.provider_id,
                    &new.device_arch,
                    &new.runtime_version,
                    &new.compiler_version,
                    &new.driver_version,
                    &new.precision,
                    &new.profile,
                    &new.artifact_path,
                    &new.artifact_sha256,
                    &new.size_bytes,
                    &new.compile_ms,
                ],
            )
            .await
            .map_err(postgres_error)?;
        if let Some(row) = written {
            return entry_from(&row);
        }
        let row = client.query_one(&format!("SELECT {COLS} FROM ai.engine_cache WHERE key_sha256 = $1"), &[&new.key_sha256]).await.map_err(postgres_error)?;
        entry_from(&row)
    }

    /// The entry with this key, whatever its state; `None`: not stored.
    pub async fn engine_cache_entry(&self, key: &str) -> Result<Option<EngineCacheEntry>, StoreError> {
        check_sha256("cache key", key)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt(&format!("SELECT {COLS} FROM ai.engine_cache WHERE key_sha256 = $1"), &[&key]).await.map_err(postgres_error)?;
        row.as_ref().map(entry_from).transpose()
    }

    /// A `ready` entry for a use: its last-used time moves to now. `None`: not stored or `invalid`. The caller
    /// verifies the file ([`verify_engine_artifact`]) before it loads it.
    pub async fn use_engine_cache(&self, key: &str) -> Result<Option<EngineCacheEntry>, StoreError> {
        check_sha256("cache key", key)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt(&format!("UPDATE ai.engine_cache SET last_used_at = now() WHERE key_sha256 = $1 AND state = 'ready' RETURNING {COLS}"), &[&key])
            .await
            .map_err(postgres_error)?;
        row.as_ref().map(entry_from).transpose()
    }

    /// Mark an entry `invalid` (its file failed the check); it is never loaded again. `false`: not stored.
    pub async fn invalidate_engine_cache(&self, key: &str) -> Result<bool, StoreError> {
        check_sha256("cache key", key)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        Ok(client.execute("UPDATE ai.engine_cache SET state = 'invalid' WHERE key_sha256 = $1", &[&key]).await.map_err(postgres_error)? > 0)
    }

    /// Delete an entry row (manual deletion in the UI, or after its file is gone). `false`: not stored.
    pub async fn delete_engine_cache(&self, key: &str) -> Result<bool, StoreError> {
        check_sha256("cache key", key)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        Ok(client.execute("DELETE FROM ai.engine_cache WHERE key_sha256 = $1", &[&key]).await.map_err(postgres_error)? > 0)
    }

    /// Every entry, the most recently used first (at most 1000).
    pub async fn engine_cache_entries(&self) -> Result<Vec<EngineCacheEntry>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(&format!("SELECT {COLS} FROM ai.engine_cache ORDER BY last_used_at DESC, key_sha256 LIMIT $1"), &[&MAX_ROWS])
            .await
            .map_err(postgres_error)?;
        rows.iter().map(entry_from).collect()
    }

    /// The bytes all rows stand for.
    pub async fn engine_cache_total_bytes(&self) -> Result<u64, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_one("SELECT COALESCE(sum(size_bytes), 0)::bigint FROM ai.engine_cache", &[]).await.map_err(postgres_error)?;
        let total: i64 = row.try_get(0).map_err(postgres_error)?;
        Ok(u64::try_from(total).unwrap_or(0))
    }

    /// Bring the cache under `limit_bytes`: delete the least recently used rows (invalid ones first) until the sum of
    /// the sizes fits, and return the deleted rows so the caller deletes their files. One transaction; a row that is
    /// deleted here is not loaded by anyone else afterwards.
    pub async fn evict_engine_cache(&self, limit_bytes: u64) -> Result<Vec<EngineCacheEntry>, StoreError> {
        let mut client = cfa4_store::ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(postgres_error)?;
        let rows = tx
            .query(&format!("SELECT {COLS} FROM ai.engine_cache ORDER BY (state = 'invalid') DESC, last_used_at ASC, key_sha256 FOR UPDATE"), &[])
            .await
            .map_err(postgres_error)?;
        let entries = rows.iter().map(entry_from).collect::<Result<Vec<_>, _>>()?;
        let mut total: u64 = entries.iter().map(|e| u64::try_from(e.size_bytes).unwrap_or(0)).sum();
        let mut removed = Vec::new();
        for entry in entries {
            if total <= limit_bytes && entry.state != "invalid" {
                break;
            }
            total = total.saturating_sub(u64::try_from(entry.size_bytes).unwrap_or(0));
            tx.execute("DELETE FROM ai.engine_cache WHERE key_sha256 = $1", &[&entry.key_sha256]).await.map_err(postgres_error)?;
            removed.push(entry);
        }
        tx.commit().await.map_err(postgres_error)?;
        Ok(removed)
    }
}

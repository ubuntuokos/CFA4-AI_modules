//! The TensorRT engine cache of the ONNX jobs (CFA4-MODEL-RUNTIME-MANAGER-001 3.2, MR-29 c).
//!
//! `ai.engine_cache` (MR-17) is the index. The files ONNX Runtime writes are packed into **one** bundle
//! `<root>/nvidia/<key>/engine.bundle`, whose size and SHA-256 the row records. A later job unpacks the
//! bundle, only after it passed [`verify_engine_artifact`], into a fresh directory of its own and hands
//! that to the worker: nothing that was not recorded is ever loaded. A damaged entry is marked invalid and
//! the engine is built again. Every case is written to the report; a cache that cannot be used never
//! stops a job.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cfa4_ai_models::sha256_file;
use cfa4_ai_store::{
    AiStore, DEFAULT_ENGINE_CACHE_LIMIT_BYTES, EngineCacheEntry, EngineCacheKeyInput, NewEngineCacheEntry, prepare_engine_cache_dir, verify_engine_artifact,
};

const VENDOR: &str = "nvidia";
const BUNDLE: &str = "engine.bundle";
const PROVIDER: &str = "onnxruntime-tensorrt";
/// Longest file name accepted in a bundle.
const MAX_NAME: usize = 255;
/// Most files in one bundle.
const MAX_FILES: usize = 1024;

/// `${XDG_CACHE_HOME:-$HOME/.cache}/cfa4/engines`; relative values are ignored.
#[must_use]
pub fn default_root() -> Option<PathBuf> {
    let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    dir("XDG_CACHE_HOME").or_else(|| dir("HOME").map(|h| h.join(".cache"))).map(|c| c.join("cfa4/engines"))
}

/// The TensorRT the system's loader would give the worker (its environment is cleared, so only the
/// system paths count): the version in the file name of `libnvinfer`. `None` if it cannot be told.
#[must_use]
pub fn tensorrt_version() -> Option<String> {
    let listing = std::process::Command::new("/sbin/ldconfig").arg("-p").output().ok()?;
    let listing = String::from_utf8_lossy(&listing.stdout);
    let library = listing.lines().filter(|l| l.trim_start().starts_with("libnvinfer.so.")).find_map(|l| l.split("=> ").nth(1))?;
    version_of(&fs::canonicalize(library.trim()).ok()?)
}

/// `…/libnvinfer.so.11.4.0` → `11.4.0`; a name without a full version is not enough.
fn version_of(library: &Path) -> Option<String> {
    let version = library.file_name()?.to_str()?.strip_prefix("libnvinfer.so.")?;
    let full = version.split('.').count() >= 3 && version.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    full.then(|| version.to_owned())
}

/// What the key of one job's engine is made of.
pub struct Target {
    pub model_id: String,
    pub model_sha256: String,
    pub runtime_version: String,
    pub compiler_version: String,
    pub driver_version: String,
    pub device_arch: String,
    pub shape: Vec<usize>,
}

impl Target {
    fn key_input(&self) -> EngineCacheKeyInput {
        EngineCacheKeyInput {
            model_sha256: self.model_sha256.clone(),
            provider_id: PROVIDER.into(),
            runtime_version: self.runtime_version.clone(),
            compiler_version: self.compiler_version.clone(),
            driver_version: self.driver_version.clone(),
            device_arch: self.device_arch.clone(),
            // the opset is part of the model file, which the key already covers
            opset: "model".into(),
            input_shapes: vec![self.shape.iter().map(ToString::to_string).collect::<Vec<_>>().join("x")],
            precision: "fp32".into(),
            profile: "default".into(),
            options: BTreeMap::new(),
        }
    }
}

/// The cache directory of one run.
pub struct Use {
    target: Target,
    key: String,
    root: PathBuf,
    entry_dir: PathBuf,
    /// The directory the worker gets; removed by [`Use::finish`].
    pub dir: PathBuf,
    /// The names unpacked from a verified entry; `None` when the engine has to be built.
    loaded: Option<BTreeSet<String>>,
}

/// Prepares the directory of one run: filled from the recorded entry if that passes the check, else empty.
///
/// # Errors
/// When the directory or the database cannot be used; the job then runs without a cache.
pub async fn open(ai: &AiStore, root: &Path, target: Target, notes: &mut Vec<String>) -> Result<Use, String> {
    static RUN: AtomicU64 = AtomicU64::new(0);
    let key = target.key_input().key();
    let entry_dir = prepare_engine_cache_dir(root, VENDOR, &key).map_err(|e| e.to_string())?;
    let dir = entry_dir.join(format!("run-{}-{}", std::process::id(), RUN.fetch_add(1, Ordering::Relaxed)));
    fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| format!("cannot create the run directory: {e}"))?;
    let mut used = Use { target, key, root: root.to_path_buf(), entry_dir, dir, loaded: None };
    if let Some(entry) = ai.use_engine_cache(&used.key).await.map_err(|e| e.to_string())? {
        match unpack_verified(&used.root, &entry, &used.dir) {
            Ok(names) => {
                notes.push("engine cache: a recorded engine was verified and loaded".into());
                used.loaded = Some(names);
            }
            Err(why) => {
                ai.invalidate_engine_cache(&used.key).await.map_err(|e| e.to_string())?;
                notes.push(format!("engine cache: the recorded engine is not usable ({why}); it is built again"));
                // nothing of a half unpacked bundle stays
                empty(&used.dir).map_err(|e| format!("cannot empty the run directory: {e}"))?;
            }
        }
    }
    Ok(used)
}

impl Use {
    /// After the run: records what a successful build wrote, then removes the run directory.
    pub async fn finish(self, ai: &AiStore, succeeded: bool, compile_ms: Option<u64>, notes: &mut Vec<String>) {
        if succeeded {
            match self.record(ai, compile_ms).await {
                Ok(Some(note)) => notes.push(note),
                Ok(None) => {}
                Err(why) => notes.push(format!("engine cache: the engine was not stored ({why})")),
            }
        }
        if let Err(e) = fs::remove_dir_all(&self.dir) {
            notes.push(format!("engine cache: the run directory was not removed ({e})"));
        }
    }

    async fn record(&self, ai: &AiStore, compile_ms: Option<u64>) -> Result<Option<String>, String> {
        let names = file_names(&self.dir)?;
        match &self.loaded {
            // the provider found what it needed
            Some(loaded) if names.is_subset(loaded) => return Ok(None),
            // it built something else beside the loaded files: the entry is replaced
            Some(_) => {
                ai.invalidate_engine_cache(&self.key).await.map_err(|e| e.to_string())?;
            }
            None => {}
        }
        if names.is_empty() {
            return Err("the provider wrote no file".into());
        }
        let temp = self.entry_dir.join(format!(".{BUNDLE}.{}", std::process::id()));
        pack(&self.dir, &names, &temp)?;
        let bundle = self.entry_dir.join(BUNDLE);
        fs::rename(&temp, &bundle).map_err(|e| e.to_string())?;
        let (hash, size) = sha256_file(&bundle).map_err(|e| e.to_string())?;
        let t = &self.target;
        ai.put_engine_cache(&NewEngineCacheEntry {
            key_sha256: self.key.clone(),
            model_id: t.model_id.clone(),
            provider_id: PROVIDER.into(),
            device_arch: t.device_arch.clone(),
            runtime_version: t.runtime_version.clone(),
            compiler_version: t.compiler_version.clone(),
            driver_version: t.driver_version.clone(),
            precision: "fp32".into(),
            profile: "default".into(),
            artifact_path: bundle.to_str().ok_or("the cache path is not UTF-8")?.to_owned(),
            artifact_sha256: hash.as_str().to_owned(),
            size_bytes: i64::try_from(size).map_err(|_| "the engine is too large")?,
            compile_ms: compile_ms.and_then(|ms| i64::try_from(ms).ok()).unwrap_or(0),
        })
        .await
        .map_err(|e| e.to_string())?;
        for gone in ai.evict_engine_cache(DEFAULT_ENGINE_CACHE_LIMIT_BYTES).await.map_err(|e| e.to_string())? {
            remove_entry_file(&gone);
        }
        Ok(Some("engine cache: the built engine was stored".into()))
    }
}

/// Removes the file of an evicted row: only a regular file in a directory named after the row's key.
fn remove_entry_file(entry: &EngineCacheEntry) {
    let path = Path::new(&entry.artifact_path);
    let ours = path.is_absolute()
        && path.parent().and_then(Path::file_name).is_some_and(|d| d == entry.key_sha256.as_str())
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    if ours && fs::remove_file(path).is_ok() {
        // the directory goes too if nothing else is in it
        let _ = path.parent().map(fs::remove_dir);
    }
}

fn empty(dir: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        fs::remove_file(entry?.path())?;
    }
    Ok(())
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// The regular files directly in `dir`.
fn file_names(dir: &Path) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            return Err("the provider wrote something that is not a file".into());
        }
        let name = entry.file_name().into_string().map_err(|_| "a file name is not UTF-8")?;
        if !plain_name(&name) || names.len() >= MAX_FILES {
            return Err("unexpected files in the run directory".into());
        }
        names.insert(name);
    }
    Ok(names)
}

/// For every file: name length (u32 LE), name, size (u64 LE), bytes.
fn pack(dir: &Path, names: &BTreeSet<String>, bundle: &Path) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let _ = fs::remove_file(bundle);
    let mut out = BufWriter::new(OpenOptions::new().write(true).create_new(true).mode(0o600).open(bundle).map_err(text)?);
    for name in names {
        let file = File::open(dir.join(name)).map_err(text)?;
        let size = file.metadata().map_err(text)?.len();
        out.write_all(&u32::try_from(name.len()).map_err(|e| e.to_string())?.to_le_bytes()).map_err(text)?;
        out.write_all(name.as_bytes()).map_err(text)?;
        out.write_all(&size.to_le_bytes()).map_err(text)?;
        if std::io::copy(&mut file.take(size), &mut out).map_err(text)? != size {
            return Err("a file changed while it was packed".into());
        }
    }
    out.flush().map_err(text)
}

/// Checks the entry, then writes its files into the empty `dir`.
fn unpack_verified(root: &Path, entry: &EngineCacheEntry, dir: &Path) -> Result<BTreeSet<String>, String> {
    verify_engine_artifact(root, entry)?;
    let text = |e: std::io::Error| format!("the bundle cannot be unpacked: {e}");
    let mut input = BufReader::new(File::open(&entry.artifact_path).map_err(text)?);
    let mut names = BTreeSet::new();
    loop {
        let mut length = [0u8; 4];
        match input.read_exact(&mut length) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(text(e)),
        }
        let length = usize::try_from(u32::from_le_bytes(length)).map_err(|e| e.to_string())?;
        if length > MAX_NAME || names.len() >= MAX_FILES {
            return Err("the bundle is not well formed".into());
        }
        let mut name = vec![0u8; length];
        input.read_exact(&mut name).map_err(text)?;
        let name = String::from_utf8(name).ok().filter(|n| plain_name(n)).ok_or("the bundle names a file it may not write")?;
        let mut size = [0u8; 8];
        input.read_exact(&mut size).map_err(text)?;
        let size = u64::from_le_bytes(size);
        let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(&name)).map_err(text)?;
        if std::io::copy(&mut (&mut input).take(size), &mut out).map_err(text)? != size {
            return Err("the bundle ends too early".into());
        }
        names.insert(name);
    }
    if names.is_empty() {
        return Err("the bundle is empty".into());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn only_a_full_library_version_names_the_tensorrt() {
        assert_eq!(version_of(Path::new("/usr/lib/libnvinfer.so.11.4.0")).as_deref(), Some("11.4.0"));
        for name in ["/usr/lib/libnvinfer.so.11", "/usr/lib/libnvinfer.so", "/usr/lib/libnvinfer.so.11.x.0", "/usr/lib/libother.so.1.2.3"] {
            assert_eq!(version_of(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn the_key_changes_with_every_compile_input() {
        let target = || Target {
            model_id: "m".into(),
            model_sha256: "a".repeat(64),
            runtime_version: "1.31.0".into(),
            compiler_version: "11.4.0".into(),
            driver_version: "620.1".into(),
            device_arch: "A4000".into(),
            shape: vec![1, 3, 512, 512],
        };
        let base = target().key_input().key();
        assert_eq!(base, target().key_input().key());
        let mut changed = [target(), target(), target(), target()];
        changed[0].compiler_version = "11.5.0".into();
        changed[1].driver_version = "621.0".into();
        changed[2].shape = vec![1, 3, 512, 256];
        changed[3].device_arch = "A1000".into();
        assert!(changed.iter().all(|t| t.key_input().key() != base));
    }

    fn entry(path: &Path) -> EngineCacheEntry {
        let (hash, size) = sha256_file(path).unwrap();
        EngineCacheEntry {
            key_sha256: "a".repeat(64),
            model_id: "m".into(),
            provider_id: PROVIDER.into(),
            device_arch: "d".into(),
            runtime_version: "r".into(),
            compiler_version: "c".into(),
            driver_version: "v".into(),
            precision: "fp32".into(),
            profile: "default".into(),
            artifact_path: path.to_str().unwrap().into(),
            artifact_sha256: hash.as_str().into(),
            size_bytes: i64::try_from(size).unwrap(),
            compile_ms: 1,
            created_ms: 0,
            last_used_ms: 0,
            state: "ready".into(),
        }
    }

    #[test]
    fn a_bundle_brings_back_the_files_and_a_changed_one_gives_nothing() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        fs::write(from.join("a.engine"), b"engine").unwrap();
        fs::write(from.join("a.profile"), b"").unwrap();
        let bundle = root.path().join(BUNDLE);
        pack(&from, &file_names(&from).unwrap(), &bundle).unwrap();
        let recorded = entry(&bundle);
        let names = unpack_verified(root.path(), &recorded, &to).unwrap();
        assert_eq!(names, file_names(&from).unwrap());
        assert_eq!(fs::read(to.join("a.engine")).unwrap(), b"engine");
        empty(&to).unwrap();
        let mut bytes = fs::read(&bundle).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&bundle, bytes).unwrap();
        assert!(unpack_verified(root.path(), &recorded, &to).unwrap_err().contains("SHA-256"));
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
    }

    #[test]
    fn a_bundle_cannot_write_outside_its_directory() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("to");
        fs::create_dir(&to).unwrap();
        let bundle = root.path().join(BUNDLE);
        let mut bytes = 5u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(b"../up");
        bytes.extend_from_slice(&0u64.to_le_bytes());
        fs::write(&bundle, bytes).unwrap();
        assert!(unpack_verified(root.path(), &entry(&bundle), &to).unwrap_err().contains("may not write"));
        assert!(!root.path().join("up").exists());
    }
}

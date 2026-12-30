//! An installed model folder in a store (CFA4-MODEL-MANAGER-001 15.3/E.5–7, ST-5): its descriptor
//! `cfa4-models/.packages/<digest>.json`, and the library view `cfa4-models/.views/<digest>/` with
//! the original names, hard-linked to the store files. The view is not a second copy and can be
//! built again at any time. A file that another package or model uses is never deleted or moved
//! away from the store it is used in.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::error::ModelError;
use crate::hash::{Sha256Hex, sha256_file};
use crate::location::{SPACE_MARGIN, StoreLocation, free_space};
use crate::manifest::{MAX_MANIFEST_BYTES, ModelManifest};

/// Most descriptors read from one store.
pub const MAX_PACKAGES: usize = 4096;

fn io(e: impl std::fmt::Display) -> ModelError {
    ModelError::Io(e.to_string())
}

fn invalid(reason: &'static str) -> ModelError {
    ModelError::Invalid { field: "model package", reason }
}

fn descriptors(store: &StoreLocation) -> PathBuf {
    store.store_dir().join(".packages")
}

fn descriptor(store: &StoreLocation, digest: &Sha256Hex) -> PathBuf {
    descriptors(store).join(format!("{}.json", digest.as_str()))
}

/// Where the view of a package is.
pub fn view_path(store: &StoreLocation, digest: &Sha256Hex) -> PathBuf {
    store.store_dir().join(".views").join(digest.as_str())
}

/// Whether the store's file system can hard-link, which a model of several files needs.
pub fn can_link(store: &StoreLocation) -> bool {
    let stem = format!("link-probe-{}", std::process::id());
    let (a, b) = (store.staging_dir().join(&stem), store.staging_dir().join(format!("{stem}.2")));
    let ok = fs::write(&a, b"probe").is_ok() && fs::hard_link(&a, &b).is_ok();
    let _ = fs::remove_file(&a);
    let _ = fs::remove_file(&b);
    ok
}

pub(crate) fn no_links() -> ModelError {
    invalid("this file system has no hard links (for example exFAT): choose another store for a model of several files")
}

/// The descriptor of an installed package.
pub fn read_package(store: &StoreLocation, digest: &Sha256Hex) -> Result<ModelManifest, ModelError> {
    let file = fs::File::open(descriptor(store, digest)).map_err(|_| invalid("not installed in this store"))?;
    let mut text = String::new();
    file.take(MAX_MANIFEST_BYTES as u64 + 1).read_to_string(&mut text).map_err(io)?;
    let manifest = ModelManifest::parse(&text)?;
    if &manifest.digest()? != digest {
        return Err(invalid("the descriptor does not match its name"));
    }
    Ok(manifest)
}

/// Writes the descriptor of a package whose files are in the store.
pub(crate) fn write_package(store: &StoreLocation, manifest: &ModelManifest) -> Result<(), ModelError> {
    let digest = manifest.digest()?;
    let text = serde_json::to_string(manifest).map_err(io)?;
    fs::create_dir_all(descriptors(store)).map_err(io)?;
    let temp = descriptors(store).join(format!("{}.new", digest.as_str()));
    let mut file = fs::File::create(&temp).map_err(io)?;
    file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(io)?;
    fs::rename(&temp, descriptor(store, &digest)).map_err(io)
}

/// The digests of the packages installed in a store, sorted.
pub fn packages(store: &StoreLocation) -> Vec<Sha256Hex> {
    let Ok(entries) = fs::read_dir(descriptors(store)) else { return Vec::new() };
    let mut out: Vec<Sha256Hex> = entries
        .flatten()
        .take(MAX_PACKAGES)
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).and_then(|n| Sha256Hex::parse(n).ok()))
        .collect();
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out
}

/// Hashes used by the packages of a store other than `except`. A descriptor that cannot be read
/// makes this fail, so nothing it might use is deleted.
fn used_by_others(store: &StoreLocation, except: &Sha256Hex) -> Result<BTreeSet<String>, ModelError> {
    let mut used = BTreeSet::new();
    for other in packages(store).iter().filter(|d| *d != except) {
        used.extend(read_package(store, other)?.files().iter().map(|f| f.sha256.as_str().to_owned()));
    }
    Ok(used)
}

/// Builds the view again from the store files (whatever was there is replaced).
pub fn build_view(store: &StoreLocation, digest: &Sha256Hex) -> Result<PathBuf, ModelError> {
    let manifest = read_package(store, digest)?;
    let view = view_path(store, digest);
    let temp = view.with_extension("new");
    remove_dir(&temp)?;
    let linked = (|| {
        for f in manifest.files() {
            let source = store.store_path(&f.sha256);
            let meta = fs::symlink_metadata(&source).map_err(|_| invalid("a file of the package is missing from the store"))?;
            let to = temp.join(&f.file_name);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            fs::hard_link(&source, &to).map_err(|_| no_links())?;
            // A store file is never written again; the view shares it.
            let mut rights = meta.permissions();
            rights.set_readonly(true);
            fs::set_permissions(&source, rights).map_err(io)?;
        }
        remove_dir(&view)?;
        fs::rename(&temp, &view).map_err(io)
    })();
    if linked.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    linked.map(|()| view)
}

fn remove_dir(dir: &Path) -> Result<(), ModelError> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(e)),
        _ => Ok(()),
    }
}

/// The folder a runner gets: the view, built if needed, with every file checked against the
/// descriptor. A package that was never installed (quarantined or unfinished) has none.
pub fn open_for_runner(store: &StoreLocation, digest: &Sha256Hex) -> Result<PathBuf, ModelError> {
    let manifest = read_package(store, digest)?;
    if store.quarantine_dir().join(digest.as_str()).exists() {
        return Err(invalid("quarantined"));
    }
    let view = view_path(store, digest);
    if manifest.verify(&view).is_ok() {
        return Ok(view);
    }
    build_view(store, digest)?;
    manifest.verify(&view)?;
    Ok(view)
}

/// Deletes a package: its view, its descriptor and the files nothing else uses. `keep` says whether
/// another installed model uses a file. Returns the hashes of the deleted files.
pub fn remove_package(store: &StoreLocation, digest: &Sha256Hex, keep: &dyn Fn(&Sha256Hex) -> bool) -> Result<Vec<Sha256Hex>, ModelError> {
    let manifest = read_package(store, digest)?;
    let used = used_by_others(store, digest)?;
    remove_dir(&view_path(store, digest))?;
    fs::remove_file(descriptor(store, digest)).map_err(io)?;
    let mut gone = Vec::new();
    for f in manifest.files() {
        if used.contains(f.sha256.as_str()) || keep(&f.sha256) || gone.contains(&f.sha256) {
            continue;
        }
        match fs::remove_file(store.store_path(&f.sha256)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
            _ => gone.push(f.sha256.clone()),
        }
    }
    Ok(gone)
}

/// Deletes the file of a single-file model unless a package or another model uses it.
pub fn remove_file(store: &StoreLocation, hash: &Sha256Hex, keep: &dyn Fn(&Sha256Hex) -> bool) -> Result<bool, ModelError> {
    // no package has this digest, so every package counts
    if keep(hash) || used_by_others(store, hash)?.contains(hash.as_str()) {
        return Ok(false);
    }
    match fs::remove_file(store.store_path(hash)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(e)),
    }
}

/// What a package move did with the files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MovedPackage {
    /// Files that left the source store.
    pub moved: Vec<Sha256Hex>,
    /// Files now in both stores, because something else in the source uses them.
    pub copied: Vec<Sha256Hex>,
}

/// Moves every file of a package together and builds the view in the target. The source is only
/// touched after every file is in the target and checked.
pub fn move_package(from: &StoreLocation, to: &StoreLocation, digest: &Sha256Hex, keep: &dyn Fn(&Sha256Hex) -> bool) -> Result<MovedPackage, ModelError> {
    if from.root() == to.root() {
        return Err(invalid("the target is the same store"));
    }
    let manifest = read_package(from, digest)?;
    if !can_link(to) {
        return Err(no_links());
    }
    let mut needed = 0u64;
    for f in manifest.files() {
        if !to.store_path(&f.sha256).exists() {
            needed = needed.saturating_add(f.size_bytes);
        }
    }
    if free_space(to.root())? < needed.saturating_add(SPACE_MARGIN) {
        return Err(invalid("not enough free space in the target store"));
    }
    for f in manifest.files() {
        let target = to.store_path(&f.sha256);
        if target.exists() {
            if sha256_file(&target)?.0 != f.sha256 {
                return Err(ModelError::BadHash);
            }
            continue;
        }
        let temp = to.staging_dir().join(format!("{}.moving", f.sha256.as_str()));
        let copied = (|| {
            fs::copy(from.store_path(&f.sha256), &temp).map_err(io)?;
            if sha256_file(&temp)?.0 != f.sha256 {
                return Err(ModelError::BadHash);
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            fs::rename(&temp, &target).map_err(io)
        })();
        if let Err(e) = copied {
            let _ = fs::remove_file(&temp);
            return Err(e);
        }
    }
    write_package(to, &manifest)?;
    build_view(to, digest)?;
    let gone = remove_package(from, digest, keep)?;
    let mut copied: Vec<Sha256Hex> = manifest.files().iter().map(|f| f.sha256.clone()).filter(|h| !gone.contains(h)).collect();
    copied.dedup();
    Ok(MovedPackage { moved: gone, copied })
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;

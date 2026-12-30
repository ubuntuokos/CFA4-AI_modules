//! Explicit move of stored models between stores (plan §3, AC-25: "the move only on an explicit command").
//!
//! Nothing here runs on its own: the caller (a user command) names the model, the source store and
//! the target store. Every file is hash-checked before and after, the target needs room for the model,
//! a model in use is refused, an existing target copy is never overwritten, and the source copy is
//! removed only after the target copy is verified. On any failure the source stays as it was.

use std::fs;
use std::path::PathBuf;

use crate::error::ModelError;
use crate::hash::{Sha256Hex, sha256_file};
use crate::location::{SPACE_MARGIN, StoreLocation, free_space};
use crate::view;

fn io(e: impl std::fmt::Display) -> ModelError {
    ModelError::Io(e.to_string())
}

/// What a move did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
    /// The model now lives at this path in the target store; the source copy is gone.
    To(PathBuf),
    /// The target already held a verified copy (one copy per hash); the source copy was dropped.
    AlreadyThere(PathBuf),
}

/// Moves one model (by hash) from `from` to `to`. `in_use` tells whether a running job uses it.
pub fn move_model(from: &StoreLocation, to: &StoreLocation, hash: &Sha256Hex, in_use: &dyn Fn(&Sha256Hex) -> bool) -> Result<Moved, ModelError> {
    if from.root() == to.root() {
        return Err(ModelError::Invalid { field: "target store", reason: "same as the source store" });
    }
    if in_use(hash) {
        return Err(ModelError::InUse(hash.as_str().to_owned()));
    }
    let src = from.store_path(hash);
    if !src.is_file() {
        return Err(ModelError::Invalid { field: "model", reason: "not in the source store" });
    }
    let (actual, size) = sha256_file(&src)?;
    if &actual != hash {
        return Err(ModelError::BadHash);
    }
    let dst = to.store_path(hash);
    if dst.exists() {
        let (there, _) = sha256_file(&dst)?;
        if &there != hash {
            return Err(ModelError::Duplicate(hash.as_str().to_owned()));
        }
        fs::remove_file(&src).map_err(io)?;
        return Ok(Moved::AlreadyThere(dst));
    }
    if free_space(to.root())? < size.saturating_add(SPACE_MARGIN) {
        return Err(ModelError::Invalid { field: "target store", reason: "not enough free space" });
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(io)?;
    }
    // Same file system: one rename. Otherwise copy into target staging, verify, rename, then drop the source.
    if fs::rename(&src, &dst).is_ok() {
        return Ok(Moved::To(dst));
    }
    let tmp = to.staging_dir().join(format!("{}.moving", hash.as_str()));
    let result = (|| {
        fs::copy(&src, &tmp).map_err(io)?;
        let (copied, _) = sha256_file(&tmp)?;
        if &copied != hash {
            return Err(ModelError::BadHash);
        }
        fs::rename(&tmp, &dst).map_err(io)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::remove_file(&src).map_err(io)?;
    Ok(Moved::To(dst))
}

/// Hashes of the models in a store (file names under `cfa4-models/<xx>/` that are valid SHA-256).
pub fn stored_hashes(loc: &StoreLocation) -> Vec<Sha256Hex> {
    let mut out = Vec::new();
    let Ok(dirs) = fs::read_dir(loc.store_dir()) else { return out };
    for d in dirs.flatten() {
        // `.packages` and `.views` are not file folders
        if d.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(files) = fs::read_dir(d.path()) else { continue };
        for f in files.flatten() {
            if let Some(h) = f.file_name().to_str().and_then(|n| Sha256Hex::parse(n).ok()) {
                out.push(h);
            }
        }
    }
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out
}

fn package_busy(store: &StoreLocation, digest: &Sha256Hex, in_use: &dyn Fn(&Sha256Hex) -> bool) -> Result<bool, ModelError> {
    Ok(in_use(digest) || view::read_package(store, digest)?.files().iter().any(|f| in_use(&f.sha256)))
}

/// Moves every model of `from` to `to` (a whole-store move on explicit command). Stops at the first
/// error; models already moved stay moved, the rest stay in the source. Returns the hashes moved.
pub fn move_all(from: &StoreLocation, to: &StoreLocation, in_use: &dyn Fn(&Sha256Hex) -> bool) -> Result<Vec<Sha256Hex>, ModelError> {
    let mut done = Vec::new();
    // model folders first, each as a whole
    for digest in view::packages(from) {
        if package_busy(from, &digest, in_use)? {
            return Err(ModelError::InUse(digest.as_str().to_owned()));
        }
        done.extend(view::move_package(from, to, &digest, &|_| false)?.moved);
    }
    for h in stored_hashes(from) {
        move_model(from, to, &h, in_use)?;
        done.push(h);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::sha256_reader;
    use crate::location::Promoted;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn store() -> StoreLocation {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("cfa4-mv-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&p).unwrap();
        StoreLocation::choose(&p, 0).unwrap()
    }

    fn put(loc: &StoreLocation, data: &[u8]) -> Sha256Hex {
        fs::write(loc.staging_dir().join("m.part"), data).unwrap();
        let h = sha256_reader(data).unwrap().0;
        assert!(matches!(loc.promote("m.part", &h).unwrap(), Promoted::Stored(_)));
        h
    }

    const FREE: &dyn Fn(&Sha256Hex) -> bool = &|_| false;

    #[test]
    fn move_one_model() {
        let (a, b) = (store(), store());
        let h = put(&a, b"weights");
        let Moved::To(p) = move_model(&a, &b, &h, FREE).unwrap() else { panic!("not moved") };
        assert_eq!(fs::read(p).unwrap(), b"weights");
        assert!(!a.store_path(&h).exists());
    }

    #[test]
    fn same_store_and_missing_model_are_refused() {
        let (a, b) = (store(), store());
        let h = put(&a, b"x");
        assert!(move_model(&a, &a, &h, FREE).is_err());
        let other = sha256_reader(&b"other"[..]).unwrap().0;
        assert!(move_model(&a, &b, &other, FREE).is_err());
        assert!(a.store_path(&h).exists());
    }

    #[test]
    fn model_in_use_stays() {
        let (a, b) = (store(), store());
        let h = put(&a, b"busy");
        assert!(matches!(move_model(&a, &b, &h, &|_| true), Err(ModelError::InUse(_))));
        assert!(a.store_path(&h).exists() && !b.store_path(&h).exists());
    }

    #[test]
    fn corrupt_source_is_not_moved() {
        let (a, b) = (store(), store());
        let h = put(&a, b"good");
        fs::write(a.store_path(&h), b"bad!").unwrap();
        assert_eq!(move_model(&a, &b, &h, FREE), Err(ModelError::BadHash));
        assert!(!b.store_path(&h).exists());
    }

    #[test]
    fn existing_target_is_never_overwritten() {
        let (a, b) = (store(), store());
        let h = put(&a, b"same");
        put(&b, b"same");
        assert!(matches!(move_model(&a, &b, &h, FREE), Ok(Moved::AlreadyThere(_))));
        // A wrong file at the target path is a conflict, and the source stays.
        let h2 = put(&a, b"second");
        fs::create_dir_all(b.store_path(&h2).parent().unwrap()).unwrap();
        fs::write(b.store_path(&h2), b"imposter").unwrap();
        assert!(matches!(move_model(&a, &b, &h2, FREE), Err(ModelError::Duplicate(_))));
        assert!(a.store_path(&h2).exists());
        assert_eq!(fs::read(b.store_path(&h2)).unwrap(), b"imposter");
    }

    #[test]
    fn move_all_moves_every_model_and_stops_on_use() {
        let (a, b) = (store(), store());
        let h1 = put(&a, b"one");
        let h2 = put(&a, b"two");
        let busy = h2.clone();
        assert!(move_all(&a, &b, &move |h| *h == busy).is_err());
        let left = stored_hashes(&a);
        assert!(left.contains(&h2));
        let done = move_all(&a, &b, FREE).unwrap();
        assert!(done.len() <= 2 && stored_hashes(&a).is_empty());
        assert!(b.store_path(&h1).exists() && b.store_path(&h2).exists());
    }
}

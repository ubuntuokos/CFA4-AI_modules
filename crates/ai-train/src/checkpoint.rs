//! The Checkpoint Manager: atomic, verified checkpoints in a run directory (plan sections 8, 14).
//!
//! The worker writes `<name>.part`. The core checks the safetensors header, hashes the bytes,
//! syncs the file, renames it to its final name and only then writes `<weights>.json`, the
//! manifest. The manifest is the commit marker: a checkpoint without a manifest, a `.part` left by
//! a killed worker, or a file whose SHA-256 no longer matches is never valid. Stopping or killing a
//! run therefore never leaves a half-written checkpoint that looks valid.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::TrainError;
use crate::protocol::{ResumeFrom, check_file_name};
use crate::safetensors;

const PART: &str = ".part";
const MANIFEST: &str = ".json";
/// A manifest is a few hundred bytes; anything larger is not ours.
const MAX_MANIFEST: u64 = 64 * 1024;

/// A verified checkpoint: the weights, and the optimizer state needed to resume exactly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub step: u64,
    pub weights_path: PathBuf,
    pub weights_sha256: String,
    pub size_bytes: u64,
    pub optimizer_path: Option<PathBuf>,
    pub optimizer_sha256: Option<String>,
}

impl Checkpoint {
    /// The message that restarts a worker from this checkpoint. A checkpoint without optimizer
    /// state cannot resume a run exactly and is refused.
    pub fn resume_from(&self) -> Result<ResumeFrom, TrainError> {
        let (Some(path), Some(sha)) = (&self.optimizer_path, &self.optimizer_sha256) else {
            return Err(TrainError::checkpoint("no optimizer state: this checkpoint cannot resume a run"));
        };
        Ok(ResumeFrom {
            step: self.step,
            weights_path: path_text(&self.weights_path)?,
            weights_sha256: self.weights_sha256.clone(),
            optimizer_path: path_text(path)?,
            optimizer_sha256: sha.clone(),
        })
    }

    /// Hash both files again and compare with the recorded values (done before every resume).
    pub fn verify(&self) -> Result<(), TrainError> {
        if sha256_file(&self.weights_path)? != self.weights_sha256 {
            return Err(TrainError::checkpoint(format!("weights of step {} changed on disk", self.step)));
        }
        if let (Some(path), Some(sha)) = (&self.optimizer_path, &self.optimizer_sha256)
            && &sha256_file(path)? != sha
        {
            return Err(TrainError::checkpoint(format!("optimizer state of step {} changed on disk", self.step)));
        }
        Ok(())
    }
}

fn path_text(path: &Path) -> Result<String, TrainError> {
    path.to_str().map(str::to_owned).ok_or_else(|| TrainError::checkpoint("path is not UTF-8"))
}

/// SHA-256 of a file, streamed (a checkpoint can be larger than memory).
pub fn sha256_file(path: &Path) -> Result<String, TrainError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(buf.get(..n).unwrap_or_default());
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The directory of one run.
#[derive(Clone, Debug)]
pub struct RunDir {
    root: PathBuf,
}

impl RunDir {
    /// Create the directory (and parents) if it does not exist.
    pub fn create(root: impl Into<PathBuf>) -> Result<Self, TrainError> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root: root.canonicalize()? })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Remove every `*.part` file: leftovers of a worker that was killed mid-write.
    pub fn sweep_parts(&self) -> Result<usize, TrainError> {
        let mut removed = 0;
        for entry in fs::read_dir(&self.root)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "part") && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Verify and commit the files a worker reported as `<name>.part`.
    pub fn promote(&self, step: u64, weights_file: &str, optimizer_file: Option<&str>) -> Result<Checkpoint, TrainError> {
        check_file_name(weights_file)?;
        if !weights_file.ends_with(".safetensors") {
            return Err(TrainError::checkpoint("weights file must be a .safetensors file"));
        }
        if let Some(name) = optimizer_file {
            check_file_name(name)?;
            if name == weights_file || name.ends_with(".safetensors.json") {
                return Err(TrainError::checkpoint("optimizer file name clashes with the weights or a manifest"));
            }
        }
        let weights_part = self.root.join(format!("{weights_file}{PART}"));
        let summary = safetensors::check(&weights_part)?;
        let optimizer = match optimizer_file {
            Some(name) => {
                let part = self.root.join(format!("{name}{PART}"));
                let sha = sha256_file(&part)?;
                sync(&part)?;
                let dest = self.root.join(name);
                fs::rename(&part, &dest)?;
                Some((dest, sha))
            }
            None => None,
        };
        let weights_sha256 = sha256_file(&weights_part)?;
        sync(&weights_part)?;
        let weights_path = self.root.join(weights_file);
        fs::rename(&weights_part, &weights_path)?;
        sync_dir(&self.root)?;
        let checkpoint = Checkpoint {
            step,
            weights_path,
            weights_sha256,
            size_bytes: summary.data_bytes,
            optimizer_sha256: optimizer.as_ref().map(|(_, s)| s.clone()),
            optimizer_path: optimizer.map(|(p, _)| p),
        };
        self.write_manifest(&checkpoint)?;
        Ok(checkpoint)
    }

    fn write_manifest(&self, checkpoint: &Checkpoint) -> Result<(), TrainError> {
        let name = checkpoint.weights_path.file_name().and_then(|n| n.to_str()).ok_or_else(|| TrainError::checkpoint("weights file has no name"))?;
        let tmp = self.root.join(format!("{name}{MANIFEST}{PART}"));
        let json = serde_json::to_vec(checkpoint).map_err(|e| TrainError::checkpoint(e.to_string()))?;
        let mut f = File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
        fs::rename(&tmp, self.root.join(format!("{name}{MANIFEST}")))?;
        sync_dir(&self.root)
    }

    /// Every committed checkpoint of this directory whose files still match their SHA-256,
    /// oldest step first. A damaged or half-written one is skipped, never returned.
    pub fn valid_checkpoints(&self) -> Result<Vec<Checkpoint>, TrainError> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let path = entry?.path();
            let is_manifest = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".safetensors.json"));
            if !is_manifest || fs::metadata(&path).map(|m| m.len() > MAX_MANIFEST).unwrap_or(true) {
                continue;
            }
            let Ok(text) = fs::read(&path) else { continue };
            let Ok(checkpoint) = serde_json::from_slice::<Checkpoint>(&text) else { continue };
            if checkpoint.weights_path.parent() == Some(self.root.as_path())
                && checkpoint.optimizer_path.as_ref().is_none_or(|p| p.parent() == Some(self.root.as_path()))
                && checkpoint.verify().is_ok()
            {
                found.push(checkpoint);
            }
        }
        found.sort_by_key(|c| c.step);
        Ok(found)
    }

    /// The newest valid checkpoint, if any.
    pub fn latest_valid(&self) -> Result<Option<Checkpoint>, TrainError> {
        Ok(self.valid_checkpoints()?.pop())
    }
}

fn sync(path: &Path) -> Result<(), TrainError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

fn sync_dir(dir: &Path) -> Result<(), TrainError> {
    File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cfa4-ck-{name}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        dir
    }

    fn put_part(dir: &RunDir, name: &str, tensor_bytes: usize) {
        let header = format!(r#"{{"w":{{"dtype":"U8","shape":[{tensor_bytes}],"data_offsets":[0,{tensor_bytes}]}}}}"#);
        let mut body = (header.len() as u64).to_le_bytes().to_vec();
        body.extend_from_slice(header.as_bytes());
        body.extend(std::iter::repeat_n(7u8, tensor_bytes));
        fs::write(dir.path().join(format!("{name}{PART}")), body).unwrap();
    }

    #[test]
    fn a_promoted_checkpoint_is_valid_until_a_byte_changes() {
        let dir = RunDir::create(tmp("promote")).unwrap();
        put_part(&dir, "ckpt-1.safetensors", 16);
        fs::write(dir.path().join("ckpt-1.optimizer.json.part"), b"{}").unwrap();
        let c = dir.promote(1, "ckpt-1.safetensors", Some("ckpt-1.optimizer.json")).unwrap();
        assert!(c.weights_path.exists() && !dir.path().join("ckpt-1.safetensors.part").exists());
        assert_eq!(dir.latest_valid().unwrap(), Some(c.clone()));
        fs::write(&c.weights_path, b"damaged").unwrap();
        assert_eq!(dir.latest_valid().unwrap(), None, "a changed file is no longer valid");
        fs::remove_dir_all(dir.path()).ok();
    }

    #[test]
    fn a_part_without_commit_is_never_valid_and_the_sweep_removes_it() {
        let dir = RunDir::create(tmp("sweep")).unwrap();
        put_part(&dir, "ckpt-2.safetensors", 8);
        assert_eq!(dir.latest_valid().unwrap(), None);
        assert_eq!(dir.sweep_parts().unwrap(), 1);
        fs::remove_dir_all(dir.path()).ok();
    }

    #[test]
    fn a_pickle_is_refused_and_a_checkpoint_without_optimizer_cannot_resume() {
        let dir = RunDir::create(tmp("refuse")).unwrap();
        fs::write(dir.path().join("ckpt-3.safetensors.part"), b"\x80\x04 pickle").unwrap();
        assert!(dir.promote(3, "ckpt-3.safetensors", None).is_err());
        put_part(&dir, "ckpt-4.safetensors", 8);
        let c = dir.promote(4, "ckpt-4.safetensors", None).unwrap();
        assert!(c.resume_from().is_err());
        fs::remove_dir_all(dir.path()).ok();
    }
}

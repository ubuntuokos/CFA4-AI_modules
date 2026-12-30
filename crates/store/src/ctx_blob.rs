// SPDX-License-Identifier: GPL-3.0-or-later
//! The body files of the work log (CFA4-APP-CONTEXT-MODE-001 C2): a body longer than the preview
//! lives in `<dir>/<sha[0..2]>/<sha256>`, written once, read whole, removed by the ledger sweep.
//!
//! The file name is the SHA-256 of the redacted text, so it is checked as 64 lowercase hex digits
//! before it becomes a path: nothing a caller sends can leave the directory.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::StoreError;

/// A directory of body files; created with the owner's rights only.
#[derive(Debug, Clone)]
pub struct BlobDir {
    dir: PathBuf,
}

fn io(what: &str, e: std::io::Error) -> StoreError {
    StoreError::Query { detail: format!("work log body file: {what}: {e}") }
}

/// 64 lowercase hex digits.
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl BlobDir {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, sha: &str) -> Result<PathBuf, StoreError> {
        match (is_sha256(sha), sha.get(..2)) {
            (true, Some(prefix)) => Ok(self.dir.join(prefix).join(sha)),
            _ => Err(StoreError::Query { detail: "work log body file: the name is not a SHA-256".into() }),
        }
    }

    /// Writes the file unless it is there (the name is the content): a temporary file, then a rename.
    pub fn put(&self, sha: &str, text: &str) -> Result<(), StoreError> {
        let path = self.path(sha)?;
        if path.is_file() {
            return Ok(());
        }
        let parent = path.parent().ok_or_else(|| StoreError::Query { detail: "work log body file: no parent directory".into() })?;
        create_private_dir(&self.dir)?;
        create_private_dir(parent)?;
        let tmp = parent.join(format!(".{sha}.{}.tmp", std::process::id()));
        let written = (|| {
            let mut f = private_file(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(io("write", e));
        }
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io("rename", e)
        })
    }

    /// `None` when the file is gone (swept, or never written).
    pub fn read(&self, sha: &str) -> Result<Option<String>, StoreError> {
        match std::fs::read_to_string(self.path(sha)?) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io("read", e)),
        }
    }

    /// A file that is already gone is not an error.
    pub fn remove(&self, sha: &str) -> Result<(), StoreError> {
        match std::fs::remove_file(self.path(sha)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io("remove", e)),
        }
    }
}

fn create_private_dir(dir: &Path) -> Result<(), StoreError> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| io("create directory", e))
}

fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(c: char) -> String {
        c.to_string().repeat(64)
    }

    #[test]
    fn a_body_is_written_once_read_whole_and_removed() {
        let dir = std::env::temp_dir().join(format!("cfa4-ctx-blob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = BlobDir::new(&dir);
        let s = sha('a');
        assert_eq!(b.read(&s).expect("read"), None);
        b.put(&s, "teljes szöveg").expect("put");
        b.put(&s, "ignored: the name is the content").expect("put again");
        assert_eq!(b.read(&s).expect("read").as_deref(), Some("teljes szöveg"));
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| std::fs::metadata(p).map(|m| m.permissions().mode() & 0o777).unwrap_or(0);
        assert_eq!((mode(&dir), mode(&dir.join("aa")), mode(&dir.join("aa").join(&s))), (0o700, 0o700, 0o600));
        b.remove(&s).expect("remove");
        b.remove(&s).expect("a missing file is fine");
        assert_eq!(b.read(&s).expect("read"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_that_is_not_a_hash_never_becomes_a_path() {
        let b = BlobDir::new("/nonexistent/cfa4-ctx");
        for bad in ["", "../../etc/passwd", &sha('A'), &"a".repeat(63), &"a".repeat(65), "aa/../bb"] {
            assert!(b.read(bad).is_err() && b.put(bad, "x").is_err() && b.remove(bad).is_err(), "{bad}");
        }
    }
}

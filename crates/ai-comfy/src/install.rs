//! Verified install of the pinned archive into the managed directory.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::approval::Approvals;
use crate::error::{ComfyError, io};
use crate::pin::Pin;

/// Where bytes come from. The real implementation (loopback-free HTTPS to the official source) is
/// wired in a later gate; this crate never opens a socket.
pub trait Source {
    /// Writes the content of `url` to `dest`, at most `max_bytes`.
    fn fetch(&self, url: &str, dest: &Path, max_bytes: u64) -> Result<(), ComfyError>;
}

/// The managed directory layout under the root the user chose.
#[derive(Debug, Clone)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn base(&self) -> PathBuf {
        self.root.join("comfyui")
    }

    pub fn staging(&self) -> PathBuf {
        self.base().join(".staging")
    }

    /// The directory everything managed lives in (ComfyUI's `--base-directory`).
    pub fn base_dir(&self) -> PathBuf {
        self.base()
    }

    /// The unpacked sources of one pinned version.
    pub fn app_dir(&self, tag: &str) -> PathBuf {
        self.base().join(format!("app-{tag}"))
    }

    pub fn custom_nodes(&self) -> PathBuf {
        self.base().join("custom_nodes")
    }

    pub fn model_paths(&self) -> PathBuf {
        self.base().join("extra_model_paths.yaml")
    }

    /// `user`, `temp`, `input` or `output` of the running ComfyUI.
    pub fn run_dir(&self, name: &str) -> PathBuf {
        self.base().join(name)
    }

    pub fn env_dir(&self) -> PathBuf {
        self.base().join("env")
    }

    pub fn venv_dir(&self) -> PathBuf {
        self.env_dir().join("venv")
    }

    pub fn python(&self) -> PathBuf {
        self.venv_dir().join("bin").join("python")
    }

    pub fn lock_file(&self) -> PathBuf {
        self.env_dir().join("requirements.lock")
    }

    pub fn record(&self) -> PathBuf {
        self.base().join("install.json")
    }

    pub fn approvals(&self) -> PathBuf {
        self.base().join("approvals.json")
    }

    pub fn quarantine(&self) -> PathBuf {
        self.base().join("quarantine")
    }

    pub fn log_file(&self) -> PathBuf {
        self.base().join("comfyui.log")
    }

    pub fn uv_log(&self) -> PathBuf {
        self.base().join("uv.log")
    }

    /// Final place of one pinned version's verified archive.
    pub fn archive_path(&self, pin: &Pin) -> PathBuf {
        self.base().join(format!("ComfyUI-{}.tar.gz", pin.tag))
    }
}

pub(crate) fn sha256_file(path: &Path, limit: u64) -> Result<(String, u64), ComfyError> {
    let mut f = fs::File::open(path).map_err(io)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > limit {
            return Err(ComfyError::TooLarge);
        }
        h.update(&buf[..n]);
    }
    Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), total))
}

/// Downloads, verifies and places the archive. Order matters: approval first (no source call
/// without it), then staging, hash and size check, then one rename. Staging is removed on every failure.
pub fn install(layout: &Layout, pin: &Pin, approvals: &Approvals, source: &dyn Source) -> Result<PathBuf, ComfyError> {
    pin.validate()?;
    if !approvals.is_approved(pin) {
        return Err(ComfyError::NotApproved);
    }
    let final_path = layout.archive_path(pin);
    if final_path.exists() {
        return Err(ComfyError::AlreadyInstalled(final_path.display().to_string()));
    }
    let staging = layout.staging();
    fs::create_dir_all(&staging).map_err(io)?;
    let tmp = staging.join(format!("{}.part", pin.tag));
    let _ = fs::remove_file(&tmp);
    let result = (|| {
        source.fetch(&pin.source_url, &tmp, pin.size_bytes)?;
        let (digest, _len) = sha256_file(&tmp, pin.size_bytes)?;
        if digest != pin.archive_sha256 {
            return Err(ComfyError::HashMismatch);
        }
        fs::rename(&tmp, &final_path).map_err(io)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|()| final_path)
}

//! The `uv` commands that build the pinned environment, run with a time limit. `uv` downloads
//! packages, so this runs only for an approved pin, and only with the exact locked, hashed set.

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::approval::Approvals;
use crate::error::{ComfyError, io};
use crate::install::{Layout, sha256_file};
use crate::pin::Pin;
use crate::repair::MAX_LOCK;

/// Arguments of `uv pip install` for the managed directory: locked and hash-checked.
pub fn sync_args(project_dir: &Path, venv_dir: &Path) -> Vec<String> {
    vec![
        "pip".into(),
        "install".into(),
        "--require-hashes".into(),
        "--no-deps".into(),
        "--python".into(),
        venv_dir.join("bin").join("python").display().to_string(),
        "--requirement".into(),
        project_dir.join("requirements.lock").display().to_string(),
    ]
}

fn run(uv: &Path, args: &[String], layout: &Layout, timeout: Duration) -> Result<(), ComfyError> {
    let log = fs::OpenOptions::new().create(true).append(true).open(layout.uv_log()).map_err(io)?;
    let mut child = Command::new(uv)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", layout.env_dir())
        .env("UV_CACHE_DIR", layout.env_dir().join("cache"))
        .env("UV_NO_CONFIG", "1")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone().map_err(io)?))
        .stderr(Stdio::from(log))
        .spawn()
        .map_err(|e| ComfyError::Process(format!("cannot start uv: {e}")))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(io)? {
            return match status.success() {
                true => Ok(()),
                false => Err(ComfyError::Process(format!("uv failed ({status}); see {}", layout.uv_log().display()))),
            };
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ComfyError::Process("uv took too long and was stopped".into()));
        }
        sleep(Duration::from_millis(100));
    }
}

/// Builds the environment of an approved pin from `env/requirements.lock`.
pub fn build_environment(uv: &Path, layout: &Layout, pin: &Pin, approvals: &Approvals, timeout: Duration) -> Result<(), ComfyError> {
    pin.validate()?;
    if !approvals.is_approved(pin) {
        return Err(ComfyError::NotApproved);
    }
    if !sha256_file(&layout.lock_file(), MAX_LOCK).is_ok_and(|(digest, _)| digest == pin.lock_sha256) {
        return Err(ComfyError::HashMismatch);
    }
    let venv = layout.venv_dir();
    if !layout.python().is_file() {
        run(uv, &["venv".into(), venv.display().to_string()], layout, timeout)?;
    }
    run(uv, &sync_args(&layout.env_dir(), &venv), layout, timeout)
}

//! Generic managed child process for runtime providers (CFA4-MODEL-RUNTIME-MANAGER-001 MR-04, NAI-4).
//!
//! The Magnitude service ([`crate::start`]) and the audio worker ([`crate::audio`]) have their own
//! launch protocols. This module holds what every supervised child shares: an absolute binary, a
//! cleared environment with an explicit allowlist, its own process group, no inherited standard
//! streams and a bounded stop (wait, then kill). It never downloads and never restarts on its own.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::SupervisorError;

/// How to start one managed child. Every path must be absolute.
#[derive(Debug, Clone)]
pub struct ChildSpec {
    /// Absolute path of the program.
    pub binary: PathBuf,
    pub args: Vec<OsString>,
    /// The whole environment of the child: nothing is inherited (`env_clear`), only these entries
    /// and the fixed `RUST_BACKTRACE=0`.
    pub env: Vec<(OsString, OsString)>,
    pub shutdown_timeout: Duration,
}

impl ChildSpec {
    pub fn validate(&self) -> Result<(), SupervisorError> {
        if !self.binary.is_absolute() {
            return Err(SupervisorError::Config("binary must be an absolute path".into()));
        }
        if self.shutdown_timeout.is_zero() {
            return Err(SupervisorError::Config("shutdown_timeout must be non-zero".into()));
        }
        Ok(())
    }
}

/// One running child in its own process group. Dropping it stops the child.
#[derive(Debug)]
pub struct ManagedChild {
    child: Child,
    shutdown_timeout: Duration,
}

impl ManagedChild {
    pub fn spawn(spec: &ChildSpec) -> Result<Self, SupervisorError> {
        spec.validate()?;
        let mut cmd = Command::new(&spec.binary);
        cmd.args(&spec.args).env_clear();
        for (key, value) in &spec.env {
            cmd.env(key, value);
        }
        cmd.env("RUST_BACKTRACE", "0");
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
        let child = cmd.spawn().map_err(|e| SupervisorError::Spawn(format!("{}: {e}", spec.binary.display())))?;
        Ok(Self { child, shutdown_timeout: spec.shutdown_timeout })
    }

    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The exit status when the child has ended, `None` while it runs.
    pub fn exit_status(&mut self) -> Result<Option<ExitStatus>, SupervisorError> {
        self.child.try_wait().map_err(|e| SupervisorError::System(e.to_string()))
    }

    /// `Ok(true)` while the child is alive.
    pub fn is_alive(&mut self) -> Result<bool, SupervisorError> {
        Ok(self.exit_status()?.is_none())
    }

    /// Kills the child at once and reaps it.
    pub fn kill_and_reap(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Bounded stop: waits up to `shutdown_timeout` for the child to end by itself, then kills it.
    /// Returns `true` when the child ended by itself in time.
    pub fn terminate(&mut self) -> bool {
        let deadline = Instant::now() + self.shutdown_timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => break,
            }
        }
        self.kill_and_reap();
        false
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.terminate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_binary_or_zero_timeout_is_a_reason_not_a_panic() {
        let ok = ChildSpec { binary: PathBuf::from("/bin/true"), args: Vec::new(), env: Vec::new(), shutdown_timeout: Duration::from_secs(1) };
        assert!(ok.validate().is_ok());
        let relative = ChildSpec { binary: PathBuf::from("true"), ..ok.clone() };
        assert!(relative.validate().is_err());
        let zero = ChildSpec { shutdown_timeout: Duration::ZERO, ..ok };
        assert!(zero.validate().is_err());
    }

    #[test]
    fn a_missing_binary_fails_to_start_and_reports_the_path() {
        let spec = ChildSpec { binary: PathBuf::from("/nonexistent/cfa4-child"), args: Vec::new(), env: Vec::new(), shutdown_timeout: Duration::from_secs(1) };
        match ManagedChild::spawn(&spec) {
            Ok(_) => panic!("a missing binary must not start"),
            Err(SupervisorError::Spawn(m)) => assert!(m.contains("/nonexistent/cfa4-child"), "{m}"),
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
}

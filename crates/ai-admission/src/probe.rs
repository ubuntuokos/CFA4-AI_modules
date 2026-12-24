//! The system probe: RAM from `/proc/meminfo`, disk from `statvfs`. No VRAM figure is available
//! without a GPU runtime (Blocked on hardware), so `vram_*` stay `None` and GPU jobs are rejected
//! with an explanation rather than guessed.

use std::path::PathBuf;

use cfa4_ai_runtime_api::RuntimeError;

use crate::{ResourceProbe, ResourceSnapshot};

/// Reads the live machine; `scratch_dir` is where job outputs go (the disk that is measured).
pub struct SystemProbe {
    scratch_dir: PathBuf,
}

impl SystemProbe {
    pub fn new(scratch_dir: PathBuf) -> Self {
        Self { scratch_dir }
    }
}

/// `(MemTotal, MemAvailable)` in bytes from the text of `/proc/meminfo`.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.starts_with(name))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        kib.checked_mul(1024)
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

impl ResourceProbe for SystemProbe {
    fn snapshot(&self) -> Result<ResourceSnapshot, RuntimeError> {
        let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| RuntimeError::Internal(format!("cannot read /proc/meminfo: {e}")))?;
        let (ram_total, ram_available) = parse_meminfo(&text).ok_or_else(|| RuntimeError::Internal("unreadable /proc/meminfo".into()))?;
        let st = rustix::fs::statvfs(&self.scratch_dir).map_err(|e| RuntimeError::Internal(format!("cannot measure the disk: {e}")))?;
        let disk_available = st.f_bavail.saturating_mul(st.f_frsize);
        let cpu_cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        Ok(ResourceSnapshot { ram_total, ram_available, vram_total: None, vram_available: None, disk_available, cpu_cores })
    }
}

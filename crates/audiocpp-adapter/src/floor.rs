//! U5 / D4 hardware floor: 12 GB VRAM and 16 GB RAM. Below it there is no independent CPU AI path.

use cfa4_ai_runtime_api::RuntimeError;

/// 12 GiB VRAM floor.
pub const AI_VRAM_FLOOR_BYTES: u64 = 12 * 1024 * 1024 * 1024;
/// 16 GiB RAM floor.
pub const AI_RAM_FLOOR_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Measured or injected hardware sizes. `None` VRAM means "not measurable" and fails closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareSnapshot {
    pub ram_bytes: u64,
    pub vram_bytes: Option<u64>,
}

impl HardwareSnapshot {
    /// Reads RAM from `/proc/meminfo`. VRAM stays `None` unless the caller fills it.
    pub fn from_proc_meminfo() -> Result<Self, RuntimeError> {
        let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| RuntimeError::Internal(format!("meminfo: {e}")))?;
        let mut ram_kb = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok());
                ram_kb = kb;
                break;
            }
        }
        let kb = ram_kb.ok_or_else(|| RuntimeError::Internal("MemTotal missing".into()))?;
        let ram_bytes = kb.checked_mul(1024).ok_or_else(|| RuntimeError::Internal("MemTotal overflow".into()))?;
        Ok(Self { ram_bytes, vram_bytes: None })
    }
}

/// Refuses AI when the machine is below the floor. Tests inject a snapshot.
pub fn admit_ai(hw: HardwareSnapshot) -> Result<(), RuntimeError> {
    if hw.ram_bytes < AI_RAM_FLOOR_BYTES {
        return Err(RuntimeError::ResourceRejected(format!("AI hardware floor: RAM {} < {}", hw.ram_bytes, AI_RAM_FLOOR_BYTES)));
    }
    match hw.vram_bytes {
        Some(v) if v >= AI_VRAM_FLOOR_BYTES => Ok(()),
        Some(v) => Err(RuntimeError::ResourceRejected(format!("AI hardware floor: VRAM {v} < {AI_VRAM_FLOOR_BYTES}"))),
        None => Err(RuntimeError::ResourceRejected("AI hardware floor: VRAM is not measurable".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_admits_only_at_or_above_both_limits() {
        assert!(admit_ai(HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) }).is_ok());
        assert!(admit_ai(HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES - 1, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) }).is_err());
        assert!(admit_ai(HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES - 1) }).is_err());
        assert!(admit_ai(HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: None }).is_err());
    }
}

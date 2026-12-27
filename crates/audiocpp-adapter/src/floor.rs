//! U5 / D4 / K4 hardware floor. The live threshold comes from [`cfa4_runtime_supervisor::AiHardwareFloor`].
//! Default: 12 GB VRAM and 16 GB RAM. Below it there is no independent CPU AI path.

use cfa4_ai_runtime_api::RuntimeError;
use cfa4_runtime_supervisor::AiHardwareFloor;

pub use cfa4_runtime_supervisor::{AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES};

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

/// Refuses AI when the machine is below the live floor. Tests inject a snapshot.
pub fn admit_ai(hw: HardwareSnapshot) -> Result<(), RuntimeError> {
    let floor = AiHardwareFloor::current().map_err(|e| RuntimeError::ResourceRejected(e.to_string()))?;
    admit_ai_with(hw, floor)
}

/// Refuses AI when the machine is below `floor`. Tests inject both the snapshot and the floor.
pub fn admit_ai_with(hw: HardwareSnapshot, floor: AiHardwareFloor) -> Result<(), RuntimeError> {
    floor.check(hw.ram_bytes, hw.vram_bytes).map_err(|e| RuntimeError::ResourceRejected(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_admits_only_at_or_above_both_limits() {
        let floor = AiHardwareFloor::default();
        assert!(admit_ai_with(HardwareSnapshot { ram_bytes: floor.ram_bytes, vram_bytes: Some(floor.vram_bytes) }, floor).is_ok());
        assert!(admit_ai_with(HardwareSnapshot { ram_bytes: floor.ram_bytes - 1, vram_bytes: Some(floor.vram_bytes) }, floor).is_err());
        assert!(admit_ai_with(HardwareSnapshot { ram_bytes: floor.ram_bytes, vram_bytes: Some(floor.vram_bytes - 1) }, floor).is_err());
        assert!(admit_ai_with(HardwareSnapshot { ram_bytes: floor.ram_bytes, vram_bytes: None }, floor).is_err());
    }

    #[test]
    fn a_lower_injected_floor_admits_hardware_the_default_would_reject() {
        let hw = HardwareSnapshot { ram_bytes: 8 * 1024 * 1024 * 1024, vram_bytes: Some(4 * 1024 * 1024 * 1024) };
        assert!(admit_ai_with(hw, AiHardwareFloor::default()).is_err());
        let lowered = AiHardwareFloor { ram_bytes: hw.ram_bytes, vram_bytes: 4 * 1024 * 1024 * 1024 };
        assert!(admit_ai_with(hw, lowered).is_ok());
    }
}

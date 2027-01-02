//! Adjustable AI hardware floor (AUDIO-LAYER K4 / U5).
//!
//! Default: 12 GiB VRAM and 15 GiB RAM, until the Fermion FD-4 decision closes.
//! The RAM floor is the plans' "16 GB" as the system reports it: a machine with 16 GB installed
//! shows less than 16 GiB of `MemTotal` (firmware and kernel keep a part), so 15 GiB lets it in.
//! The live threshold is [`AiHardwareFloor::current`]: the defaults, overridden by
//! `CFA4_AI_VRAM_FLOOR_BYTES` and `CFA4_AI_RAM_FLOOR_BYTES` when those are set.
//! Below the floor there is no independent CPU AI path. Unmeasurable VRAM fails closed.

use crate::SupervisorError;

/// Default 12 GiB VRAM floor. Admission uses [`AiHardwareFloor::current`], not this constant alone.
pub const DEFAULT_AI_VRAM_FLOOR_BYTES: u64 = 12 * 1024 * 1024 * 1024;
/// Default 15 GiB RAM floor (a machine with 16 GB installed). Admission uses [`AiHardwareFloor::current`], not this constant alone.
pub const DEFAULT_AI_RAM_FLOOR_BYTES: u64 = 15 * 1024 * 1024 * 1024;

/// Default VRAM floor in bytes (12 GiB). Kept for callers that size a snapshot at the default floor.
pub const AI_VRAM_FLOOR_BYTES: u64 = DEFAULT_AI_VRAM_FLOOR_BYTES;
/// Default RAM floor in bytes (15 GiB). Kept for callers that size a snapshot at the default floor.
pub const AI_RAM_FLOOR_BYTES: u64 = DEFAULT_AI_RAM_FLOOR_BYTES;

/// Environment override for the VRAM floor, in bytes.
pub const ENV_AI_VRAM_FLOOR_BYTES: &str = "CFA4_AI_VRAM_FLOOR_BYTES";
/// Environment override for the RAM floor, in bytes.
pub const ENV_AI_RAM_FLOOR_BYTES: &str = "CFA4_AI_RAM_FLOOR_BYTES";

/// Live AI admission thresholds. Tests inject a value; production reads [`Self::current`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiHardwareFloor {
    pub vram_bytes: u64,
    pub ram_bytes: u64,
}

impl Default for AiHardwareFloor {
    fn default() -> Self {
        Self { vram_bytes: DEFAULT_AI_VRAM_FLOOR_BYTES, ram_bytes: DEFAULT_AI_RAM_FLOOR_BYTES }
    }
}

impl AiHardwareFloor {
    /// Defaults, with optional byte-count overrides from the process environment.
    pub fn current() -> Result<Self, SupervisorError> {
        let vram = env_value(ENV_AI_VRAM_FLOOR_BYTES)?;
        let ram = env_value(ENV_AI_RAM_FLOOR_BYTES)?;
        Self::from_env_values(vram.as_deref(), ram.as_deref())
    }

    /// Parse optional override strings. `None` or empty keeps the matching default.
    pub fn from_env_values(vram: Option<&str>, ram: Option<&str>) -> Result<Self, SupervisorError> {
        Ok(Self {
            vram_bytes: parse_floor_bytes(ENV_AI_VRAM_FLOOR_BYTES, vram, DEFAULT_AI_VRAM_FLOOR_BYTES)?,
            ram_bytes: parse_floor_bytes(ENV_AI_RAM_FLOOR_BYTES, ram, DEFAULT_AI_RAM_FLOOR_BYTES)?,
        })
    }

    /// Refuses AI when RAM or VRAM is below this floor. `None` VRAM fails closed.
    pub fn check(self, ram_bytes: u64, vram_bytes: Option<u64>) -> Result<(), SupervisorError> {
        if ram_bytes < self.ram_bytes {
            return Err(SupervisorError::Config(format!("AI hardware floor: RAM {ram_bytes} < {}", self.ram_bytes)));
        }
        match vram_bytes {
            Some(v) if v >= self.vram_bytes => Ok(()),
            Some(v) => Err(SupervisorError::Config(format!("AI hardware floor: VRAM {v} < {}", self.vram_bytes))),
            None => Err(SupervisorError::Config("AI hardware floor: VRAM is not measurable".into())),
        }
    }
}

fn env_value(name: &str) -> Result<Option<String>, SupervisorError> {
    match std::env::var(name) {
        Ok(v) => Ok(Some(v)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(SupervisorError::Config(format!("{name} is not valid UTF-8"))),
    }
}

fn parse_floor_bytes(name: &str, raw: Option<&str>, default: u64) -> Result<u64, SupervisorError> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default);
    };
    text.parse::<u64>().map_err(|_| SupervisorError::Config(format!("{name} must be a non-negative integer byte count")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_floor_is_12_gib_vram_and_15_gib_ram() {
        let floor = AiHardwareFloor::default();
        assert_eq!(floor.vram_bytes, 12 * 1024 * 1024 * 1024);
        assert_eq!(floor.ram_bytes, 15 * 1024 * 1024 * 1024);
        // 16 GB installed, as Linux reports it
        assert!(floor.check(16_303_000 * 1024, Some(floor.vram_bytes)).is_ok());
        assert!(floor.check(floor.ram_bytes, Some(floor.vram_bytes)).is_ok());
        assert!(floor.check(floor.ram_bytes - 1, Some(floor.vram_bytes)).is_err());
        assert!(floor.check(floor.ram_bytes, Some(floor.vram_bytes - 1)).is_err());
        assert!(floor.check(floor.ram_bytes, None).is_err());
    }

    #[test]
    fn unset_or_empty_env_keeps_the_default_floor() {
        assert_eq!(AiHardwareFloor::from_env_values(None, None).unwrap(), AiHardwareFloor::default());
        assert_eq!(AiHardwareFloor::from_env_values(Some(""), Some("  ")).unwrap(), AiHardwareFloor::default());
    }

    #[test]
    fn env_overrides_make_the_floor_adjustable() {
        let floor = AiHardwareFloor::from_env_values(Some("4294967296"), Some("8589934592")).unwrap();
        assert_eq!(floor.vram_bytes, 4 * 1024 * 1024 * 1024);
        assert_eq!(floor.ram_bytes, 8 * 1024 * 1024 * 1024);
        assert!(floor.check(8 * 1024 * 1024 * 1024, Some(4 * 1024 * 1024 * 1024)).is_ok());
        assert!(AiHardwareFloor::default().check(8 * 1024 * 1024 * 1024, Some(4 * 1024 * 1024 * 1024)).is_err());
    }

    #[test]
    fn hostile_env_values_fail_closed() {
        assert!(AiHardwareFloor::from_env_values(Some("12GB"), None).is_err());
        assert!(AiHardwareFloor::from_env_values(None, Some("-1")).is_err());
        assert!(AiHardwareFloor::from_env_values(Some("1.5"), None).is_err());
    }
}

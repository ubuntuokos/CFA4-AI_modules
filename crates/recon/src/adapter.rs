//! The engines the worker may run, as data, and the settings they are given (chapter 7.4).
//!
//! An engine is a program the user installed. It only starts when its SHA-256 is in [`ENGINES`]; a
//! new version needs a new entry and a new measurement.

use crate::ReconError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Everything the worker knows about one engine build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineSpec {
    pub name: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
    /// Of the program file.
    pub sha256: &'static str,
    pub licence: &'static str,
    pub backend: &'static str,
    /// The only switches the worker ever passes.
    pub switches: &'static [&'static str],
    /// `RUST_LOG` for the lines [`EngineSpec::read_line`] understands. The modules that log image
    /// names stay off.
    pub log: &'static str,
}

/// Brush 0.3.0, the official Linux build. `--lpips-loss-weight` is missing on purpose: the built-in
/// weights of that loss have no licence notice (plan 16.6).
pub const BRUSH: EngineSpec = EngineSpec {
    name: "Brush",
    version: "0.3.0",
    commit: "3edecbb2fe79d3e2c87eeab85b15e0b1dd10d486",
    sha256: "13d28ee06a388bc4e987774e890b594d60a75bba26064e82b4ee338a78f158a4",
    licence: "Apache-2.0",
    backend: "vulkan",
    switches: &[
        "--export-every",
        "--export-path",
        "--max-frames",
        "--max-resolution",
        "--max-splats",
        "--seed",
        "--sh-degree",
        "--start-iter",
        "--subsample-points",
        "--total-steps",
    ],
    log: "cubecl_wgpu=info,brush_cli=info",
};

pub const ENGINES: &[EngineSpec] = &[BRUSH];

/// A line of the engine's output that means something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Adapter {
        name: String,
        driver: String,
        /// The picture is computed on the processor, not on a graphics card.
        software: bool,
    },
    Step(u32),
    /// The engine could not write its file. It carries on and still ends with success.
    ExportFailed(u32),
}

impl EngineSpec {
    pub fn read_line(&self, line: &str) -> Option<Line> {
        let number = |after: &str| {
            let rest = line.split_once(after)?.1;
            rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
        };
        if line.contains("Using adapter AdapterInfo") {
            let quoted = |key: &str| Some(line.split_once(key)?.1.split('"').next()?.chars().filter(|c| !c.is_control()).take(200).collect::<String>());
            let driver = format!("{} {}", quoted("driver: \"")?, quoted("driver_info: \"")?);
            return Some(Line::Adapter { name: quoted("name: \"")?, driver: driver.trim().into(), software: line.contains("device_type: Cpu") });
        }
        if line.contains("Export at iteration ") && line.contains(" failed") {
            return number("Export at iteration ").map(Line::ExportFailed);
        }
        number("Refine iter ").map(Line::Step)
    }

    /// The step of an exported file (`export_05000.ply`).
    pub fn export_step(&self, file: &str) -> Option<u32> {
        file.strip_prefix("export_")?.strip_suffix(".ply")?.parse().ok()
    }

    /// The command line. A switch that is not listed is an error, not a warning.
    pub fn arguments(&self, settings: &BTreeMap<String, String>) -> Result<Vec<String>, ReconError> {
        let mut out = Vec::new();
        for (switch, value) in settings {
            let flag = format!("--{switch}");
            if !self.switches.contains(&flag.as_str()) {
                return Err(ReconError::invalid(flag, "the switch is not allowed for this engine"));
            }
            out.extend([flag, value.clone()]);
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProfileName {
    MemorySaver,
    Balanced,
    Quality,
}

/// What one measured run took. A profile without a measurement has none; the person then sees
/// "no measurement", never a guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub device: &'static str,
    pub seconds: u32,
    pub vram_mib: u32,
    pub ram_mib: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub total_steps: u32,
    pub max_splats: u32,
    pub sh_degree: u8,
    /// Longest image side the engine trains on.
    pub max_resolution: u32,
}

impl ProfileName {
    pub fn id(self) -> &'static str {
        match self {
            Self::MemorySaver => "memorySaver",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
        }
    }

    pub fn settings(self) -> Settings {
        let (max_splats, sh_degree, max_resolution) = match self {
            Self::MemorySaver => (300_000, 2, 960),
            Self::Balanced => (1_000_000, 3, 1920),
            Self::Quality => (3_000_000, 3, 3840),
        };
        Settings { total_steps: 30_000, max_splats, sh_degree, max_resolution }
    }

    /// The worst of the three S0 runs (plan 16.4: 160 images, 1280×720). The other two profiles are
    /// starting values nobody has measured yet.
    pub fn reference(self) -> Option<Reference> {
        (self == Self::Balanced).then_some(Reference { device: "NVIDIA RTX A4000 16 GB", seconds: 596, vram_mib: 1584, ram_mib: 1454 })
    }
}

impl Settings {
    pub fn check(&self) -> Result<(), ReconError> {
        let fine = (1..=200_000).contains(&self.total_steps)
            && (1_000..=20_000_000).contains(&self.max_splats)
            && self.sh_degree <= 3
            && (64..=8192).contains(&self.max_resolution);
        if fine { Ok(()) } else { Err(ReconError::invalid("settings", "a value is out of range")) }
    }

    /// Steps between two saved files.
    pub fn export_every(&self) -> u32 {
        self.total_steps.div_ceil(6)
    }

    /// Size of the largest file these settings can give.
    pub fn splat_bytes(&self) -> u64 {
        let side = u64::from(self.sh_degree) + 1;
        let values = 11 + 3 * side * side;
        u64::from(self.max_splats) * values * 4 + 64 * 1024
    }

    /// The engine's settings for `points` starting points. The engine keeps every starting point,
    /// also above the limit, so the surplus is left out here.
    pub fn switches(&self, seed: u64, points: usize) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = [
            ("total-steps", self.total_steps.to_string()),
            ("max-splats", self.max_splats.to_string()),
            ("sh-degree", self.sh_degree.to_string()),
            ("max-resolution", self.max_resolution.to_string()),
            ("export-every", self.export_every().to_string()),
            ("seed", seed.to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let every = (points as u64).div_ceil(u64::from(self.max_splats.max(1)));
        if every > 1 {
            out.insert("subsample-points".into(), every.to_string());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_lines_are_understood() {
        // written by Brush 0.3.0
        let adapter = r#"[2026-12-29T19:09:08Z INFO  cubecl_wgpu::runtime] Using adapter AdapterInfo { name: "llvmpipe (LLVM 20.1.2, 256 bits)", vendor: 65541, device: 0, device_type: Cpu, driver: "llvmpipe", driver_info: "Mesa 25.2.8", backend: Vulkan }"#;
        assert_eq!(
            BRUSH.read_line(adapter),
            Some(Line::Adapter { name: "llvmpipe (LLVM 20.1.2, 256 bits)".into(), driver: "llvmpipe Mesa 25.2.8".into(), software: true })
        );
        assert_eq!(BRUSH.read_line("[… INFO  brush_cli] Refine iter 141, 1700 splats."), Some(Line::Step(141)));
        assert_eq!(BRUSH.read_line("[… WARN  brush_cli] Export at iteration 20 failed"), Some(Line::ExportFailed(20)));
        for other in ["", "Refine iter ", "Refine iter 99999999999,", "Using adapter AdapterInfo { name: \"", "Done training!"] {
            assert_eq!(BRUSH.read_line(other), None, "{other}");
        }
        assert_eq!(BRUSH.export_step("export_00500.ply"), Some(500));
        assert_eq!(BRUSH.export_step("export_x.ply"), None);
    }

    #[test]
    fn only_listed_switches_reach_the_engine() {
        for profile in [ProfileName::MemorySaver, ProfileName::Balanced, ProfileName::Quality] {
            let settings = profile.settings();
            settings.check().unwrap();
            BRUSH.arguments(&settings.switches(u64::MAX, 50_000_000)).unwrap();
        }
        for bad in ["lpips-loss-weight", "with-viewer", "rerun-enabled"] {
            assert!(BRUSH.arguments(&[(bad.to_owned(), "1".to_owned())].into()).is_err(), "{bad}");
        }
    }

    #[test]
    fn starting_points_above_the_limit_are_thinned() {
        let s = ProfileName::MemorySaver.settings();
        assert_eq!(s.switches(1, 300_000).get("subsample-points"), None);
        assert_eq!(s.switches(1, 300_001).get("subsample-points").unwrap(), "2");
        // 59 floats per splat at degree 3, as in the measured files
        assert_eq!(ProfileName::Balanced.settings().splat_bytes(), 1_000_000 * 236 + 65_536);
    }
}

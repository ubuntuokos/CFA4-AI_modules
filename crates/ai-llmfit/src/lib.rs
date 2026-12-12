//! llmfit verdict for language models (MM-F3c, plan `docs/ai/CFA4-MODEL-MANAGER-001.md` §6a, D10, AC-27).
//!
//! llmfit (MIT, `llmfit-core`, pinned) is used as a library and only for its compute part: the
//! model database, `ModelFit::analyze`, and the hardware input. The `bench`, `providers`, `update`
//! and `share` modules of `llmfit-core` are never called; `tests/no_network_modules.rs` checks
//! that this crate does not refer to them. The hardware truth is CFA4's own survey ([`Hardware`]);
//! llmfit's own detection is only the carrier that the CFA4 values are written over, and a
//! difference is returned as a [`Mismatch`] for the log. A model llmfit does not know gets
//! [`Verdict::Unknown`], never an invented one. For video, audio and image models the verdict is
//! [`Verdict::NotApplicable`] (the ACS `paths[]` decide there).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use llmfit_core::{FitLevel, ModelDatabase, ModelFit, RunMode, SystemSpecs};
use serde::{Deserialize, Serialize};

/// The hardware as CFA4 measured it (the single hardware truth, plan §6a point 3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hardware {
    pub ram_gb: f64,
    pub cpu_cores: usize,
    /// VRAM of the card the model would run on; `None` means no usable GPU.
    pub vram_gb: Option<f64>,
}

/// What kind of model the verdict is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelKind {
    Language,
    Embedding,
    /// Video, audio, image: llmfit does not cover them.
    Other,
}

/// How well the model fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    Perfect,
    Good,
    Marginal,
    TooTight,
}

/// Where it would run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Gpu,
    MoeOffload,
    CpuOffload,
    CpuOnly,
    Other,
}

/// The mandatory llmfit column of the compatibility result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Verdict {
    Fit {
        fit: Fit,
        mode: Mode,
        best_quant: String,
        est_tokens_per_s: f64,
        memory_required_gb: f64,
    },
    /// llmfit does not know this model.
    Unknown,
    /// Not a language model: the column reads "not applicable".
    NotApplicable,
}

/// A difference between CFA4's survey and llmfit's own detection, for the log (never an error).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mismatch {
    pub what: &'static str,
    pub cfa4: f64,
    pub llmfit: f64,
}

/// The pinned model database (embedded list; no cache, no custom file, no network).
pub struct Engine {
    db: ModelDatabase,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn level(f: FitLevel) -> Fit {
    match f {
        FitLevel::Perfect => Fit::Perfect,
        FitLevel::Good => Fit::Good,
        FitLevel::Marginal => Fit::Marginal,
        FitLevel::TooTight => Fit::TooTight,
    }
}

fn mode(m: RunMode) -> Mode {
    match m {
        RunMode::Gpu => Mode::Gpu,
        RunMode::MoeOffload => Mode::MoeOffload,
        RunMode::CpuOffload => Mode::CpuOffload,
        RunMode::CpuOnly => Mode::CpuOnly,
        _ => Mode::Other,
    }
}

impl Engine {
    /// Loads the embedded model list only.
    pub fn new() -> Self {
        Self { db: ModelDatabase::embedded() }
    }

    /// Number of models llmfit knows.
    pub fn known_models(&self) -> usize {
        self.db.get_all_models().len()
    }

    /// llmfit's carrier for `hw`: the detected host with CFA4's values written over it. Returns the
    /// differences against llmfit's own detection.
    fn specs(hw: &Hardware) -> (SystemSpecs, Vec<Mismatch>) {
        let base = SystemSpecs::detect();
        let mut diff = Vec::new();
        if (base.total_ram_gb - hw.ram_gb).abs() > 1.0 {
            diff.push(Mismatch { what: "ram_gb", cfa4: hw.ram_gb, llmfit: base.total_ram_gb });
        }
        if let (Some(a), Some(b)) = (hw.vram_gb, base.gpu_vram_gb)
            && (a - b).abs() > 0.5
        {
            diff.push(Mismatch { what: "vram_gb", cfa4: a, llmfit: b });
        }
        let mut s = base.with_ram_override(hw.ram_gb).with_cpu_core_override(hw.cpu_cores);
        if let Some(v) = hw.vram_gb {
            s = s.with_gpu_memory_override(v);
        }
        (s, diff)
    }

    /// The verdict for the model `query` (name or slug) on `hw`, plus the survey differences.
    pub fn verdict(&self, query: &str, kind: ModelKind, hw: &Hardware) -> (Verdict, Vec<Mismatch>) {
        if kind == ModelKind::Other {
            return (Verdict::NotApplicable, Vec::new());
        }
        let Some(model) = self.db.find_model(query).into_iter().next() else {
            return (Verdict::Unknown, Vec::new());
        };
        let (specs, diff) = Self::specs(hw);
        let f = ModelFit::analyze(model, &specs);
        (
            Verdict::Fit {
                fit: level(f.fit_level),
                mode: mode(f.run_mode),
                best_quant: f.best_quant,
                est_tokens_per_s: f.estimated_tps,
                memory_required_gb: f.memory_required_gb,
            },
            diff,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIG: Hardware = Hardware { ram_gb: 64.0, cpu_cores: 16, vram_gb: Some(24.0) };
    const SMALL: Hardware = Hardware { ram_gb: 16.0, cpu_cores: 8, vram_gb: Some(12.0) };

    fn first_name(e: &Engine) -> String {
        e.db.get_all_models().first().map(|m| m.name.clone()).unwrap()
    }

    #[test]
    fn database_is_embedded_and_nonempty() {
        assert!(Engine::new().known_models() > 100);
    }

    #[test]
    fn unknown_model_is_unknown_not_invented() {
        let (v, _) = Engine::new().verdict("no-such-model-zzzz-9999", ModelKind::Language, &BIG);
        assert_eq!(v, Verdict::Unknown);
    }

    #[test]
    fn non_language_models_are_not_applicable() {
        let e = Engine::new();
        let (v, _) = e.verdict(&first_name(&e), ModelKind::Other, &BIG);
        assert_eq!(v, Verdict::NotApplicable);
    }

    #[test]
    fn known_model_gets_a_verdict_and_more_memory_never_fits_worse() {
        let e = Engine::new();
        let name = first_name(&e);
        let (a, _) = e.verdict(&name, ModelKind::Language, &BIG);
        let (b, _) = e.verdict(&name, ModelKind::Language, &SMALL);
        let (Verdict::Fit { fit: fa, .. }, Verdict::Fit { fit: fb, .. }) = (a, b) else { panic!("no verdict") };
        let rank = |f: Fit| match f {
            Fit::Perfect => 3,
            Fit::Good => 2,
            Fit::Marginal => 1,
            Fit::TooTight => 0,
        };
        assert!(rank(fa) >= rank(fb));
    }

    #[test]
    fn cfa4_hardware_wins_over_detection() {
        // 4 TB of RAM is never what the test host has: the difference is reported, the value is used.
        let hw = Hardware { ram_gb: 4096.0, cpu_cores: 64, vram_gb: None };
        let e = Engine::new();
        let (_, diff) = e.verdict(&first_name(&e), ModelKind::Language, &hw);
        assert!(diff.iter().any(|d| d.what == "ram_gb" && d.cfa4 == 4096.0));
    }
}

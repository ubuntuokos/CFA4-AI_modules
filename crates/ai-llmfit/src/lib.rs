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

use llmfit_core::{FitLevel, LlmModel, ModelDatabase, ModelFit, RunMode, SystemSpecs, models::quant_bpp};
use serde::{Deserialize, Serialize};

/// The facts of a GGUF header the estimate needs. They come from the GGUF inspector
/// (`cfa4-ai-models`, the only reader of the format); this crate reads no model file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GgufFacts {
    pub architecture: String,
    /// Sum of the tensor sizes.
    pub parameters: u64,
    pub context_length: Option<u32>,
    pub layers: Option<u32>,
    pub embedding_length: Option<u32>,
    pub heads: Option<u32>,
    pub kv_heads: Option<u32>,
    pub file_bytes: u64,
}

/// Context the CFA4 local model runs with; llmfit sizes the key-value cache for it.
const CONTEXT: u32 = 8192;
// llmfit 1.1.26 `fit.rs`: the share of a memory pool up to which a model fits perfectly, well, marginally.
const PERFECT_RATIO: f64 = 0.60;
const GOOD_RATIO: f64 = 0.85;
const MARGINAL_RATIO: f64 = 0.98;

/// What the model's manifest recorded from a real run; stronger than any estimate.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Measured {
    pub memory_gb: Option<f64>,
    pub tokens_per_s: Option<f64>,
}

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
        /// `None`: not measured (a file that llmfit does not list has no speed estimate).
        est_tokens_per_s: Option<f64>,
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

    /// The verdict for a GGUF file that llmfit does not list (6a.8): the memory is the file's own size plus
    /// llmfit's key-value cache and overhead for the header's shape, or the measured value. `quant` is the
    /// label of the file's quantization. A shape without architecture or tensor is [`Verdict::Unknown`].
    pub fn verdict_gguf(&self, facts: &GgufFacts, quant: &str, measured: Measured, hw: &Hardware) -> Verdict {
        if facts.architecture.is_empty() || facts.parameters == 0 {
            return Verdict::Unknown;
        }
        let positive = |v: Option<f64>| v.filter(|x| x.is_finite() && *x > 0.0);
        let Some(need) = positive(measured.memory_gb).or_else(|| estimate_gb(facts)) else {
            return Verdict::Unknown;
        };
        let vram = hw.vram_gb.filter(|v| *v > 0.0);
        let (mode, pool) = match vram {
            Some(v) if need <= v * MARGINAL_RATIO => (Mode::Gpu, v),
            Some(_) => (Mode::CpuOffload, hw.ram_gb),
            None => (Mode::CpuOnly, hw.ram_gb),
        };
        let ratio = if pool > 0.0 { need / pool } else { f64::INFINITY };
        let fit = if ratio <= PERFECT_RATIO && mode == Mode::Gpu {
            Fit::Perfect
        } else if ratio <= GOOD_RATIO {
            Fit::Good
        } else if ratio <= MARGINAL_RATIO {
            Fit::Marginal
        } else {
            Fit::TooTight
        };
        Verdict::Fit { fit, mode, best_quant: quant.to_owned(), est_tokens_per_s: positive(measured.tokens_per_s), memory_required_gb: need }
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
                est_tokens_per_s: Some(f.estimated_tps),
                memory_required_gb: f.memory_required_gb,
            },
            diff,
        )
    }
}

/// The file's size in GiB plus llmfit's own cache and overhead for this shape.
fn estimate_gb(h: &GgufFacts) -> Option<f64> {
    // only the fields llmfit needs for the cache; the quantization is a placeholder that cancels out below
    const QUANT: &str = "Q4_K_M";
    let model: LlmModel = serde_json::from_value(serde_json::json!({
        "name": h.architecture,
        "provider": "local",
        "parameter_count": "",
        "parameters_raw": h.parameters,
        "min_ram_gb": 0.0,
        "recommended_ram_gb": 0.0,
        "min_vram_gb": null,
        "quantization": QUANT,
        "context_length": h.context_length.unwrap_or(CONTEXT),
        "use_case": "local",
        "num_hidden_layers": h.layers,
        "hidden_size": h.embedding_length,
        "num_attention_heads": h.heads,
        "num_key_value_heads": h.kv_heads,
        "architecture": h.architecture,
    }))
    .ok()?;
    let context = h.context_length.map_or(CONTEXT, |c| c.min(CONTEXT));
    let overhead = (model.estimate_memory_gb(QUANT, context) - model.params_b() * quant_bpp(QUANT)).max(0.0);
    let gb = h.file_bytes as f64 / f64::from(1u32 << 30) + overhead;
    (gb.is_finite() && gb > 0.0).then_some(gb)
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
    fn an_unlisted_gguf_is_judged_from_its_header_and_measurement() {
        let facts = GgufFacts {
            architecture: "qwen".into(),
            parameters: 9_000_000_000,
            context_length: Some(32768),
            layers: Some(32),
            embedding_length: Some(4096),
            heads: Some(32),
            kv_heads: Some(8),
            file_bytes: 200,
        };
        let e = Engine::new();
        let ask = |memory_gb, hw: &Hardware| e.verdict_gguf(&facts, "PTQ1_0", Measured { memory_gb, tokens_per_s: None }, hw);

        let Verdict::Fit { fit, mode, best_quant, est_tokens_per_s, memory_required_gb } = ask(None, &SMALL) else { panic!("no verdict") };
        assert_eq!((fit, mode, best_quant.as_str(), est_tokens_per_s), (Fit::Perfect, Mode::Gpu, "PTQ1_0", None));
        // the tiny file plus the cache and overhead of a 32-layer model
        assert!(memory_required_gb > 0.5 && memory_required_gb < 4.0, "{memory_required_gb}");
        // the measured value wins, and a card that is too small leaves the processor
        assert!(matches!(ask(Some(6.5), &Hardware { vram_gb: Some(4.0), ..SMALL }), Verdict::Fit { mode: Mode::CpuOffload, fit: Fit::Good, .. }));
        assert!(matches!(ask(Some(40.0), &SMALL), Verdict::Fit { fit: Fit::TooTight, .. }));
        assert_eq!(e.verdict_gguf(&GgufFacts::default(), "x", Measured { memory_gb: Some(1.0), tokens_per_s: None }, &SMALL), Verdict::Unknown);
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

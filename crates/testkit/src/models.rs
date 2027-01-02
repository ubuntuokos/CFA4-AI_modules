//! Where the AI models used by tests live on a developer machine.
//!
//! One folder for all of them, so nothing is scattered over the disk (owner decision, 2027-01-02):
//! [`DEFAULT_MODELS_DIR`] (`/opt/AI-modells/CFA4`), overridable with `CFA4_AI_MODELS_DIR`.
//! Layout under the root: `<id>/` per model (for example `silero-vad/`, a Whisper id), `piper/` for
//! Piper voices, `llm/` for `.gguf` files. Tests never download; a missing model means SKIPPED.
//! The older variables (`CFA4_MODELS_DIR`, `CFA4_PIPER_MODELS_DIR`, `CFA4_TEST_LLM_MODEL_DIR`)
//! still win when set, so existing setups keep working.

use std::path::PathBuf;

/// The fixed developer-machine folder for test models.
pub const DEFAULT_MODELS_DIR: &str = "/opt/AI-modells/CFA4";

/// The variable that overrides [`DEFAULT_MODELS_DIR`].
pub const MODELS_DIR_ENV: &str = "CFA4_AI_MODELS_DIR";

/// The test-model root: `CFA4_AI_MODELS_DIR` if set and non-empty, else [`DEFAULT_MODELS_DIR`].
pub fn models_root() -> PathBuf {
    match std::env::var_os(MODELS_DIR_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(DEFAULT_MODELS_DIR),
    }
}

/// Candidate roots for a model directory, best first: the legacy variable `legacy_env` (if set),
/// then [`models_root`].
pub fn model_roots(legacy_env: &str) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var_os(legacy_env).filter(|v| !v.is_empty()).map(PathBuf::from).into_iter().collect();
    roots.push(models_root());
    roots
}

/// Piper voices folder: `CFA4_PIPER_MODELS_DIR`, else `<root>/piper`.
pub fn piper_dir() -> PathBuf {
    std::env::var_os("CFA4_PIPER_MODELS_DIR").filter(|v| !v.is_empty()).map_or_else(|| models_root().join("piper"), PathBuf::from)
}

/// LLM (`.gguf`) folder: `CFA4_TEST_LLM_MODEL_DIR`, else `<root>/llm`.
pub fn llm_dir() -> PathBuf {
    std::env::var_os("CFA4_TEST_LLM_MODEL_DIR").filter(|v| !v.is_empty()).map_or_else(|| models_root().join("llm"), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_override() {
        // The environment is not modified (set_var is unsafe); the default is checked only when unset.
        if std::env::var_os(MODELS_DIR_ENV).is_none() {
            assert_eq!(models_root(), PathBuf::from("/opt/AI-modells/CFA4"));
            assert_eq!(model_roots("CFA4_NO_SUCH_VAR_X"), vec![PathBuf::from("/opt/AI-modells/CFA4")]);
        }
    }
}

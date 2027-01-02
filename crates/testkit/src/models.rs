//! Where the AI models used by tests live on a developer machine.
//!
//! Owner decision (2027-01-02): every model a test needs is downloaded to **one** folder on the
//! developer machine, [`DEFAULT_MODELS_DIR`] (`/opt/AI-modells/CFA4`), and nowhere else: not into
//! `target/`, the home directory, `/tmp`, a Hugging Face or pip cache, or the repository.
//! `CFA4_MODELS_DIR` overrides the root (CI, a second machine); a per-model variable such as
//! `CFA4_KOKORO_DIR` or `CFA4_PIPER_MODELS_DIR` may still point at one model directory, and is
//! used before the root. Tests never download; without the model they print `SKIPPED`.
//!
//! Layout below the root: `<root>/<model id>/` (for example `whisper-tiny/`, `silero-vad/`),
//! or `<root>/<family>/...` for families kept together (`kokoro/`, `piper/`, `llm/`).

use std::path::{Path, PathBuf};

/// The fixed models root of a developer machine.
pub const DEFAULT_MODELS_DIR: &str = "/opt/AI-modells/CFA4";

/// The environment variable that overrides [`DEFAULT_MODELS_DIR`].
pub const MODELS_DIR_ENV: &str = "CFA4_MODELS_DIR";

/// The models root: `$CFA4_MODELS_DIR` when set and not empty, else [`DEFAULT_MODELS_DIR`].
pub fn models_root() -> PathBuf {
    resolve(std::env::var_os(MODELS_DIR_ENV))
}

/// `<models root>/<sub>`; `sub` may contain `/`. Not created, and never downloaded.
pub fn models_dir(sub: &str) -> PathBuf {
    let mut d = models_root();
    for part in sub.split('/').filter(|p| !p.is_empty()) {
        d.push(part);
    }
    d
}

/// A model directory named by `var` (a per-model override) when set and not empty, else
/// `<models root>/<sub>`.
pub fn model_dir_or(var: &str, sub: &str) -> PathBuf {
    match std::env::var_os(var).filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => models_dir(sub),
    }
}

fn resolve(env: Option<std::ffi::OsString>) -> PathBuf {
    match env.filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => Path::new(DEFAULT_MODELS_DIR).to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn the_default_root_is_the_owner_folder() {
        assert_eq!(resolve(None), PathBuf::from("/opt/AI-modells/CFA4"));
        assert_eq!(resolve(Some(OsString::new())), PathBuf::from("/opt/AI-modells/CFA4"));
    }

    #[test]
    fn the_environment_overrides_the_root() {
        assert_eq!(resolve(Some(OsString::from("/srv/m"))), PathBuf::from("/srv/m"));
    }

    #[test]
    fn a_model_dir_is_below_the_root() {
        let d = models_dir("whisper-tiny");
        assert_eq!(d.file_name().and_then(|n| n.to_str()), Some("whisper-tiny"));
        assert!(d.starts_with(models_root()));
        assert_eq!(models_dir("/a//b/"), models_root().join("a").join("b"));
    }
}

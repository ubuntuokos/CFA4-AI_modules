//! Where the AI models of the tests live on the owner's machine (owner decision, 2026-01-02).
//!
//! Every test that needs real weights (Whisper, Silero VAD, Piper voices, GGUF models) looks in
//! ONE place: `$CFA4_MODELS_DIR` if it is set and not empty, otherwise [`DEFAULT_MODELS_ROOT`]
//! (`/opt/AI-modells/CFA4`). Developer threads download test models there, never into
//! `target/models`, the home directory or any other per-checkout location. Nothing is downloaded
//! by the tests themselves (R4.7); a missing model means the test prints `SKIPPED` and passes.
//!
//! Layout below the root: `<root>/<model id>/` (for example `silero-vad/`, `whisper-tiny/`),
//! `<root>/piper/` for Piper voices and `<root>/llm/` for GGUF files.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The default model root on the reference machine. The folder name is spelled exactly so.
pub const DEFAULT_MODELS_ROOT: &str = "/opt/AI-modells/CFA4";

/// The environment variable that overrides [`DEFAULT_MODELS_ROOT`].
pub const MODELS_DIR_ENV: &str = "CFA4_MODELS_DIR";

/// The root from an optional override value (an empty value counts as unset).
pub fn models_root_from(override_dir: Option<&OsStr>) -> PathBuf {
    match override_dir.filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(DEFAULT_MODELS_ROOT),
    }
}

/// The model root: `$CFA4_MODELS_DIR` or [`DEFAULT_MODELS_ROOT`].
pub fn models_root() -> PathBuf {
    models_root_from(std::env::var_os(MODELS_DIR_ENV).as_deref())
}

/// `<model root>/<sub>` (not created; tests never write into the model root).
pub fn models_dir(sub: &str) -> PathBuf {
    let mut d = models_root();
    for part in sub.split('/').filter(|p| !p.is_empty() && *p != "..") {
        d.push(part);
    }
    d
}

/// `dir` if it exists as a directory.
pub fn existing_dir(dir: &Path) -> Option<PathBuf> {
    dir.is_dir().then(|| dir.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_root_is_the_owner_folder() {
        assert_eq!(models_root_from(None), PathBuf::from("/opt/AI-modells/CFA4"));
        assert_eq!(models_root_from(Some(OsStr::new(""))), PathBuf::from("/opt/AI-modells/CFA4"));
    }

    #[test]
    fn override_wins() {
        assert_eq!(models_root_from(Some(OsStr::new("/tmp/m"))), PathBuf::from("/tmp/m"));
    }

    #[test]
    fn subdir_cannot_escape_the_root() {
        let d = models_dir("../etc/x");
        assert!(d.starts_with(models_root()));
        assert!(!d.components().any(|c| c.as_os_str() == ".."));
    }
}

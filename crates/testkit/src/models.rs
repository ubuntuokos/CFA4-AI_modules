//! The shared root of the AI models used by tests (owner decision, István, 2027-01-02, R4.8).
//!
//! Tests never download models and never keep them anywhere else (`~/.cache`, `target/`, `/tmp`):
//! on the owner's machine every model lives under [`DEV_MODELS_ROOT`], `/opt/AI-modells/CFA4`.
//! `CFA4_MODELS_DIR` (an absolute path) overrides it, e.g. in cloud CI. A test whose model folder is
//! missing prints `SKIPPED` and returns; CI has no models, so it never depends on them.

use std::path::{Path, PathBuf};

/// The fixed model root on the owner's machine (spelled exactly so).
pub const DEV_MODELS_ROOT: &str = "/opt/AI-modells/CFA4";

/// The environment variable that overrides [`DEV_MODELS_ROOT`].
pub const MODELS_DIR_ENV: &str = "CFA4_MODELS_DIR";

/// `$CFA4_MODELS_DIR` if it is set to a non-empty absolute path, else [`DEV_MODELS_ROOT`].
pub fn root() -> PathBuf {
    resolve_root(std::env::var_os(MODELS_DIR_ENV).as_deref())
}

/// `<root>/<sub>`: the folder of one model family (for example `piper`, `kokoro`, `silero-vad`).
pub fn dir(sub: &str) -> PathBuf {
    root().join(sub)
}

/// The folder named by the environment variable `env` (non-empty), else [`dir`]`(sub)`.
pub fn dir_from_env_or(env: &str, sub: &str) -> PathBuf {
    match std::env::var_os(env).filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => dir(sub),
    }
}

/// `Some(dir)` if it is an existing directory; otherwise prints `SKIPPED: <what>: <dir> not found`
/// and returns `None` (the caller returns from the test).
pub fn dir_or_skip(what: &str, dir: &Path) -> Option<PathBuf> {
    if dir.is_dir() {
        Some(dir.to_path_buf())
    } else {
        eprintln!("SKIPPED: {what}: {} not found (models live under {MODELS_DIR_ENV} or {DEV_MODELS_ROOT})", dir.display());
        None
    }
}

fn resolve_root(env: Option<&std::ffi::OsStr>) -> PathBuf {
    match env.filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(p) => p,
        None => PathBuf::from(DEV_MODELS_ROOT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn default_is_the_owner_folder() {
        assert_eq!(resolve_root(None), PathBuf::from("/opt/AI-modells/CFA4"));
    }

    #[test]
    fn empty_or_relative_override_is_ignored() {
        assert_eq!(resolve_root(Some(OsStr::new(""))), PathBuf::from(DEV_MODELS_ROOT));
        assert_eq!(resolve_root(Some(OsStr::new("models"))), PathBuf::from(DEV_MODELS_ROOT));
    }

    #[test]
    fn absolute_override_wins() {
        assert_eq!(resolve_root(Some(OsStr::new("/srv/m"))), PathBuf::from("/srv/m"));
    }

    #[test]
    fn missing_dir_skips() {
        assert!(dir_or_skip("t", Path::new("/nonexistent/cfa4-models-x")).is_none());
        assert!(dir_or_skip("t", Path::new("/")).is_some());
    }
}

//! The `uv` command that builds the pinned environment. This module only *builds* the command
//! line (pure, testable); running it under supervision is gate CU-F2.

use std::path::Path;

/// Arguments of `uv sync` for the managed directory: locked, hash-checked, no network surprises.
pub fn sync_args(project_dir: &Path, venv_dir: &Path) -> Vec<String> {
    vec![
        "pip".into(),
        "install".into(),
        "--require-hashes".into(),
        "--no-deps".into(),
        "--python".into(),
        venv_dir.join("bin").join("python").display().to_string(),
        "--requirement".into(),
        project_dir.join("requirements.lock").display().to_string(),
    ]
}

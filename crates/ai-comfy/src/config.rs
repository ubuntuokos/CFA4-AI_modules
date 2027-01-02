//! What CFA4 writes for the managed ComfyUI: the model paths, the token check node and the start
//! command. The user configures nothing; `repair` puts any change back.

use std::path::{Path, PathBuf};

use crate::error::{ComfyError, io};
use crate::install::Layout;

/// The CFA4 access-check node, shipped inside this crate.
pub const TOKEN_NODE: &str = include_str!("../assets/cfa4_token/__init__.py");
/// Folder name of the node; besides it ComfyUI loads only verified nodes of CFA4's list.
pub const TOKEN_NODE_NAME: &str = "cfa4_token";
/// Environment variable that carries the token to the node.
pub const TOKEN_ENV: &str = "CFA4_COMFY_TOKEN";

/// Model folders ComfyUI looks up in the shared model store.
const MODEL_FOLDERS: &[&str] =
    &["checkpoints", "clip", "clip_vision", "controlnet", "diffusion_models", "embeddings", "loras", "text_encoders", "unet", "upscale_models", "vae"];

/// A double-quoted YAML scalar (a JSON string is one). Refuses paths that are not UTF-8 or not absolute.
fn quoted(path: &Path) -> Result<String, ComfyError> {
    if !path.is_absolute() {
        return Err(ComfyError::BadPath("the path must be absolute"));
    }
    let text = path.to_str().ok_or(ComfyError::BadPath("the path is not UTF-8"))?;
    serde_json::to_string(text).map_err(|_| ComfyError::BadPath("the path cannot be written"))
}

/// The content of `extra_model_paths.yaml` for the model store at `models`.
pub fn model_paths_yaml(models: &Path) -> Result<String, ComfyError> {
    let mut out = format!("# Written by CFA4; changes are reverted by ai.comfy.repair.\ncfa4:\n  base_path: {}\n", quoted(models)?);
    for f in MODEL_FOLDERS {
        out.push_str(&format!("  {f}: {f}\n"));
    }
    Ok(out)
}

/// The files CFA4 owns in the managed directory, with the content they must have.
pub fn managed_files(layout: &Layout, models: &Path) -> Result<Vec<(PathBuf, String)>, ComfyError> {
    Ok(vec![(layout.model_paths(), model_paths_yaml(models)?), (layout.custom_nodes().join(TOKEN_NODE_NAME).join("__init__.py"), TOKEN_NODE.to_owned())])
}

/// Writes one managed file through a temporary file and a rename.
pub fn write_managed(path: &Path, content: &[u8]) -> Result<(), ComfyError> {
    let dir = path.parent().ok_or(ComfyError::BadPath("no parent directory"))?;
    std::fs::create_dir_all(dir).map_err(io)?;
    let tmp = path.with_extension("cfa4-tmp");
    std::fs::write(&tmp, content).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(io)
}

/// ComfyUI arguments: loopback only, the given port, CFA4's own directories, no internet, no
/// custom node but the token check and the verified `nodes` of CFA4's list.
pub fn start_args(layout: &Layout, tag: &str, port: u16, reserve_vram_gb: Option<u32>, nodes: &[&str]) -> Vec<String> {
    let path = |p: PathBuf| p.display().to_string();
    let mut args = vec![
        "-s".to_owned(),
        path(layout.app_dir(tag).join("main.py")),
        "--listen".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--disable-auto-launch".into(),
        "--offline".into(),
        "--disable-all-custom-nodes".into(),
        "--whitelist-custom-nodes".into(),
        TOKEN_NODE_NAME.into(),
    ];
    args.extend(nodes.iter().map(|n| (*n).to_owned()));
    args.extend([
        "--extra-model-paths-config".into(),
        path(layout.model_paths()),
        "--user-directory".into(),
        path(layout.run_dir("user")),
        "--temp-directory".into(),
        // ComfyUI adds `temp` to this one itself.
        path(layout.base_dir()),
        "--input-directory".into(),
        path(layout.run_dir("input")),
        "--output-directory".into(),
        path(layout.run_dir("output")),
    ]);
    // The resource manager decides how much VRAM stays free for the rest of CFA4.
    if let Some(gb) = reserve_vram_gb {
        args.push("--reserve-vram".into());
        args.push(gb.to_string());
    }
    // Custom nodes come from CFA4's directory, not from the unpacked sources.
    args.push("--base-directory".into());
    args.push(path(layout.base_dir()));
    args
}

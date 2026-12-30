//! The check of a checkpoint's safetensors header. Only safetensors may enter the model registry
//! (plan section 8); a pickle, a truncated file or a header that lies about its offsets is refused.
//! The tensor bytes are hashed elsewhere and never loaded here.

use std::path::Path;

use cfa4_ai_models::Verdict;
use cfa4_ai_models::safetensors::{self, Limits};

use crate::error::TrainError;

/// The largest header accepted (the format itself allows more; a training checkpoint does not need it).
const MAX_HEADER: u64 = 16 << 20;
/// At most this many tensors in one file.
const MAX_TENSORS: usize = 100_000;

/// What the header says about the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub tensors: usize,
    pub data_bytes: u64,
}

/// Check the header of the file at `path` against the file's real size, with the inspection the
/// model manager uses (CFA4-MODEL-MANAGER-001 §15.3/A). Only the header is read.
pub fn check(path: &Path) -> Result<Summary, TrainError> {
    let limits = Limits { max_header_bytes: MAX_HEADER, max_tensors: MAX_TENSORS };
    let report = safetensors::inspect_with(path, limits).map_err(|e| TrainError::checkpoint(e.to_string()))?;
    if report.verdict != Verdict::Clean {
        let why = report.findings.first().map_or("refused", |f| f.description.as_str());
        return Err(TrainError::checkpoint(why));
    }
    let tensors = usize::try_from(report.tensor_count).map_err(|_| TrainError::checkpoint("too many tensors"))?;
    Ok(Summary { tensors, data_bytes: report.data_bytes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;

    fn file(dir: &Path, name: &str, header: &str, data: &[u8]) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut f = File::create(&path).unwrap();
        f.write_all(&(header.len() as u64).to_le_bytes()).unwrap();
        f.write_all(header.as_bytes()).unwrap();
        f.write_all(data).unwrap();
        path
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cfa4-st-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_good_file_passes_and_liars_are_refused() {
        let dir = tmp("check");
        let good = file(&dir, "g", r#"{"w":{"dtype":"F32","shape":[2],"data_offsets":[0,8]}}"#, &[0; 8]);
        assert_eq!(check(&good).unwrap(), Summary { tensors: 1, data_bytes: 8 });
        let short = file(&dir, "s", r#"{"w":{"dtype":"F32","shape":[4],"data_offsets":[0,16]}}"#, &[0; 8]);
        assert!(check(&short).is_err(), "offsets beyond the file");
        let overlap = file(&dir, "o", r#"{"a":{"dtype":"U8","shape":[4],"data_offsets":[0,4]},"b":{"dtype":"U8","shape":[4],"data_offsets":[2,6]}}"#, &[0; 8]);
        assert!(check(&overlap).is_err());
        let dtype = file(&dir, "d", r#"{"a":{"dtype":"PICKLE","shape":[1],"data_offsets":[0,1]}}"#, &[0; 1]);
        assert!(check(&dtype).is_err());
        let pickle = dir.join("p");
        std::fs::write(&pickle, b"\x80\x04\x95 pickle bytes here....").unwrap();
        assert!(check(&pickle).is_err());
        std::fs::write(dir.join("tiny"), b"abc").unwrap();
        assert!(check(&dir.join("tiny")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}

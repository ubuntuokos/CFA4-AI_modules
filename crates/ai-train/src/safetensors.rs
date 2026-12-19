//! A bounded check of a safetensors file header. Only safetensors may enter the model registry
//! (plan section 8); a pickle, a truncated file or a header that lies about its offsets is refused.
//! Only the header is read: the tensor bytes are hashed elsewhere and never loaded here.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde_json::Value;

use crate::error::TrainError;

/// The largest header accepted (the format itself allows more; a training checkpoint does not need it).
const MAX_HEADER: u64 = 16 << 20;
/// At most this many tensors in one file.
const MAX_TENSORS: usize = 100_000;
const DTYPES: [&str; 12] = ["F64", "F32", "F16", "BF16", "I64", "I32", "I16", "I8", "U64", "U32", "U16", "U8"];

/// What the header says about the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub tensors: usize,
    pub data_bytes: u64,
}

fn bad(detail: impl Into<String>) -> TrainError {
    TrainError::checkpoint(detail)
}

/// Check the header of the file at `path` against the file's real size.
pub fn check(path: &Path) -> Result<Summary, TrainError> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut len = [0u8; 8];
    file.read_exact(&mut len).map_err(|_| bad("shorter than the 8-byte header length"))?;
    let header_len = u64::from_le_bytes(len);
    if header_len == 0 || header_len > MAX_HEADER || header_len.saturating_add(8) > size {
        return Err(bad("header length is not plausible"));
    }
    let mut raw = vec![0u8; usize::try_from(header_len).map_err(|_| bad("header too large"))?];
    file.read_exact(&mut raw)?;
    let header: Value = serde_json::from_slice(&raw).map_err(|e| bad(format!("header is not JSON: {e}")))?;
    let map = header.as_object().ok_or_else(|| bad("header is not an object"))?;
    let data_size = size - 8 - header_len;
    let mut spans: Vec<(u64, u64)> = Vec::new();
    for (name, entry) in map {
        if name == "__metadata__" {
            continue;
        }
        let dtype = entry.get("dtype").and_then(Value::as_str).ok_or_else(|| bad(format!("{name}: no dtype")))?;
        if !DTYPES.contains(&dtype) {
            return Err(bad(format!("{name}: dtype {dtype} is not allowed")));
        }
        let offsets = entry.get("data_offsets").and_then(Value::as_array).ok_or_else(|| bad(format!("{name}: no data_offsets")))?;
        let (begin, end) = match offsets.as_slice() {
            [b, e] => (b.as_u64(), e.as_u64()),
            _ => (None, None),
        };
        let (Some(begin), Some(end)) = (begin, end) else { return Err(bad(format!("{name}: bad data_offsets"))) };
        if begin > end || end > data_size {
            return Err(bad(format!("{name}: data_offsets outside the file")));
        }
        spans.push((begin, end));
        if spans.len() > MAX_TENSORS {
            return Err(bad("too many tensors"));
        }
    }
    spans.sort_unstable();
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(bad("tensor data overlaps"));
    }
    Ok(Summary { tensors: spans.len(), data_bytes: data_size })
}

#[cfg(test)]
mod tests {
    use super::*;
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

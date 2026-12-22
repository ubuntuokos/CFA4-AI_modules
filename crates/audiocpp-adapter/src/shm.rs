//! Shared-memory PCM segments named `/cfa4-ai-<name>` (speech-worker pattern, no `unsafe`).

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Default Linux POSIX SHM directory.
pub const SHM_DIR: &str = "/dev/shm";
/// Upper bound for one PCM buffer (about 6 hours of 48 kHz stereo f32).
pub const MAX_PCM_BYTES: u64 = 1 << 30;

/// Sidecar metadata written next to the PCM file (D8/U7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcmMeta {
    pub sample_rate: u32,
    pub channels: u16,
    pub format: String,
    pub layout: String,
    pub frames: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ShmError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Io(String),
}

fn check_name(name: &str) -> Result<&str, ShmError> {
    let n = name.strip_prefix('/').unwrap_or(name);
    if n.is_empty() || n.contains('/') || n.contains("..") {
        return Err(ShmError::Invalid("bad shared-memory name".into()));
    }
    if !n.starts_with("cfa4-ai-") {
        return Err(ShmError::Invalid("shared-memory name must start with cfa4-ai-".into()));
    }
    if !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(ShmError::Invalid("shared-memory name has illegal characters".into()));
    }
    Ok(n)
}

/// Resolves `/cfa4-ai-<name>` under `dir`.
pub fn shm_path(dir: &Path, name: &str) -> Result<PathBuf, ShmError> {
    Ok(dir.join(check_name(name)?))
}

fn meta_path(pcm: &Path) -> PathBuf {
    let mut p = pcm.as_os_str().to_os_string();
    p.push(".meta.json");
    PathBuf::from(p)
}

fn check_rate_channels(sample_rate: u32, channels: u16) -> Result<(), ShmError> {
    const RATES: &[u32] = &[16_000, 22_050, 24_000, 44_100, 48_000, 88_200, 96_000, 176_400];
    if !RATES.contains(&sample_rate) {
        return Err(ShmError::Invalid(format!("unsupported sample_rate {sample_rate}")));
    }
    if channels == 0 || channels > 8 {
        return Err(ShmError::Invalid("channels must be 1..=8".into()));
    }
    Ok(())
}

/// Writes interleaved little-endian f32 PCM and its metadata sidecar.
pub fn write_pcm(dir: &Path, name: &str, samples: &[f32], sample_rate: u32, channels: u16) -> Result<PcmMeta, ShmError> {
    check_rate_channels(sample_rate, channels)?;
    if channels == 0 {
        return Err(ShmError::Invalid("channels must be 1..=8".into()));
    }
    if !samples.len().is_multiple_of(usize::from(channels)) {
        return Err(ShmError::Invalid("sample count is not a multiple of channels".into()));
    }
    let frames = (samples.len() / usize::from(channels)) as u64;
    let bytes_len = (samples.len() as u64).checked_mul(4).ok_or_else(|| ShmError::Invalid("pcm size overflow".into()))?;
    if bytes_len > MAX_PCM_BYTES {
        return Err(ShmError::Invalid("pcm buffer exceeds 1 GiB".into()));
    }
    let path = shm_path(dir, name)?;
    let mut bytes = Vec::with_capacity(samples.len().saturating_mul(4));
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(&path, &bytes).map_err(|e| ShmError::Io(e.to_string()))?;
    let meta = PcmMeta { sample_rate, channels, format: "pcm-f32".into(), layout: "interleaved".into(), frames };
    let json = serde_json::to_vec(&meta).map_err(|e| ShmError::Invalid(e.to_string()))?;
    fs::write(meta_path(&path), json).map_err(|e| ShmError::Io(e.to_string()))?;
    Ok(meta)
}

/// Reads interleaved f32 PCM and metadata. Hostile sizes are rejected.
pub fn read_pcm(dir: &Path, name: &str) -> Result<(Vec<f32>, PcmMeta), ShmError> {
    let path = shm_path(dir, name)?;
    let meta_bytes = fs::read(meta_path(&path)).map_err(|e| ShmError::Io(e.to_string()))?;
    let meta: PcmMeta = serde_json::from_slice(&meta_bytes).map_err(|e| ShmError::Invalid(e.to_string()))?;
    check_rate_channels(meta.sample_rate, meta.channels)?;
    if meta.format != "pcm-f32" || meta.layout != "interleaved" {
        return Err(ShmError::Invalid("unsupported PCM format".into()));
    }
    let mut f = OpenOptions::new().read(true).open(&path).map_err(|e| ShmError::Io(e.to_string()))?;
    let size = f.metadata().map_err(|e| ShmError::Io(e.to_string()))?.len();
    if size > MAX_PCM_BYTES || !size.is_multiple_of(4) {
        return Err(ShmError::Invalid("pcm file size is hostile".into()));
    }
    let expect =
        meta.frames.checked_mul(u64::from(meta.channels)).and_then(|n| n.checked_mul(4)).ok_or_else(|| ShmError::Invalid("frame count overflow".into()))?;
    if expect != size {
        return Err(ShmError::Invalid("pcm size does not match metadata".into()));
    }
    f.seek(SeekFrom::Start(0)).map_err(|e| ShmError::Io(e.to_string()))?;
    let mut bytes = vec![0u8; usize::try_from(size).map_err(|e| ShmError::Invalid(e.to_string()))?];
    f.read_exact(&mut bytes).map_err(|e| ShmError::Io(e.to_string()))?;
    let samples = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Ok((samples, meta))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_round_trip_keeps_rate_and_channels() {
        let dir = tempfile::tempdir().unwrap();
        let samples = vec![0.0f32, 0.5, -0.5, 0.25];
        let meta = write_pcm(dir.path(), "cfa4-ai-t1", &samples, 48_000, 2).unwrap();
        assert_eq!(meta.frames, 2);
        let (got, m) = read_pcm(dir.path(), "/cfa4-ai-t1").unwrap();
        assert_eq!(got, samples);
        assert_eq!(m.sample_rate, 48_000);
        assert_eq!(m.channels, 2);
    }

    #[test]
    fn traversal_and_bad_rate_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(shm_path(dir.path(), "/cfa4-ai-../x").is_err());
        assert!(write_pcm(dir.path(), "cfa4-ai-t1", &[0.0], 12_345, 1).is_err());
        assert!(write_pcm(dir.path(), "other", &[0.0], 48_000, 1).is_err());
    }
}

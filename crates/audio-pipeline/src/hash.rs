//! SHA-256 of PCM and text. Identity is the hash (AC-17).

use sha2::{Digest, Sha256};

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(char::from(b"0123456789abcdef"[(b >> 4) as usize]));
        out.push(char::from(b"0123456789abcdef"[(b & 0x0f) as usize]));
    }
    out
}

/// SHA-256 of interleaved f32 PCM (little-endian bits).
pub fn sha256_pcm(pcm: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(pcm.len().saturating_mul(4));
    for s in pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    sha256_hex(&bytes)
}

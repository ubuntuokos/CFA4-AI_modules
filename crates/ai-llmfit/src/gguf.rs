//! The few facts of a GGUF header that the fit verdict needs (CFA4-MODEL-MANAGER-001 6a.8).
//!
//! The file is hostile input: every count and length is bounded, nothing is allocated from a length
//! the file claims beyond [`MAX_STRING`], and tensor data is never read.

use std::{
    fs::File,
    io::{self, BufReader, Read},
    path::Path,
};

const MAX_STRING: u64 = 1 << 16;
const MAX_ENTRIES: u64 = 100_000;
const MAX_ARRAY: u64 = 4_000_000;
const MAX_HEADER_BYTES: u64 = 256 << 20;
const MAX_DIMS: u32 = 4;

/// What the header says about the model. A missing value is `None`, never guessed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub architecture: String,
    /// Sum of the tensor sizes.
    pub parameters: u64,
    pub context_length: Option<u32>,
    pub layers: Option<u32>,
    pub embedding_length: Option<u32>,
    pub heads: Option<u32>,
    pub kv_heads: Option<u32>,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("not a usable GGUF file: {what}"))
}

fn bytes<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn u32_of(r: &mut impl Read) -> io::Result<u32> {
    Ok(u32::from_le_bytes(bytes(r)?))
}

fn u64_of(r: &mut impl Read) -> io::Result<u64> {
    Ok(u64::from_le_bytes(bytes(r)?))
}

fn skip(r: &mut impl Read, n: u64) -> io::Result<()> {
    let skipped = io::copy(&mut r.by_ref().take(n), &mut io::sink())?;
    if skipped == n { Ok(()) } else { Err(bad("truncated")) }
}

fn string(r: &mut impl Read) -> io::Result<String> {
    let len = u64_of(r)?;
    if len > MAX_STRING {
        // long texts (chat templates) are of no interest here
        skip(r, len)?;
        return Ok(String::new());
    }
    let mut b = vec![0u8; usize::try_from(len).map_err(|_| bad("string length"))?];
    r.read_exact(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// Bytes of a fixed-size value type; `None` for strings and arrays.
fn width(kind: u32) -> Option<u64> {
    match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

enum Value {
    Text(String),
    Number(u64),
    Other,
}

fn value(r: &mut impl Read, kind: u32) -> io::Result<Value> {
    Ok(match kind {
        8 => Value::Text(string(r)?),
        4 => Value::Number(u64::from(u32_of(r)?)),
        10 => Value::Number(u64_of(r)?),
        9 => {
            let item = u32_of(r)?;
            let count = u64_of(r)?;
            if count > MAX_ARRAY {
                return Err(bad("array too long"));
            }
            match width(item) {
                Some(w) => skip(r, count.saturating_mul(w))?,
                None if item == 8 => {
                    for _ in 0..count {
                        let len = u64_of(r)?;
                        skip(r, len)?;
                    }
                }
                None => return Err(bad("unknown array type")),
            }
            Value::Other
        }
        k => {
            skip(r, width(k).ok_or_else(|| bad("unknown value type"))?)?;
            Value::Other
        }
    })
}

/// Reads the header of `path`.
///
/// # Errors
/// The file cannot be read, is not GGUF version 2 or 3, or its header is truncated or out of bounds.
pub fn read(path: &Path) -> io::Result<Header> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(bad("not a regular file"));
    }
    parse(&mut BufReader::new(File::open(path)?).take(MAX_HEADER_BYTES))
}

fn parse(r: &mut impl Read) -> io::Result<Header> {
    if &bytes::<4>(r)? != b"GGUF" {
        return Err(bad("wrong magic"));
    }
    if !matches!(u32_of(r)?, 2 | 3) {
        return Err(bad("unsupported version"));
    }
    let tensors = u64_of(r)?;
    let entries = u64_of(r)?;
    if tensors > MAX_ENTRIES || entries > MAX_ENTRIES {
        return Err(bad("too many entries"));
    }
    let mut out = Header::default();
    let mut numbers: Vec<(String, u32)> = Vec::new();
    for _ in 0..entries {
        let key = string(r)?;
        let kind = u32_of(r)?;
        match value(r, kind)? {
            Value::Text(t) if key == "general.architecture" => out.architecture = t,
            Value::Number(n) => {
                if let Ok(n) = u32::try_from(n)
                    && n > 0
                {
                    numbers.push((key, n));
                }
            }
            _ => {}
        }
    }
    let find = |name: &str| {
        let key = format!("{}.{name}", out.architecture);
        numbers.iter().find(|(k, _)| *k == key).map(|(_, n)| *n)
    };
    out.context_length = find("context_length");
    out.layers = find("block_count");
    out.embedding_length = find("embedding_length");
    out.heads = find("attention.head_count");
    out.kv_heads = find("attention.head_count_kv");
    for _ in 0..tensors {
        string(r)?;
        let dims = u32_of(r)?;
        if dims > MAX_DIMS {
            return Err(bad("too many tensor dimensions"));
        }
        let mut n: u64 = 1;
        for _ in 0..dims {
            n = n.saturating_mul(u64_of(r)?);
        }
        out.parameters = out.parameters.saturating_add(n);
        // type and offset
        skip(r, 12)?;
    }
    if out.architecture.is_empty() || out.parameters == 0 {
        return Err(bad("no architecture or no tensor"));
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u64).to_le_bytes());
        out.extend(s.as_bytes());
    }

    /// A header of a small model: `layers` blocks and one tensor of `parameters` elements.
    pub(crate) fn sample(parameters: u64, layers: u32) -> Vec<u8> {
        let mut v = b"GGUF".to_vec();
        v.extend(3u32.to_le_bytes());
        v.extend(1u64.to_le_bytes());
        v.extend(7u64.to_le_bytes());
        text(&mut v, "general.architecture");
        v.extend(8u32.to_le_bytes());
        text(&mut v, "qwen");
        for (key, n) in
            [("context_length", 32768), ("block_count", layers), ("embedding_length", 4096), ("attention.head_count", 32), ("attention.head_count_kv", 8)]
        {
            text(&mut v, &format!("qwen.{key}"));
            v.extend(4u32.to_le_bytes());
            v.extend(n.to_le_bytes());
        }
        text(&mut v, "tokenizer.ggml.tokens");
        v.extend(9u32.to_le_bytes());
        v.extend(8u32.to_le_bytes());
        v.extend(2u64.to_le_bytes());
        text(&mut v, "a");
        text(&mut v, "b");
        text(&mut v, "weights");
        v.extend(1u32.to_le_bytes());
        v.extend(parameters.to_le_bytes());
        v.extend([0u8; 12]);
        v
    }

    #[test]
    fn reads_the_facts_of_a_header() {
        let h = parse(&mut sample(9_000_000_000, 32).as_slice()).unwrap();
        assert_eq!(h.architecture, "qwen");
        assert_eq!(h.parameters, 9_000_000_000);
        assert_eq!((h.context_length, h.layers, h.heads, h.kv_heads), (Some(32768), Some(32), Some(32), Some(8)));
    }

    #[test]
    fn hostile_headers_are_errors_not_panics() {
        let good = sample(100, 2);
        for cut in 0..good.len() {
            assert!(parse(&mut &good[..cut]).is_err(), "{cut}");
        }
        // every byte position overwritten with a huge length must end in a value or an error
        for at in 0..good.len() {
            let mut b = good.clone();
            for x in b.iter_mut().skip(at).take(8) {
                *x = 0xff;
            }
            let _ = parse(&mut b.as_slice());
        }
    }
}

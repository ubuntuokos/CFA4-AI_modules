//! Checks the Gaussian splat file an engine wrote.

use crate::ReconError;
use cfa4_spatial_model::{ArtifactKind, ArtifactRef};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

/// Longest header in bytes.
const MAX_HEADER: u64 = 64 * 1024;
/// Most properties of a splat; degree 3 has 62.
const MAX_PROPERTIES: usize = 256;
/// Most splats of a file.
pub const MAX_SPLATS: u64 = 100_000_000;

const NEEDED: [&str; 14] = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];

/// A splat file whose every value was read.
#[derive(Clone, Debug, PartialEq)]
pub struct SplatFile {
    pub artifact: ArtifactRef,
    pub splats: u64,
    /// Degree of the spherical harmonics, 0…3.
    pub sh_degree: u8,
    /// Corners of the box around the centres, in the file's own axes.
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Reads the whole file once: the header, that every number is finite, that every rotation is one,
/// that the size is exact, and the SHA-256.
pub fn check_splat(path: &Path) -> Result<SplatFile, ReconError> {
    let bad = |why: &str| ReconError::invalid(path.display().to_string(), why);
    let mut reader = Hashing { inner: BufReader::with_capacity(1 << 20, File::open(path).map_err(ReconError::io(path))?), hash: Sha256::new(), bytes: 0 };
    let (splats, properties) = header(&mut reader, path)?;

    let find = |name: &str| properties.iter().position(|(n, _)| n == name);
    let mut place = [0usize; 14];
    for (slot, name) in place.iter_mut().zip(NEEDED) {
        *slot =
            find(name).filter(|i| properties.get(*i).is_some_and(|p| p.1)).ok_or_else(|| bad(&format!("the property {name} is missing or is not a float")))?;
    }
    let rest = properties.iter().filter(|(n, _)| n.starts_with("f_rest_")).count();
    let sh_degree = match rest {
        0 => 0,
        9 => 1,
        24 => 2,
        45 => 3,
        _ => return Err(bad("the number of f_rest properties fits no degree")),
    };
    if !(0..rest).all(|i| find(&format!("f_rest_{i}")).is_some()) {
        return Err(bad("the f_rest properties are not numbered in one row"));
    }

    let stride: usize = properties.iter().map(|(_, float)| if *float { 4 } else { 1 }).sum();
    let mut row = vec![0u8; stride];
    let mut values = vec![0f32; properties.len()];
    let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for _ in 0..splats {
        reader.fill(&mut row).map_err(ReconError::io(path))?;
        let mut left = row.as_slice();
        for (value, (_, float)) in values.iter_mut().zip(&properties) {
            if *float {
                let Some((b, tail)) = left.split_first_chunk::<4>() else { return Err(bad("the file is cut off")) };
                (*value, left) = (f32::from_le_bytes(*b), tail);
            } else {
                let Some((b, tail)) = left.split_first() else { return Err(bad("the file is cut off")) };
                (*value, left) = (f32::from(*b), tail);
            }
        }
        if !values.iter().all(|v| v.is_finite()) {
            return Err(bad("a value is not finite"));
        }
        let at = place.map(|i| values.get(i).copied().unwrap_or(0.0));
        let [x, y, z, .., r0, r1, r2, r3] = at;
        if [r0, r1, r2, r3].iter().all(|r| *r == 0.0) {
            return Err(bad("a rotation is zero"));
        }
        for ((lo, hi), v) in min.iter_mut().zip(&mut max).zip([x, y, z]) {
            *lo = lo.min(v);
            *hi = hi.max(v);
        }
    }
    if !reader.inner.fill_buf().map_err(ReconError::io(path))?.is_empty() {
        return Err(bad("there is data after the last splat"));
    }
    let sha256 = reader.hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let artifact =
        ArtifactRef { kind: ArtifactKind::GaussianSplat, sha256, bytes: reader.bytes, format: "ply".into(), format_version: "binary_little_endian 1.0".into() };
    Ok(SplatFile { artifact, splats, sh_degree, min, max })
}

/// The number of splats and the properties in order; `true` for a float, `false` for a byte.
fn header(reader: &mut Hashing, path: &Path) -> Result<(u64, Vec<(String, bool)>), ReconError> {
    let bad = |why: &str| ReconError::invalid(path.display().to_string(), why);
    let mut splats = None;
    let mut properties: Vec<(String, bool)> = Vec::new();
    let mut number = 0u32;
    loop {
        let line = reader.line().map_err(ReconError::io(path))?;
        if reader.bytes > MAX_HEADER {
            return Err(bad("the header is too long"));
        }
        let line = std::str::from_utf8(&line).ok().and_then(|l| l.strip_suffix('\n')).ok_or_else(|| bad("not a PLY header"))?;
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        number += 1;
        match (number, words.as_slice()) {
            (1, ["ply"]) | (2, ["format", "binary_little_endian", "1.0"]) => {}
            (1, _) => return Err(bad("not a PLY file")),
            (2, _) => return Err(bad("not a binary little-endian PLY file")),
            (_, ["comment" | "obj_info", ..]) => {}
            (_, ["element", "vertex", n]) if splats.is_none() => splats = n.parse::<u64>().ok(),
            (_, ["element", ..]) => return Err(bad("the file has something else than one list of splats")),
            (_, ["property", kind @ ("float" | "float32" | "uchar" | "uint8"), name]) if splats.is_some() => {
                if properties.len() >= MAX_PROPERTIES || properties.iter().any(|(n, _)| n == name) {
                    return Err(bad("too many properties, or one twice"));
                }
                properties.push(((*name).to_owned(), kind.starts_with('f')));
            }
            (_, ["end_header"]) => break,
            _ => return Err(bad("the header has a line that is not understood")),
        }
    }
    match splats {
        Some(n) if (1..=MAX_SPLATS).contains(&n) => Ok((n, properties)),
        _ => Err(bad("the number of splats is missing, zero or too large")),
    }
}

struct Hashing {
    inner: BufReader<File>,
    hash: Sha256,
    bytes: u64,
}

impl Hashing {
    fn line(&mut self) -> std::io::Result<Vec<u8>> {
        let mut line = Vec::new();
        (&mut self.inner).take(MAX_HEADER).read_until(b'\n', &mut line)?;
        self.count(&line);
        Ok(line)
    }
    fn fill(&mut self, row: &mut [u8]) -> std::io::Result<()> {
        self.inner.read_exact(row)?;
        self.count(row);
        Ok(())
    }
    fn count(&mut self, data: &[u8]) {
        self.hash.update(data);
        self.bytes = self.bytes.saturating_add(data.len() as u64);
    }
}

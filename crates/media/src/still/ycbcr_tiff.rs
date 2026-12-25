//! Uncompressed and PackBits YCbCr TIFFs (TIFF 6.0 §21), as ffmpeg writes from YUV sources. The
//! image crate reads YCbCr only inside JPEG compression, so these are decoded here: 8-bit chunky
//! data units of any subsampling (1, 2 or 4 each way), converted to RGB with the file's
//! YCbCrCoefficients and ReferenceBlackWhite (§20), chroma repeated across each data unit.
//!
//! Every number comes from the file: sizes, strip offsets and counts are checked before use, the
//! picture is capped at [`MAX_PIXELS`], and PackBits output stops at the bytes the image needs.

use cfa4_dng::tiff::{Entry, Tiff, tags};

use super::Raster;
use crate::{MediaError, Result};

/// Largest picture decoded (1 GiB of RGBA), as for animated images.
const MAX_PIXELS: u64 = 1 << 28;

/// Typed metadata expands every integer to eight bytes, independently of the pixel limit: the
/// cumulative count of the fields read here is bounded before any of those arrays is allocated.
const MAX_METADATA_VALUES: u64 = (64 << 20) / 8;

const PHOTOMETRIC_YCBCR: u64 = 6;
const COMPRESSION_NONE: u64 = 1;
const COMPRESSION_PACKBITS: u64 = 32773;
const YCBCR_COEFFICIENTS: u16 = 529;
const YCBCR_SUBSAMPLING: u16 = 530;
const REFERENCE_BLACK_WHITE: u16 = 532;

/// The first unsigned value, after validating the whole field; a huge count allocates nothing.
fn first_uint(t: &Tiff<'_>, e: &Entry) -> Option<u64> {
    t.value_bytes(e).ok()?;
    let mut first = *e;
    first.count = first.count.min(1);
    t.uint(&first).ok()
}

/// Whether `bytes` is a TIFF whose first image is uncompressed or PackBits YCbCr (the ones this
/// module decodes instead of the image crate).
pub fn sniff(bytes: &[u8]) -> bool {
    let Ok((t, first)) = Tiff::new(bytes) else { return false };
    let Ok((ifd, _)) = t.read_ifd(first, 0) else { return false };
    let num = |tag| ifd.get(tag).and_then(|e| first_uint(&t, e));
    num(tags::PHOTOMETRIC) == Some(PHOTOMETRIC_YCBCR) && matches!(num(tags::COMPRESSION).unwrap_or(COMPRESSION_NONE), COMPRESSION_NONE | COMPRESSION_PACKBITS)
}

/// Decode the first image of a YCbCr TIFF (see [`sniff`]) to RGBA.
pub fn decode(name: &str, bytes: &[u8]) -> Result<Raster> {
    let bad = |what: &str| MediaError::Decode(format!("{name}: YCbCr TIFF: {what}"));
    let unsupported = |what: &str| MediaError::Unsupported(format!("{name}: YCbCr TIFF with {what}"));
    let (t, first) = Tiff::new(bytes).map_err(|_| bad("not a TIFF"))?;
    let (ifd, _) = t.read_ifd(first, 0).map_err(|_| bad("unreadable image directory"))?;
    let used = [
        tags::IMAGE_WIDTH,
        tags::IMAGE_LENGTH,
        tags::BITS_PER_SAMPLE,
        tags::PHOTOMETRIC,
        tags::COMPRESSION,
        tags::STRIP_OFFSETS,
        tags::SAMPLES_PER_PIXEL,
        tags::STRIP_BYTE_COUNTS,
        tags::PLANAR_CONFIGURATION,
        YCBCR_COEFFICIENTS,
        YCBCR_SUBSAMPLING,
        REFERENCE_BLACK_WHITE,
    ];
    let values: u64 = used.iter().filter_map(|&tag| ifd.get(tag)).map(|e| u64::from(e.count)).fold(0, u64::saturating_add);
    if values > MAX_METADATA_VALUES {
        return Err(unsupported("metadata over the 64 MiB decoded-value budget"));
    }
    let uints = |tag: u16| -> Result<Option<Vec<u64>>> { ifd.get(tag).map(|e| t.uints(e).map_err(|_| bad("unreadable field"))).transpose() };
    let one = |tag: u16| -> Result<Option<u64>> { Ok(uints(tag)?.and_then(|v| v.first().copied())) };

    let width = one(tags::IMAGE_WIDTH)?.ok_or_else(|| bad("no ImageWidth"))?;
    let height = one(tags::IMAGE_LENGTH)?.ok_or_else(|| bad("no ImageLength"))?;
    if width == 0 || height == 0 {
        return Err(bad("empty image"));
    }
    if width.saturating_mul(height) > MAX_PIXELS {
        return Err(unsupported("more than 268 million pixels"));
    }
    if one(tags::SAMPLES_PER_PIXEL)?.unwrap_or(1) != 3 {
        return Err(unsupported("other than three samples per pixel"));
    }
    if uints(tags::BITS_PER_SAMPLE)?.unwrap_or_else(|| vec![1]).iter().any(|&b| b != 8) {
        return Err(unsupported("other than 8 bits per sample"));
    }
    if one(tags::PLANAR_CONFIGURATION)?.unwrap_or(1) != 1 {
        return Err(unsupported("separate planes"));
    }
    if ifd.get(tags::TILE_OFFSETS).is_some() {
        return Err(unsupported("tiles"));
    }
    let compression = one(tags::COMPRESSION)?.unwrap_or(COMPRESSION_NONE);
    let sub = uints(YCBCR_SUBSAMPLING)?.unwrap_or_else(|| vec![2, 2]);
    let (sh, sv) = match sub.as_slice() {
        [h, v, ..] if [1, 2, 4].contains(h) && [1, 2, 4].contains(v) => (*h, *v),
        _ => return Err(bad("invalid YCbCrSubSampling")),
    };
    // §21: the data units cover the image rounded up to whole units.
    let (units_x, units_y) = (width.div_ceil(sh), height.div_ceil(sv));
    let unit_len = sh * sv + 2;
    let need = usize::try_from(units_x.saturating_mul(units_y).saturating_mul(unit_len)).map_err(|_| bad("too large"))?;

    if !file_can_hold(bytes.len(), compression != COMPRESSION_NONE, need) {
        return Err(bad("image data shorter than the image"));
    }
    let offsets = uints(tags::STRIP_OFFSETS)?.ok_or_else(|| bad("no StripOffsets"))?;
    let counts = uints(tags::STRIP_BYTE_COUNTS)?.ok_or_else(|| bad("no StripByteCounts"))?;
    // fallible: `need` can be hundreds of MiB for a small PackBits file, and a refused reservation must be an error, not an abort
    let mut units: Vec<u8> = Vec::new();
    units.try_reserve_exact(need).map_err(|_| bad("image too large to decode"))?;
    let mut strip_bytes = 0usize;
    for (&off, &len) in offsets.iter().zip(&counts) {
        if units.len() >= need {
            break;
        }
        let strip = usize::try_from(off)
            .ok()
            .zip(usize::try_from(len).ok())
            .and_then(|(o, l)| bytes.get(o..o.checked_add(l)?))
            .ok_or_else(|| bad("strip outside the file"))?;
        // strips of one image do not overlap, so together they cannot exceed the file
        strip_bytes = strip_bytes.saturating_add(strip.len());
        if strip_bytes > bytes.len() {
            return Err(bad("strips overlap"));
        }
        match compression {
            COMPRESSION_NONE => units.extend_from_slice(strip.get(..need - units.len()).unwrap_or(strip)),
            _ => unpackbits(strip, &mut units, need),
        }
    }
    if units.len() < need {
        return Err(bad("image data shorter than the image"));
    }

    let coeffs = match ifd.get(YCBCR_COEFFICIENTS) {
        Some(e) => t.floats(e).map_err(|_| bad("unreadable YCbCrCoefficients"))?,
        None => vec![0.299, 0.587, 0.114],
    };
    let [lr, lg, lb] = coeffs.get(..3).and_then(|c| <[f64; 3]>::try_from(c).ok()).ok_or_else(|| bad("invalid YCbCrCoefficients"))?;
    if lg.abs() < 1e-6 {
        return Err(bad("invalid YCbCrCoefficients"));
    }
    let rbw = match ifd.get(REFERENCE_BLACK_WHITE) {
        Some(e) => t.floats(e).map_err(|_| bad("unreadable ReferenceBlackWhite"))?,
        None => vec![0.0, 255.0, 128.0, 255.0, 128.0, 255.0],
    };
    let [yb, yw, cbb, cbw, crb, crw] = rbw.get(..6).and_then(|c| <[f64; 6]>::try_from(c).ok()).ok_or_else(|| bad("invalid ReferenceBlackWhite"))?;
    if (yw - yb).abs() < 1e-6 || (cbw - cbb).abs() < 1e-6 || (crw - crb).abs() < 1e-6 {
        return Err(bad("invalid ReferenceBlackWhite"));
    }
    // §20: luma to 0–255, chroma to ±127 about its reference black; §21: back to R'G'B'.
    let to_rgb = |y: u8, cb: u8, cr: u8| -> [u8; 3] {
        let y = (f64::from(y) - yb) * 255.0 / (yw - yb);
        let cb = (f64::from(cb) - cbb) * 127.0 / (cbw - cbb);
        let cr = (f64::from(cr) - crb) * 127.0 / (crw - crb);
        let r = cr * (2.0 - 2.0 * lr) + y;
        let b = cb * (2.0 - 2.0 * lb) + y;
        let g = (y - lb * b - lr * r) / lg;
        [r, g, b].map(|v| v.round().clamp(0.0, 255.0) as u8)
    };

    let (w, h) = (width as usize, height as usize);
    let (sh, sv, units_x) = (sh as usize, sv as usize, units_x as usize);
    let mut rgba = vec![255u8; w * h * 4];
    for (i, unit) in units.chunks_exact(sh * sv + 2).take(need / (sh * sv + 2)).enumerate() {
        let (ux, uy) = (i % units_x, i / units_x);
        let (cb, cr) = (unit[sh * sv], unit[sh * sv + 1]);
        for (k, &y) in unit[..sh * sv].iter().enumerate() {
            let (x, row) = (ux * sh + k % sh, uy * sv + k / sh);
            if x < w && row < h {
                let at = (row * w + x) * 4;
                rgba[at..at + 3].copy_from_slice(&to_rgb(y, cb, cr));
            }
        }
    }
    Ok(Raster { width: width as u32, height: height as u32, rgba, has_alpha: false })
}

/// Whether a file of `file_len` bytes can hold `need` bytes of data units: uncompressed they are
/// the file's bytes, PackBits expands at most 64 to 1 (a two-byte run of 128).
fn file_can_hold(file_len: usize, packbits: bool, need: usize) -> bool {
    need <= file_len.saturating_mul(if packbits { 64 } else { 1 })
}

/// PackBits (TIFF 6.0 §9) from `src` appended to `out`, stopping at `limit` bytes of output or at
/// a run that the data ends inside.
fn unpackbits(src: &[u8], out: &mut Vec<u8>, limit: usize) {
    let mut p = 0;
    while out.len() < limit {
        let Some(&n) = src.get(p) else { return };
        let n = n as i8;
        p += 1;
        if n >= 0 {
            let len = n as usize + 1;
            let Some(lit) = src.get(p..p + len) else { return };
            out.extend_from_slice(&lit[..len.min(limit - out.len())]);
            p += len;
        } else if n != -128 {
            let Some(&b) = src.get(p) else { return };
            let len = (1 - n as isize) as usize;
            out.extend(std::iter::repeat_n(b, len.min(limit - out.len())));
            p += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(entries: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut bytes = b"II*\0\x08\0\0\0".to_vec();
        bytes.extend((entries.len() as u16).to_le_bytes());
        for &(tag, ty, count, value) in entries {
            bytes.extend(tag.to_le_bytes());
            bytes.extend(ty.to_le_bytes());
            bytes.extend(count.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(0u32.to_le_bytes());
        bytes
    }

    #[test]
    fn metadata_budget_precedes_array_materialization_and_counts_all_used_fields() {
        for entries in [vec![(273, 4, u32::MAX, 0)], vec![(273, 4, (MAX_METADATA_VALUES / 2) as u32, 0), (532, 5, (MAX_METADATA_VALUES / 2 + 1) as u32, 0)]] {
            let error = decode("hostile.tiff", &directory(&entries)).err().unwrap();
            assert!(matches!(error, MediaError::Unsupported(ref why) if why.contains("64 MiB decoded-value budget")), "{error}");
        }
        // The inclusive budget boundary passes the budget and reaches ordinary field
        // validation; this tiny fixture has no dimensions, so it stops before any array.
        let error = decode("boundary.tiff", &directory(&[(273, 4, MAX_METADATA_VALUES as u32, 0)])).err().unwrap();
        assert!(matches!(error, MediaError::Decode(ref why) if why.contains("no ImageWidth")), "{error}");
        // An unrelated entry is not charged or traversed by the lazy adapter.
        let error = decode("unrelated.tiff", &directory(&[(65000, 4, u32::MAX, 0)])).err().unwrap();
        assert!(matches!(error, MediaError::Decode(ref why) if why.contains("no ImageWidth")), "{error}");
    }

    #[test]
    fn sniff_reads_first_value_without_changing_storage_or_truncation_rules() {
        // Three SHORTs live out of line, not in the IFD's value slot.
        let offset = 8 + 2 + 12 + 4;
        let mut bytes = directory(&[(262, 3, 3, offset)]);
        bytes.extend([6, 0, 99, 0, 99, 0]);
        assert!(sniff(&bytes));
        bytes.pop();
        assert!(!sniff(&bytes), "the original complete field must still be in bounds");
        assert!(!sniff(&directory(&[(262, 3, 0, 6)])));
    }

    #[test]
    fn a_small_file_cannot_claim_a_large_image() {
        assert!(file_can_hold(100, false, 100));
        assert!(!file_can_hold(100, false, 101));
        assert!(file_can_hold(100, true, 6400));
        assert!(!file_can_hold(100, true, 6401));
    }

    #[test]
    fn packbits_runs_literals_and_noops() {
        let mut out = Vec::new();
        // literal 2, a no-op, a run of 3, then a literal cut short by the end of the data
        unpackbits(&[1, 10, 11, 0x80, 0xFE, 7, 4, 1], &mut out, 100);
        assert_eq!(out, [10, 11, 7, 7, 7]);
        let mut capped = Vec::new();
        unpackbits(&[0xFE, 7, 0xFE, 8], &mut capped, 4);
        assert_eq!(capped, [7, 7, 7, 8]);
    }
}

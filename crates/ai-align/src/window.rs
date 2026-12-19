// SPDX-License-Identifier: GPL-3.0-or-later
//! Long audio: 30 s model windows with overlap, and the stitching of their emissions into one
//! matrix without a shift at the window borders (modellvalasztas §4). Resampling to 16 kHz mono is
//! the caller's job (`cfa4-audio-dsp`); positions here are 16 kHz samples.

use std::ops::Range;

use crate::{AlignError, FRAME_SAMPLES, Result};

pub const WINDOW_SAMPLES: usize = 30 * 16_000;
/// Overlap between neighbouring windows (5 s; a multiple of the frame stride).
pub const OVERLAP_SAMPLES: usize = 5 * 16_000;
/// Most windows accepted for one clip (about 8 hours); the input is untrusted.
pub const MAX_WINDOWS: usize = 1000;

/// Sample ranges of the windows covering `total` samples. Every start is a multiple of the frame
/// stride, so frame `k` of a window is frame `start / 320 + k` of the whole clip.
pub fn plan(total: usize) -> Result<Vec<Range<usize>>> {
    if total == 0 {
        return Err(AlignError::BadEmission("no audio".into()));
    }
    let step = WINDOW_SAMPLES - OVERLAP_SAMPLES;
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let end = (start + WINDOW_SAMPLES).min(total);
        out.push(start..end);
        if end == total {
            break;
        }
        start += step;
        if out.len() > MAX_WINDOWS {
            return Err(AlignError::TooLarge { cells: total as u64, limit: (MAX_WINDOWS * step) as u64 });
        }
    }
    Ok(out)
}

/// One window's emission: its first sample and `frames × vocab_size` log-probabilities.
pub struct WindowEmission<'a> {
    pub start_sample: usize,
    pub rows: &'a [f32],
}

/// Join window emissions: in an overlap, the earlier window keeps frames up to the middle of the
/// overlap and the later one takes over from there (each side is then far from its own border).
pub fn stitch(windows: &[WindowEmission<'_>], vocab_size: usize) -> Result<Vec<f32>> {
    if vocab_size == 0 || windows.is_empty() {
        return Err(AlignError::BadEmission("no windows".into()));
    }
    let stride = FRAME_SAMPLES as usize;
    let mut out: Vec<f32> = Vec::new();
    let mut have = 0usize; // frames already in `out`
    for (i, w) in windows.iter().enumerate() {
        if w.start_sample % stride != 0 || w.rows.len() % vocab_size != 0 {
            return Err(AlignError::BadEmission("window not aligned to the frame stride".into()));
        }
        let first = w.start_sample / stride;
        let frames = w.rows.len() / vocab_size;
        let end = first + frames;
        let next_first = windows.get(i + 1).map(|n| n.start_sample / stride);
        // Where this window stops contributing.
        let stop = match next_first {
            Some(n) if n < end => n + (end - n) / 2,
            _ => end,
        };
        if first > have {
            return Err(AlignError::BadEmission("gap between windows".into()));
        }
        let from = have.max(first);
        if stop > from {
            let a = (from - first) * vocab_size;
            let b = (stop - first) * vocab_size;
            out.extend_from_slice(w.rows.get(a..b).ok_or_else(|| AlignError::BadEmission("window rows too short".into()))?);
            have = stop;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_covers_the_audio_with_aligned_starts() {
        assert_eq!(plan(1000).unwrap(), vec![0..1000]);
        let p = plan(WINDOW_SAMPLES * 3).unwrap();
        assert!(p.windows(2).all(|w| w[1].start < w[0].end), "overlapping");
        assert!(p.iter().all(|r| r.start % 320 == 0));
        assert_eq!(p.last().unwrap().end, WINDOW_SAMPLES * 3);
        assert!(plan(0).is_err());
        assert!(plan(usize::MAX / 4).is_err());
    }

    /// A deterministic "model": the row of frame k is filled with k, whatever window it is in.
    fn rows(first: usize, frames: usize, v: usize) -> Vec<f32> {
        (0..frames).flat_map(|k| std::iter::repeat_n((first + k) as f32, v)).collect()
    }

    #[test]
    fn stitching_has_no_shift_or_duplicate() {
        let v = 3;
        let total = WINDOW_SAMPLES * 2 + 16_000;
        let plan = plan(total).unwrap();
        let data: Vec<(usize, Vec<f32>)> = plan.iter().map(|r| (r.start, rows(r.start / 320, (r.end - r.start).div_ceil(320), v))).collect();
        let ws: Vec<WindowEmission<'_>> = data.iter().map(|(s, r)| WindowEmission { start_sample: *s, rows: r }).collect();
        let all = stitch(&ws, v).unwrap();
        let frames = all.len() / v;
        assert_eq!(frames, total.div_ceil(320));
        for k in 0..frames {
            assert_eq!(all[k * v], k as f32);
        }
    }

    #[test]
    fn bad_windows_are_errors() {
        assert!(stitch(&[], 3).is_err());
        let r = vec![0.0; 6];
        assert!(stitch(&[WindowEmission { start_sample: 7, rows: &r }], 3).is_err());
        assert!(stitch(&[WindowEmission { start_sample: 3200, rows: &r }], 3).is_err(), "gap at the start");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! CTC forced alignment (Viterbi over the frame/token trellis).
//!
//! Own code: the emission matrix is `frames × vocab_size` log-probabilities (row-major, as the
//! model's log-softmax gives them). The best path that emits every token once, in order, and the
//! blank elsewhere, gives each token its frame span and a confidence.

use crate::normalize::Normalized;
use crate::vocab::Vocab;
use crate::{AlignError, Result};

/// Largest trellis (frames × (tokens + 1)); one bit per cell is kept for the backtrace.
pub const MAX_CELLS: u64 = 2_000_000_000;

/// The frame on which one token was emitted (`start..end`, end exclusive) and the model's
/// probability for it (0..=1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TokenSpan {
    pub start: usize,
    pub end: usize,
    pub score: f32,
}

/// Check the matrix shape and that every value is a usable log-probability.
pub fn validate(emission: &[f32], vocab_size: usize) -> Result<usize> {
    if vocab_size == 0 || emission.is_empty() || !emission.len().is_multiple_of(vocab_size) {
        return Err(AlignError::BadEmission(format!("{} values do not form rows of {vocab_size}", emission.len())));
    }
    if emission.iter().any(|v| v.is_nan() || *v == f32::INFINITY) {
        return Err(AlignError::BadEmission("NaN or +inf log-probability".into()));
    }
    Ok(emission.len() / vocab_size)
}

/// Align `tokens` (ids, no delimiter) to the emission. One span per token, in order.
pub fn align(emission: &[f32], vocab_size: usize, blank: u32, tokens: &[u32]) -> Result<Vec<TokenSpan>> {
    let frames = validate(emission, vocab_size)?;
    if tokens.is_empty() {
        return Err(AlignError::EmptyText);
    }
    if blank as usize >= vocab_size || tokens.iter().any(|t| *t as usize >= vocab_size) {
        return Err(AlignError::BadEmission("token id outside the vocabulary".into()));
    }
    if tokens.len() > frames {
        return Err(AlignError::TooShort { tokens: tokens.len(), frames });
    }
    let states = tokens.len() + 1;
    let cells = (frames as u64).saturating_mul(states as u64);
    if cells > MAX_CELLS {
        return Err(AlignError::TooLarge { cells, limit: MAX_CELLS });
    }
    let lp = |t: usize, id: u32| emission.get(t * vocab_size + id as usize).copied().unwrap_or(f32::NEG_INFINITY);

    // came_from_emit[t * states + j]: state j at the end of frame t was reached by emitting token j-1.
    let mut came_from_emit = vec![0u64; (cells as usize).div_ceil(64)];
    let mut prev = vec![f32::NEG_INFINITY; states];
    let mut cur = vec![f32::NEG_INFINITY; states];
    prev[0] = 0.0;
    for t in 0..frames {
        let b = lp(t, blank);
        for j in 0..states {
            let stay = prev[j] + b;
            let emit = if j > 0 { prev[j - 1] + lp(t, tokens[j - 1]) } else { f32::NEG_INFINITY };
            if emit > stay {
                cur[j] = emit;
                if let Some(w) = came_from_emit.get_mut((t * states + j) / 64) {
                    *w |= 1 << ((t * states + j) % 64);
                }
            } else {
                cur[j] = stay;
            }
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    if prev[states - 1] == f32::NEG_INFINITY {
        return Err(AlignError::BadEmission("no path through the trellis (all-impossible frames)".into()));
    }

    // Backtrace from (frames, all tokens consumed).
    let mut spans = vec![TokenSpan { start: 0, end: 0, score: 0.0 }; tokens.len()];
    let mut j = states - 1;
    for t in (0..frames).rev() {
        if j > 0 && came_from_emit.get((t * states + j) / 64).is_some_and(|w| w >> ((t * states + j) % 64) & 1 == 1) {
            let k = j - 1;
            // CTC emits each token on exactly one frame (the model's spikes); blanks fill the rest.
            spans[k] = TokenSpan { start: t, end: t + 1, score: lp(t, tokens[k]).exp() };
            j -= 1;
        }
    }
    Ok(spans)
}

/// A word with its tokens' frame span.
#[derive(Debug, Clone, PartialEq)]
pub struct WordFrames {
    /// Index into [`Normalized::source_words`].
    pub source: usize,
    pub start: usize,
    pub end: usize,
    /// Mean token probability, 0..=1.
    pub score: f32,
}

/// Align a normalised text: the units are joined with the word delimiter between them.
pub fn align_words(emission: &[f32], vocab: &Vocab, text: &Normalized) -> Result<Vec<WordFrames>> {
    let mut tokens: Vec<u32> = Vec::new();
    let mut ranges = Vec::with_capacity(text.units.len());
    for (i, u) in text.units.iter().enumerate() {
        if i > 0 {
            tokens.push(vocab.delimiter);
        }
        ranges.push((tokens.len(), tokens.len() + u.tokens.len()));
        tokens.extend_from_slice(&u.tokens);
    }
    let spans = align(emission, vocab.size, vocab.blank, &tokens)?;
    let mut out = Vec::with_capacity(text.units.len());
    for (u, (a, b)) in text.units.iter().zip(ranges) {
        let (Some(first), Some(last)) = (spans.get(a), b.checked_sub(1).and_then(|i| spans.get(i))) else { continue };
        let slice = spans.get(a..b).unwrap_or(&[]);
        let score = if slice.is_empty() { 0.0 } else { slice.iter().map(|s| s.score).sum::<f32>() / slice.len() as f32 };
        out.push(WordFrames { source: u.source, start: first.start, end: last.end, score });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize::normalize;

    /// An emission with `p` on the intended symbol and the rest spread out.
    fn emission(vocab: usize, frames: &[u32], p: f32) -> Vec<f32> {
        let rest = ((1.0 - p) / (vocab as f32 - 1.0)).ln();
        frames.iter().flat_map(|&f| (0..vocab as u32).map(move |i| if i == f { p.ln() } else { rest })).collect()
    }

    #[test]
    fn aligns_a_synthetic_utterance() {
        let v = Vocab::wav2vec2_960h();
        let n = normalize("hi you", &v).unwrap();
        let h = v.token('H').unwrap();
        let i = v.token('I').unwrap();
        let y = v.token('Y').unwrap();
        let o = v.token('O').unwrap();
        let u = v.token('U').unwrap();
        // blank blank H H blank I | blank Y O blank U blank
        let b = v.blank;
        let d = v.delimiter;
        let frames = [b, b, h, b, b, i, d, b, y, o, b, u, b];
        let w = align_words(&emission(32, &frames, 0.9), &v, &n).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].start, w[0].end), (2, 6));
        assert_eq!((w[1].start, w[1].end), (8, 12));
        assert!(w[0].score > 0.8);
    }

    #[test]
    fn repeated_letters_need_their_own_frames() {
        let v = Vocab::wav2vec2_960h();
        let n = normalize("ll", &v).unwrap();
        let l = v.token('L').unwrap();
        let w = align_words(&emission(32, &[l, v.blank, l], 0.9), &v, &n).unwrap();
        assert_eq!((w[0].start, w[0].end), (0, 3));
        assert!(matches!(align(&emission(32, &[l], 0.9), 32, 0, &[l, l]), Err(AlignError::TooShort { .. })));
    }

    #[test]
    fn hostile_input_is_an_error_not_a_panic() {
        assert!(align(&[], 32, 0, &[5]).is_err());
        assert!(align(&[0.0; 33], 32, 0, &[5]).is_err());
        assert!(align(&[f32::NAN; 64], 32, 0, &[5]).is_err());
        assert!(align(&vec![-1.0; 64], 32, 0, &[99]).is_err());
        assert!(align(&vec![-1.0; 64], 32, 40, &[5]).is_err());
        assert!(align(&vec![f32::NEG_INFINITY; 64], 32, 0, &[5]).is_err());
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The accuracy figures of the measurement plan (modellvalasztas §4) against hand-marked clips.

use cfa4_time::Tick;

/// A start/end pair (word or subtitle line).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: Tick,
    pub end: Tick,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Share of word starts and ends within 50 ms of the reference (0..=1).
    pub word_within_50ms: f64,
    /// Share of line starts and ends within 100 ms of the reference.
    pub line_within_100ms: f64,
    pub mean_line_iou: f64,
    /// Lines that overlap the previous one or have no length.
    pub bad_lines: usize,
}

impl Report {
    /// The provisional thresholds for leaving F3 (the owner finalises them after the first measurement).
    pub fn passes(&self) -> bool {
        self.word_within_50ms >= 0.80 && self.line_within_100ms >= 0.90 && self.mean_line_iou >= 0.85 && self.bad_lines == 0
    }
}

fn within(a: Tick, b: Tick, limit_ms: i64) -> bool {
    (a.0 as i128 - b.0 as i128).abs() <= limit_ms as i128 * (cfa4_time::TICKS_PER_SECOND as i128 / 1000)
}

fn iou(a: Span, b: Span) -> f64 {
    let inter = (a.end.0.min(b.end.0) as i128 - a.start.0.max(b.start.0) as i128).max(0) as f64;
    let union = (a.end.0.max(b.end.0) as i128 - a.start.0.min(b.start.0) as i128).max(0) as f64;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// `None` when the prediction and the reference do not have the same number of words/lines.
pub fn evaluate(pred_words: &[Span], ref_words: &[Span], pred_lines: &[Span], ref_lines: &[Span]) -> Option<Report> {
    if pred_words.len() != ref_words.len() || pred_lines.len() != ref_lines.len() || ref_words.is_empty() || ref_lines.is_empty() {
        return None;
    }
    let hits = |p: &[Span], r: &[Span], limit: i64| {
        let ok = p.iter().zip(r).map(|(a, b)| usize::from(within(a.start, b.start, limit)) + usize::from(within(a.end, b.end, limit))).sum::<usize>();
        ok as f64 / (2 * r.len()) as f64
    };
    let mut bad = 0;
    let mut prev_end: Option<Tick> = None;
    for l in pred_lines {
        if l.end <= l.start || prev_end.is_some_and(|e| l.start < e) {
            bad += 1;
        }
        prev_end = Some(l.end);
    }
    let mean_line_iou = pred_lines.iter().zip(ref_lines).map(|(a, b)| iou(*a, *b)).sum::<f64>() / ref_lines.len() as f64;
    Some(Report { word_within_50ms: hits(pred_words, ref_words, 50), line_within_100ms: hits(pred_lines, ref_lines, 100), mean_line_iou, bad_lines: bad })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(a: i64, b: i64) -> Span {
        Span { start: Tick::from_units(a, 1000), end: Tick::from_units(b, 1000) }
    }

    #[test]
    fn exact_match_passes_and_drift_fails() {
        let r = [sp(0, 400), sp(500, 900)];
        let l = [sp(0, 900)];
        assert!(evaluate(&r, &r, &l, &l).unwrap().passes());
        let drift = [sp(200, 600), sp(700, 1100)];
        let rep = evaluate(&drift, &r, &[sp(200, 1100)], &l).unwrap();
        assert!(!rep.passes());
        assert!(rep.word_within_50ms < 0.01);
    }

    #[test]
    fn overlap_and_size_mismatch() {
        let w = [sp(0, 100)];
        let lines = [sp(0, 500), sp(400, 900)];
        assert_eq!(evaluate(&w, &w, &lines, &lines).unwrap().bad_lines, 1);
        assert!(evaluate(&w, &[], &lines, &lines).is_none());
    }
}

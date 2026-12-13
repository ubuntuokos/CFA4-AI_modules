// SPDX-License-Identifier: GPL-3.0-or-later
//! The Proposal: timed words and subtitle lines, with low-confidence marks, no overlap and no
//! zero-length line. Times are source times until [`Proposal::to_project`] maps them.

use std::ops::Range;

use cfa4_captions::{Cue, Document};
use cfa4_time::Tick;

use crate::ctc::WordFrames;
use crate::normalize::Normalized;
use crate::timemap::ClipMapping;
use crate::{AlignError, Result, frame_to_tick};

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// Words with a mean token probability below this are marked uncertain.
    pub low_score: f32,
    /// Split plain-text lines longer than this (characters); `None` keeps the lines as given (SRT cues).
    pub max_line_chars: Option<usize>,
    /// Shortest line the Proposal may contain.
    pub min_line: Tick,
}

impl Default for Options {
    fn default() -> Self {
        Options { low_score: 0.35, max_line_chars: Some(42), min_line: frame_to_tick(1) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimedWord {
    pub text: String,
    pub start: Tick,
    pub end: Tick,
    pub score: f32,
    /// Low score, or no model token (dropped character, a dash): the time is a guess.
    pub low_confidence: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub words: Range<usize>,
    pub text: String,
    pub start: Tick,
    pub end: Tick,
    pub low_confidence: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub words: Vec<TimedWord>,
    pub lines: Vec<Line>,
    pub dropped_chars: usize,
}

/// Source-word index at which each non-empty line of `text` starts (same split as `normalize`).
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut n = 0;
    for l in text.lines() {
        let c = l.split_whitespace().count();
        if c > 0 {
            starts.push(n);
            n += c;
        }
    }
    starts
}

/// Plain script text from an SRT file: one line per cue, tags removed. Cue times are ignored.
pub fn script_from_srt(srt: &str) -> Result<String> {
    let doc = cfa4_captions::srt::parse(srt).map_err(|_| AlignError::EmptyText)?;
    let mut out = String::new();
    for c in &doc.cues {
        let mut clean = String::new();
        let mut depth = 0u32;
        for ch in c.text.chars() {
            match ch {
                '<' | '{' => depth += 1,
                '>' | '}' => depth = depth.saturating_sub(1),
                _ if depth == 0 => clean.push(ch),
                _ => {}
            }
        }
        let one = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        if !one.is_empty() {
            out.push_str(&one);
            out.push('\n');
        }
    }
    if out.is_empty() { Err(AlignError::EmptyText) } else { Ok(out) }
}

/// Build the Proposal. `origin` is the source time of frame 0 (the clip's `source_in`).
pub fn build(norm: &Normalized, frames: &[WordFrames], starts: &[usize], origin: Tick, opts: &Options) -> Proposal {
    // One timed word per source word, from its units' frames.
    let n = norm.source_words.len();
    let mut span: Vec<Option<(usize, usize, f32, usize)>> = vec![None; n];
    for f in frames {
        let Some(slot) = span.get_mut(f.source) else { continue };
        *slot = Some(match *slot {
            None => (f.start, f.end, f.score, 1),
            Some((s, e, sc, k)) => (s.min(f.start), e.max(f.end), sc + f.score, k + 1),
        });
    }
    let mut words: Vec<TimedWord> = Vec::with_capacity(n);
    let mut last_end = origin;
    for (i, w) in norm.source_words.iter().enumerate() {
        let tw = match span.get(i).copied().flatten() {
            Some((s, e, sc, k)) => {
                let score = sc / k as f32;
                TimedWord { text: w.clone(), start: origin + frame_to_tick(s), end: origin + frame_to_tick(e), score, low_confidence: score < opts.low_score }
            }
            // No token of its own: a zero-length guess right after the previous word.
            None => TimedWord { text: w.clone(), start: last_end, end: last_end, score: 0.0, low_confidence: true },
        };
        last_end = tw.end;
        words.push(tw);
    }
    // Line boundaries.
    let mut bounds: Vec<usize> = starts.iter().copied().filter(|s| *s < n).collect();
    if bounds.first() != Some(&0) {
        bounds.insert(0, 0);
    }
    bounds.sort_unstable();
    bounds.dedup();
    bounds.push(n);
    let mut lines: Vec<Line> = Vec::new();
    for pair in bounds.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mut from = a;
        let mut len = 0usize;
        for i in a..b {
            let w = words.get(i).map(|w| w.text.chars().count()).unwrap_or(0);
            if let Some(max) = opts.max_line_chars
                && i > from
                && len + 1 + w > max
            {
                lines.push(make_line(&words, from..i));
                from = i;
                len = 0;
            }
            len += if len == 0 { w } else { w + 1 };
        }
        if from < b {
            lines.push(make_line(&words, from..b));
        }
    }
    tidy(&mut lines, opts.min_line);
    Proposal { words, lines, dropped_chars: norm.dropped_chars }
}

fn make_line(words: &[TimedWord], r: Range<usize>) -> Line {
    let ws = words.get(r.clone()).unwrap_or(&[]);
    let (start, end) = match (ws.first(), ws.last()) {
        (Some(a), Some(b)) => (a.start, b.end),
        _ => (Tick::ZERO, Tick::ZERO),
    };
    Line { text: ws.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), start, end, low_confidence: ws.iter().any(|w| w.low_confidence), words: r }
}

/// No overlap with the previous line and at least `min_line` long.
fn tidy(lines: &mut [Line], min_line: Tick) {
    let mut prev_end: Option<Tick> = None;
    for l in lines.iter_mut() {
        if let Some(e) = prev_end
            && l.start < e
        {
            l.start = e;
        }
        if l.end < l.start + min_line {
            l.end = l.start + min_line;
        }
        prev_end = Some(l.end);
    }
}

impl Proposal {
    /// Map to project time. Words outside the clip's source range are dropped (cut away); a line
    /// keeps the words that remain and disappears when none does.
    pub fn to_project(&self, map: &ClipMapping, opts: &Options) -> Proposal {
        let mut words = Vec::new();
        let mut index = vec![None; self.words.len()];
        for (i, w) in self.words.iter().enumerate() {
            if w.start >= map.source_out {
                continue;
            }
            let end = w.end.min(map.source_out);
            if let (Some(s), Some(e)) = (map.to_project(w.start), map.to_project(end)) {
                index[i] = Some(words.len());
                words.push(TimedWord { start: s, end: e, ..w.clone() });
            }
        }
        let mut lines = Vec::new();
        for l in &self.lines {
            let kept: Vec<usize> = l.words.clone().filter_map(|i| index.get(i).copied().flatten()).collect();
            if let (Some(a), Some(b)) = (kept.first(), kept.last()) {
                lines.push(make_line(&words, *a..*b + 1));
            }
        }
        tidy(&mut lines, opts.min_line);
        Proposal { words, lines, dropped_chars: self.dropped_chars }
    }

    /// The subtitle track as a caption document (times as in the Proposal).
    pub fn to_document(&self) -> Document {
        Document {
            cues: self.lines.iter().map(|l| Cue { start: l.start, end: l.end, text: l.text.clone(), ..Cue::default() }).collect(),
            ..Document::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctc::align_words;
    use crate::normalize::normalize;
    use crate::vocab::Vocab;

    fn proposal(text: &str, frames_per_char: usize) -> (Proposal, Vocab) {
        let v = Vocab::wav2vec2_960h();
        let n = normalize(text, &v).unwrap();
        // Build an emission that spells the units out, spaced `frames_per_char` apart.
        let mut seq = Vec::new();
        for (i, u) in n.units.iter().enumerate() {
            if i > 0 {
                seq.push(v.delimiter);
                seq.extend(std::iter::repeat_n(v.blank, frames_per_char - 1));
            }
            for t in &u.tokens {
                seq.push(*t);
                seq.extend(std::iter::repeat_n(v.blank, frames_per_char - 1));
            }
        }
        let em: Vec<f32> = seq.iter().flat_map(|&f| (0..32u32).map(move |i| if i == f { 0.95f32.ln() } else { (0.05f32 / 31.0).ln() })).collect();
        let w = align_words(&em, &v, &n).unwrap();
        (build(&n, &w, &line_starts(text), Tick::ZERO, &Options::default()), v)
    }

    #[test]
    fn lines_follow_the_script_and_never_overlap() {
        let (p, _) = proposal("Hello there\nGeneral Kenobi, you are 1 bold one", 3);
        assert_eq!(p.words.len(), 9);
        assert_eq!(p.lines.len(), 2);
        assert_eq!(p.lines[0].text, "Hello there");
        for pair in p.lines.windows(2) {
            assert!(pair[0].end <= pair[1].start);
        }
        assert!(p.lines.iter().all(|l| l.end > l.start && !l.low_confidence));
        let doc = p.to_document();
        assert_eq!(doc.cues.len(), 2);
    }

    #[test]
    fn long_lines_split_and_dashes_are_flagged() {
        let (p, _) = proposal("one two three four five six seven eight nine ten eleven twelve — end", 2);
        assert!(p.lines.len() >= 2);
        assert!(p.lines.iter().all(|l| l.text.chars().count() <= 42));
        let dash = p.words.iter().find(|w| w.text == "—").unwrap();
        assert!(dash.low_confidence && dash.start == dash.end);
    }

    #[test]
    fn mapping_drops_cut_words() {
        let (p, _) = proposal("alpha beta gamma delta", 4);
        let mid = p.words[2].start;
        let map = ClipMapping::new(Tick::from_units(100, 1), Tick::ZERO, mid, 1.0, false, false).unwrap();
        let q = p.to_project(&map, &Options::default());
        assert_eq!(q.words.len(), 2, "gamma and delta are past source_out");
        assert!(q.words[0].start >= Tick::from_units(100, 1));
    }

    #[test]
    fn srt_script() {
        let s = script_from_srt("1\n00:00:01,000 --> 00:00:02,000\n<i>Hello</i>\nthere\n\n2\n00:00:03,000 --> 00:00:04,000\nBye\n").unwrap();
        assert_eq!(s, "Hello there\nBye\n");
        assert!(script_from_srt("").is_err());
    }
}

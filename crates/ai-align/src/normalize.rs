// SPDX-License-Identifier: GPL-3.0-or-later
//! Text to model tokens: the wav2vec2 vocabulary is capital letters and the apostrophe, so
//! numbers are spelled out and punctuation is dropped. Every source word keeps its place, so the
//! timing can be mapped back onto the original text.

use crate::vocab::Vocab;
use crate::{AlignError, Result};

/// Longest accepted text (bytes); the input is untrusted.
pub const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;

/// One spoken word: the tokens of its letters (no delimiter) and the source word it came from.
/// A source word can give several units (`"3.5"`, `"well-known"`) or none (`"—"`).
#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub source: usize,
    pub tokens: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Normalized {
    /// The text split at whitespace, as written.
    pub source_words: Vec<String>,
    pub units: Vec<Unit>,
    /// Characters the model cannot represent (dropped); the Proposal marks these places.
    pub dropped_chars: usize,
}

pub fn normalize(text: &str, vocab: &Vocab) -> Result<Normalized> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(AlignError::TooLarge { cells: text.len() as u64, limit: MAX_TEXT_BYTES as u64 });
    }
    let source_words: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
    let mut units = Vec::new();
    let mut dropped = 0usize;
    for (i, w) in source_words.iter().enumerate() {
        for spoken in speak(w) {
            let mut tokens = Vec::with_capacity(spoken.len());
            for c in spoken.chars() {
                match vocab.token(c) {
                    Some(t) => tokens.push(t),
                    None => dropped += 1,
                }
            }
            if !tokens.is_empty() {
                units.push(Unit { source: i, tokens });
            }
        }
    }
    if units.is_empty() {
        return Err(AlignError::EmptyText);
    }
    Ok(Normalized { source_words, units, dropped_chars: dropped })
}

/// A source word as capital spoken words (letters, apostrophe only).
fn speak(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        let t = cur.trim_matches('\'');
        if !t.is_empty() {
            out.push(t.to_owned());
        }
        cur.clear();
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            flush(&mut cur, &mut out);
            let mut j = i;
            let mut int = String::new();
            while j < chars.len() && (chars[j].is_ascii_digit() || (chars[j] == ',' && j + 1 < chars.len() && chars[j + 1].is_ascii_digit() && !int.is_empty()))
            {
                if chars[j] != ',' {
                    int.push(chars[j]);
                }
                j += 1;
            }
            let mut frac = String::new();
            if j + 1 < chars.len() && chars[j] == '.' && chars[j + 1].is_ascii_digit() {
                j += 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    frac.push(chars[j]);
                    j += 1;
                }
            }
            let suffix: String = chars[j..].iter().take(2).collect::<String>().to_ascii_lowercase();
            let ordinal = frac.is_empty() && matches!(suffix.as_str(), "st" | "nd" | "rd" | "th") && !chars.get(j + 2).is_some_and(|c| c.is_alphabetic());
            if ordinal {
                j += 2;
            }
            let words = match int.parse::<u64>() {
                Ok(n) if n < 1_000_000_000_000_000 => {
                    let mut w = if ordinal { ordinal_words(n) } else { cardinal(n) };
                    if !frac.is_empty() {
                        w.push("POINT".into());
                        w.extend(frac.chars().map(|d| digit_word(d.to_digit(10).unwrap_or(0))));
                    }
                    w
                }
                // Too long to read as one number: digit by digit.
                _ => int.chars().map(|d| digit_word(d.to_digit(10).unwrap_or(0))).collect(),
            };
            out.extend(words);
            i = j;
            continue;
        }
        match c {
            '’' | '‘' | '\'' => cur.push('\''),
            '&' => {
                flush(&mut cur, &mut out);
                out.push("AND".into());
            }
            '%' => {
                flush(&mut cur, &mut out);
                out.push("PERCENT".into());
            }
            c if c.is_alphabetic() => cur.extend(c.to_uppercase()),
            // Hyphens, dashes, slashes and all other punctuation separate or vanish.
            _ => flush(&mut cur, &mut out),
        }
        i += 1;
    }
    flush(&mut cur, &mut out);
    out
}

const ONES: [&str; 20] = [
    "ZERO",
    "ONE",
    "TWO",
    "THREE",
    "FOUR",
    "FIVE",
    "SIX",
    "SEVEN",
    "EIGHT",
    "NINE",
    "TEN",
    "ELEVEN",
    "TWELVE",
    "THIRTEEN",
    "FOURTEEN",
    "FIFTEEN",
    "SIXTEEN",
    "SEVENTEEN",
    "EIGHTEEN",
    "NINETEEN",
];
const TENS: [&str; 10] = ["", "", "TWENTY", "THIRTY", "FORTY", "FIFTY", "SIXTY", "SEVENTY", "EIGHTY", "NINETY"];
const SCALES: [(u64, &str); 5] = [(1_000_000_000_000, "TRILLION"), (1_000_000_000, "BILLION"), (1_000_000, "MILLION"), (1_000, "THOUSAND"), (100, "HUNDRED")];

fn digit_word(d: u32) -> String {
    ONES.get(d as usize).copied().unwrap_or("ZERO").to_owned()
}

/// English cardinal, `n < 10^15`.
pub fn cardinal(n: u64) -> Vec<String> {
    if n < 20 {
        return vec![digit_word(n as u32)];
    }
    if n < 100 {
        let mut v = vec![TENS[(n / 10) as usize].to_owned()];
        if !n.is_multiple_of(10) {
            v.push(digit_word((n % 10) as u32));
        }
        return v;
    }
    for (scale, name) in SCALES {
        if n >= scale {
            let mut v = cardinal(n / scale);
            v.push(name.to_owned());
            if !n.is_multiple_of(scale) {
                v.extend(cardinal(n % scale));
            }
            return v;
        }
    }
    vec![digit_word(0)]
}

/// English ordinal: the last word of the cardinal turns into its ordinal form.
pub fn ordinal_words(n: u64) -> Vec<String> {
    let mut v = cardinal(n);
    if let Some(last) = v.pop() {
        let o = match last.as_str() {
            "ONE" => "FIRST".into(),
            "TWO" => "SECOND".into(),
            "THREE" => "THIRD".into(),
            "FIVE" => "FIFTH".into(),
            "EIGHT" => "EIGHTH".into(),
            "NINE" => "NINTH".into(),
            "TWELVE" => "TWELFTH".into(),
            l if l.ends_with('Y') => format!("{}IETH", &l[..l.len() - 1]),
            l => format!("{l}TH"),
        };
        v.push(o);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spoken(s: &str) -> Vec<String> {
        speak(s)
    }

    #[test]
    fn numbers_are_spelled() {
        assert_eq!(spoken("42"), ["FORTY", "TWO"]);
        assert_eq!(spoken("1,234"), ["ONE", "THOUSAND", "TWO", "HUNDRED", "THIRTY", "FOUR"]);
        assert_eq!(spoken("3.5"), ["THREE", "POINT", "FIVE"]);
        assert_eq!(spoken("21st"), ["TWENTY", "FIRST"]);
        assert_eq!(spoken("90th"), ["NINETIETH"]);
        assert_eq!(spoken("100"), ["ONE", "HUNDRED"]);
        assert_eq!(spoken("50%"), ["FIFTY", "PERCENT"]);
    }

    #[test]
    fn punctuation_and_apostrophes() {
        assert_eq!(spoken("\"Don’t,\""), ["DON'T"]);
        assert_eq!(spoken("well-known"), ["WELL", "KNOWN"]);
        assert_eq!(spoken("'quoted'"), ["QUOTED"]);
        assert!(spoken("—").is_empty());
        assert_eq!(spoken("Tom&Jerry"), ["TOM", "AND", "JERRY"]);
    }

    #[test]
    fn huge_numbers_do_not_panic() {
        assert!(!spoken(&"9".repeat(60)).is_empty());
        assert_eq!(spoken("18446744073709551616").len(), 20);
    }

    #[test]
    fn normalize_keeps_source_mapping() {
        let v = Vocab::wav2vec2_960h();
        let n = normalize("Hi — 3 cats, é!", &v).unwrap();
        assert_eq!(n.source_words.len(), 5);
        assert_eq!(n.units.iter().map(|u| u.source).collect::<Vec<_>>(), [0, 2, 3]);
        assert_eq!(n.dropped_chars, 1, "é is not in the vocabulary");
        assert!(matches!(normalize(" — ... ", &v), Err(AlignError::EmptyText)));
    }
}

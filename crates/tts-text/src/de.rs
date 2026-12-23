//! German text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::De`](crate::Lang::De), written from German
//! orthography (compound number words, the usual date, time and ordinal forms), not from
//! another project's code. Structure and limits follow `hu.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `eintausendzweihundertvierunddreißig`, millions
//! and above as separate words: `zwei Millionen dreihunderttausend`), negatives (`minus`), the
//! decimal comma (`3,5` → `drei Komma fünf`), digit groups separated by a dot, a space or a
//! no-break space (`12.345`), percent, `€`/`$`, clock times (`14:30` → `vierzehn Uhr dreißig`),
//! years 1100–1999 as hundreds (`1999` after a month or `im` → `neunzehnhundertneunundneunzig`),
//! ordinals (`5.` before a month or after `am`/`der`/…, with the `-n` form after a preposition),
//! a few common abbreviations, symbols and the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1), suffixed numbers (`5-jährig`),
//! `z. B.`-style abbreviations with inner spaces, and measurement units.
//! Hostile input never panics: every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["null", "eins", "zwei", "drei", "vier", "fünf", "sechs", "sieben", "acht", "neun"];
const TEENS: [&str; 10] = ["zehn", "elf", "zwölf", "dreizehn", "vierzehn", "fünfzehn", "sechzehn", "siebzehn", "achtzehn", "neunzehn"];
const TENS: [&str; 10] = ["", "", "zwanzig", "dreißig", "vierzig", "fünfzig", "sechzig", "siebzig", "achtzig", "neunzig"];
const ORD_SMALL: [&str; 20] = [
    "nullte",
    "erste",
    "zweite",
    "dritte",
    "vierte",
    "fünfte",
    "sechste",
    "siebte",
    "achte",
    "neunte",
    "zehnte",
    "elfte",
    "zwölfte",
    "dreizehnte",
    "vierzehnte",
    "fünfzehnte",
    "sechzehnte",
    "siebzehnte",
    "achtzehnte",
    "neunzehnte",
];
const MONTHS: [&str; 12] = ["januar", "februar", "märz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "dezember"];
/// Words after which an ordinal stands in the dative (`am fünften`), and which also make `5.` an ordinal.
const DATIVE_BEFORE: [&str; 8] = ["am", "vom", "zum", "im", "dem", "den", "bis", "ab"];
const NOMINATIVE_BEFORE: [&str; 6] = ["der", "die", "das", "den", "dem", "des"];
const YEAR_BEFORE: [&str; 9] = ["im", "jahr", "seit", "ab", "vor", "nach", "bis", "in", "von"];
const ABBREVIATIONS: [(&str, &str); 7] = [
    ("bzw", "beziehungsweise"),
    ("usw", "und so weiter"),
    ("ca", "circa"),
    ("dr", "Doktor"),
    ("nr", "Nummer"),
    ("ggf", "gegebenenfalls"),
    ("evtl", "eventuell"),
];

/// Normalizes a German script into [`Token`]s.
pub(crate) fn normalize(text: &str) -> Result<Vec<Token>, NormalizeError> {
    if text.len() > MAX_INPUT {
        return Err(NormalizeError::TooLong);
    }
    let mut out: Vec<Token> = Vec::new();
    let mut pos = 0usize;
    while pos < text.len() {
        if !text.is_char_boundary(pos) {
            pos += 1;
            continue;
        }
        let rest = text.get(pos..).unwrap_or("");
        let Some(c) = rest.chars().next() else { break };
        match c {
            _ if c.is_whitespace() => pos += c.len_utf8(),
            '[' => match parse_pause(rest) {
                Some((millis, used)) => {
                    pos += used;
                    out.push(Token::Pause { millis });
                }
                None => {
                    pos += c.len_utf8();
                    out.push(Token::Punct(c));
                }
            },
            '-' if next_is_digit(rest, 1) && !prev_is_alnum(text, pos) => {
                if let Some((words, used)) = parse_number(rest.get(1..).unwrap_or(""), prev_word(&out)) {
                    pos += 1 + used;
                    out.push(Token::Word("minus".into()));
                    out.extend(words.into_iter().map(Token::Word));
                } else {
                    pos += 1;
                    out.push(Token::Punct(c));
                }
            }
            '$' | '€' if next_is_digit(rest, c.len_utf8()) => {
                let skip = c.len_utf8();
                match parse_number(rest.get(skip..).unwrap_or(""), None) {
                    Some((words, used)) => {
                        pos += skip + used;
                        out.extend(words.into_iter().map(Token::Word));
                        out.push(Token::Word(currency_word(c).into()));
                    }
                    None => {
                        pos += skip;
                        out.push(Token::Punct(c));
                    }
                }
            }
            _ if c.is_ascii_digit() => match parse_number(rest, prev_word(&out)) {
                Some((words, used)) => {
                    pos += used;
                    out.extend(words.into_iter().map(Token::Word));
                }
                None => {
                    pos += c.len_utf8();
                    out.push(Token::Punct(c));
                }
            },
            '.' | '!' | '?' => {
                let mut question = false;
                let mut bang = false;
                while let Some(t) = text.get(pos..).and_then(|r| r.chars().next()) {
                    match t {
                        '?' => question = true,
                        '!' => bang = true,
                        '.' => {}
                        _ => break,
                    }
                    pos += 1;
                }
                let terminator = if question {
                    Token::SentenceEndWith('?')
                } else if bang {
                    Token::SentenceEndWith('!')
                } else {
                    Token::SentenceEnd
                };
                if !matches!(out.last(), Some(Token::SentenceEnd | Token::SentenceEndWith(_))) {
                    out.push(terminator);
                }
            }
            _ if c.is_alphabetic() => {
                let (word, used) = read_word(rest);
                pos += used;
                let lower = word.to_lowercase();
                let abbreviation = ABBREVIATIONS.iter().find(|(short, _)| *short == lower);
                match abbreviation {
                    Some((_, long)) if text.get(pos..).is_some_and(|r| r.starts_with('.')) => {
                        pos += 1;
                        for w in long.split(' ') {
                            out.push(Token::Word(w.into()));
                        }
                    }
                    _ => out.push(Token::Word(word)),
                }
            }
            '%' => {
                pos += 1;
                out.push(Token::Word("Prozent".into()));
            }
            '&' | '+' | '@' | '#' | '/' | '=' => {
                pos += c.len_utf8();
                out.push(Token::Word(symbol_word(c).into()));
            }
            _ => {
                pos += c.len_utf8();
                out.push(Token::Punct(c));
            }
        }
    }
    Ok(out)
}

fn next_is_digit(s: &str, offset: usize) -> bool {
    s.get(offset..).and_then(|r| r.chars().next()).is_some_and(|c| c.is_ascii_digit())
}

fn prev_is_alnum(text: &str, pos: usize) -> bool {
    text.get(..pos).and_then(|b| b.chars().next_back()).is_some_and(char::is_alphanumeric)
}

/// The word token that directly precedes the cursor, if the last token is a word.
fn prev_word(out: &[Token]) -> Option<String> {
    match out.last() {
        Some(Token::Word(w)) => Some(w.to_lowercase()),
        _ => None,
    }
}

fn is_month(word: &str) -> bool {
    MONTHS.contains(&word)
}

/// A word of letters (and inner apostrophes) and the bytes it used.
fn read_word(rest: &str) -> (String, usize) {
    let mut word = String::new();
    let mut used = 0usize;
    let mut chars = rest.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        let inner_apostrophe = matches!(ch, '\'' | '’') && !word.is_empty() && chars.peek().is_some_and(|(_, n)| n.is_alphabetic());
        if ch.is_alphabetic() || inner_apostrophe {
            word.push(ch);
            used = i + ch.len_utf8();
        } else {
            break;
        }
    }
    (word, used)
}

fn symbol_word(c: char) -> &'static str {
    match c {
        '&' => "und",
        '+' => "plus",
        '@' => "at",
        '#' => "Raute",
        '/' => "Schrägstrich",
        '=' => "gleich",
        _ => "",
    }
}

fn currency_word(c: char) -> &'static str {
    match c {
        '$' => "Dollar",
        _ => "Euro",
    }
}

// ---------------------------------------------------------------------- numbers

/// A number at the start of `rest` (digits first), as spoken words and the bytes it used.
/// `prev` is the lower-cased word before it, which tells an ordinal or a year from a cardinal.
fn parse_number(rest: &str, prev: Option<String>) -> Option<(Vec<String>, usize)> {
    if let Some(r) = parse_time(rest) {
        return Some(r);
    }
    let (digits, int_end) = read_digit_groups(rest)?;
    let readable = digits.len() <= MAX_CARDINAL_DIGITS && !(digits.len() > 1 && digits.starts_with('0'));
    let after = rest.get(int_end..).unwrap_or("");
    // decimal comma: `3,5` → drei Komma fünf (the fraction digit by digit)
    if let Some(frac_part) = after.strip_prefix(',')
        && frac_part.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        let frac_len = frac_part.bytes().take_while(u8::is_ascii_digit).count();
        let frac = frac_part.get(..frac_len)?;
        let mut words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
        words.push("Komma".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, rest, int_end + 1 + frac_len));
    }
    // ordinal: `5.` before a month, or after a determiner/preposition (German nouns are capitalised,
    // so the next word's case cannot tell an ordinal from the end of a sentence)
    if readable && after.starts_with('.') && !next_is_digit(after, 1) {
        let value: u64 = digits.parse().ok()?;
        let tail = after.get(1..).unwrap_or("");
        let after_space = tail.trim_start_matches([' ', '\u{a0}']);
        let spaced = after_space.len() != tail.len();
        let next_word = read_word(after_space).0.to_lowercase();
        let prev_ref = prev.as_deref().unwrap_or("");
        let dative = DATIVE_BEFORE.contains(&prev_ref);
        let nominative = NOMINATIVE_BEFORE.contains(&prev_ref);
        if value > 0 && value < 1000 && spaced && (is_month(&next_word) || dative || nominative) {
            return Some((vec![ordinal_word(value, dative && !nominative_only(prev_ref))], int_end + 1));
        }
    }
    // a year read as hundreds (1100..=1999) after a month or a year preposition
    if digits.len() == 4 && after_is_boundary(after) && prev.as_deref().is_some_and(|p| is_month(p) || YEAR_BEFORE.contains(&p)) {
        let value: u64 = digits.parse().ok()?;
        if (1100..2000).contains(&value) {
            return Some(finish_suffix(vec![year_words(value)], rest, int_end));
        }
    }
    let words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, rest, int_end))
}

/// `den` and `dem` take the dative form only as prepositions of time (`am`, `vom`, …); after a bare article it is nominative.
fn nominative_only(prev: &str) -> bool {
    matches!(prev, "der" | "die" | "das" | "des" | "den" | "dem")
}

fn after_is_boundary(after: &str) -> bool {
    !after.chars().next().is_some_and(char::is_alphanumeric)
}

/// Percent and currency words right after a number (`50%`, `5 €`).
fn finish_suffix(mut words: Vec<String>, rest: &str, used: usize) -> (Vec<String>, usize) {
    let after = rest.get(used..).unwrap_or("");
    let trimmed = after.trim_start_matches([' ', '\u{a0}']);
    let gap = after.len() - trimmed.len();
    let take = if gap > 1 { 0 } else { gap };
    match trimmed.chars().next() {
        Some('%') => {
            words.push("Prozent".into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            words.push(currency_word(c).into());
            return (words, used + take + c.len_utf8());
        }
        _ => {}
    }
    (words, used)
}

/// The digits of an integer with optional 3-digit groups (dot, space, no-break space), and its byte length.
fn read_digit_groups(rest: &str) -> Option<(String, usize)> {
    let first = rest.bytes().take_while(u8::is_ascii_digit).count();
    if first == 0 {
        return None;
    }
    let mut digits = rest.get(..first)?.to_string();
    let mut end = first;
    if first <= 3 {
        loop {
            let tail = rest.get(end..).unwrap_or("");
            let Some(sep) = tail.chars().next().filter(|c| matches!(c, ' ' | '\u{a0}' | '.')) else { break };
            let group = tail.get(sep.len_utf8()..).unwrap_or("");
            let n = group.bytes().take_while(u8::is_ascii_digit).count();
            if n != 3 {
                break;
            }
            digits.push_str(group.get(..3)?);
            end += sep.len_utf8() + 3;
        }
    }
    Some((digits, end))
}

fn parse_time(rest: &str) -> Option<(Vec<String>, usize)> {
    let h_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&h_len) || rest.get(h_len..h_len + 1) != Some(":") {
        return None;
    }
    let m_part = rest.get(h_len + 1..)?;
    let m_len = m_part.bytes().take_while(u8::is_ascii_digit).count();
    if m_len != 2 || next_is_digit(m_part, 2) {
        return None;
    }
    let h: u64 = rest.get(..h_len)?.parse().ok()?;
    let m: u64 = m_part.get(..2)?.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    let mut words = vec![below_hundred(h, true)];
    words.push("Uhr".into());
    if m > 0 {
        words.push(below_hundred(m, true));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits): millions and above as separate words, the rest one compound.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["null".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let rest = n % 1_000_000;
    if billions > 0 {
        words.push(if billions == 1 { "eine".to_string() } else { below_thousand(billions, false) });
        words.push(if billions == 1 { "Milliarde".to_string() } else { "Milliarden".to_string() });
    }
    if millions > 0 {
        words.push(if millions == 1 { "eine".to_string() } else { below_thousand(millions, false) });
        words.push(if millions == 1 { "Million".to_string() } else { "Millionen".to_string() });
    }
    if rest > 0 {
        words.push(below_million(rest));
    }
    words
}

/// 1..=999_999 as one compound word (`eintausendzweihundertvierunddreißig`).
fn below_million(n: u64) -> String {
    let thousands = n / 1000;
    let low = n % 1000;
    let mut s = String::new();
    if thousands > 0 {
        s.push_str(&below_thousand(thousands, false));
        s.push_str("tausend");
    }
    if low > 0 {
        s.push_str(&below_thousand(low, true));
    }
    s
}

/// 1..=999 as one compound; `final_eins` keeps `eins` for a trailing 1 (`einhunderteins`), else it is `ein`.
fn below_thousand(n: u64, final_eins: bool) -> String {
    let h = n / 100;
    let r = n % 100;
    let mut s = String::new();
    if h > 0 {
        s.push_str(if h == 1 { "einhundert" } else { "" });
        if h > 1 {
            s.push_str(&below_hundred(h, false));
            s.push_str("hundert");
        }
    }
    if r > 0 {
        s.push_str(&below_hundred(r, final_eins));
    }
    s
}

/// 0..=99 as one word; a bare 1 is `eins` when `final_eins`, else `ein`.
fn below_hundred(n: u64, final_eins: bool) -> String {
    let n = usize::try_from(n).unwrap_or(0);
    match n {
        0 => "null".into(),
        1 => (if final_eins { "eins" } else { "ein" }).into(),
        2..=9 => UNITS.get(n).copied().unwrap_or("").into(),
        10..=19 => TEENS.get(n - 10).copied().unwrap_or("").into(),
        _ => {
            let (t, u) = (n / 10, n % 10);
            let tens = TENS.get(t).copied().unwrap_or("");
            if u == 0 { tens.into() } else { format!("{}und{tens}", if u == 1 { "ein" } else { UNITS.get(u).copied().unwrap_or("") }) }
        }
    }
}

/// A year 1100..=1999 as hundreds: `1999` → `neunzehnhundertneunundneunzig`.
fn year_words(n: u64) -> String {
    let (h, r) = (n / 100, n % 100);
    let mut s = format!("{}hundert", below_hundred(h, false));
    if r > 0 {
        s.push_str(&below_hundred(r, true));
    }
    s
}

/// Ordinal for 1..=999; `dative` gives the `-n` form (`fünften`), else the `-e` form (`fünfte`).
fn ordinal_word(n: u64, dative: bool) -> String {
    let n_us = usize::try_from(n).unwrap_or(0);
    let r = n_us % 100;
    let mut s = if n_us < 20 {
        ORD_SMALL.get(n_us).copied().unwrap_or("").to_string()
    } else if (1..20).contains(&r) {
        let head = below_thousand(n - r as u64, false);
        format!("{head}{}", ORD_SMALL.get(r).copied().unwrap_or(""))
    } else {
        format!("{}ste", below_thousand(n, false))
    };
    if dative {
        s.push('n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::De)
            .expect("normalizes")
            .into_iter()
            .filter_map(|t| match t {
                Token::Word(w) => Some(w),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn small_and_compound_cardinals() {
        assert_eq!(words("0"), "null");
        assert_eq!(words("1"), "eins");
        assert_eq!(words("13"), "dreizehn");
        assert_eq!(words("21"), "einundzwanzig");
        assert_eq!(words("99"), "neunundneunzig");
        assert_eq!(words("100"), "einhundert");
        assert_eq!(words("101"), "einhunderteins");
        assert_eq!(words("1234"), "eintausendzweihundertvierunddreißig");
        assert_eq!(words("2026"), "zweitausendsechsundzwanzig");
    }

    #[test]
    fn millions_are_separate_words() {
        assert_eq!(words("1.000.000"), "eine Million");
        assert_eq!(words("2.300.000"), "zwei Millionen dreihunderttausend");
        assert_eq!(words("3.000.000.000"), "drei Milliarden");
    }

    #[test]
    fn decimals_percent_money_negative() {
        assert_eq!(words("3,5"), "drei Komma fünf");
        assert_eq!(words("0,25"), "null Komma zwei fünf");
        assert_eq!(words("50%"), "fünfzig Prozent");
        assert_eq!(words("5 €"), "fünf Euro");
        assert_eq!(words("€5"), "fünf Euro");
        assert_eq!(words("-7"), "minus sieben");
    }

    #[test]
    fn clock_times() {
        assert_eq!(words("14:30"), "vierzehn Uhr dreißig");
        assert_eq!(words("9:05"), "neun Uhr fünf");
        assert_eq!(words("21:00"), "einundzwanzig Uhr");
    }

    #[test]
    fn ordinals_and_dates() {
        assert_eq!(words("Am 5. Dezember"), "Am fünften Dezember");
        assert_eq!(words("der 3. Dezember"), "der dritte Dezember");
        assert_eq!(words("am 21. Mai"), "am einundzwanzigsten Mai");
        assert_eq!(words("am 1. Januar"), "am ersten Januar");
        assert_eq!(words("das 100. Jubiläum"), "das einhundertste Jubiläum");
    }

    #[test]
    fn a_number_before_a_full_stop_is_not_always_an_ordinal() {
        let t = top("Es sind 5. Dann geht es los.", Lang::De).expect("normalizes");
        assert!(t.contains(&Token::SentenceEnd));
        assert_eq!(words("Es sind 5. Dann"), "Es sind fünf Dann");
    }

    #[test]
    fn years_as_hundreds() {
        assert_eq!(words("im Jahr 1999"), "im Jahr neunzehnhundertneunundneunzig");
        assert_eq!(words("im 1900"), "im neunzehnhundert");
        assert_eq!(words("Dezember 2026"), "Dezember zweitausendsechsundzwanzig");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("ca. 5 und usw."), "circa fünf und und so weiter");
        assert_eq!(words("a & b"), "a und b");
    }

    #[test]
    fn pauses_and_sentence_ends() {
        let t = top("Hallo. [pause 1s] Welt!", Lang::De).expect("normalizes");
        assert!(t.contains(&Token::Pause { millis: 1000 }));
        assert!(t.contains(&Token::SentenceEndWith('!')));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for s in ["", "-", "9".repeat(5000).as_str(), "0000000000000000", "12:", "1.", "..1.2.3,,4", "€", "[pause", "ä\u{0}ö", "1.000.000.000.000"] {
            let _ = top(s, Lang::De).expect("never errors below the size limit");
        }
        assert!(top(&"x".repeat(MAX_INPUT + 1), Lang::De).is_err());
    }

    #[test]
    fn over_long_numbers_are_read_digit_by_digit() {
        assert_eq!(words("1234567890123"), "eins zwei drei vier fünf sechs sieben acht neun null eins zwei drei");
    }
}

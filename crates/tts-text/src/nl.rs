//! Dutch text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Nl`](crate::Lang::Nl), written from Dutch
//! orthography (number words with `-en-`/`-ën-` joins, the usual date, time and ordinal forms), not
//! from another project's code. Structure and limits follow `hu.rs` and `de.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `duizend tweehonderdvierendertig`, the thousands
//! group and the rest are separate words, millions and above too), negatives (`min`), the decimal
//! comma (`3,5` → `drie komma vijf`), digit groups separated by a dot, a space or a no-break space
//! (`12.345`), percent, `€`/`$`, clock times (`14:30` → `veertien uur dertig`), years 1100–1999 as
//! hundreds after a month or a year preposition (`negentienhonderd negenennegentig`), written
//! ordinals (`5e`, `5de`, `20ste` → `vijfde`, `twintigste`), a few common abbreviations, symbols and
//! the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1), `o.a.`-style abbreviations with inner
//! dots, and measurement units. Hostile input never panics: every index is a `get()`, every number
//! is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["nul", "een", "twee", "drie", "vier", "vijf", "zes", "zeven", "acht", "negen"];
const TEENS: [&str; 10] = ["tien", "elf", "twaalf", "dertien", "veertien", "vijftien", "zestien", "zeventien", "achttien", "negentien"];
const TENS: [&str; 10] = ["", "", "twintig", "dertig", "veertig", "vijftig", "zestig", "zeventig", "tachtig", "negentig"];
const ORD_SMALL: [&str; 20] = [
    "nulde",
    "eerste",
    "tweede",
    "derde",
    "vierde",
    "vijfde",
    "zesde",
    "zevende",
    "achtste",
    "negende",
    "tiende",
    "elfde",
    "twaalfde",
    "dertiende",
    "veertiende",
    "vijftiende",
    "zestiende",
    "zeventiende",
    "achttiende",
    "negentiende",
];
const MONTHS: [&str; 12] = ["januari", "februari", "maart", "april", "mei", "juni", "juli", "augustus", "september", "oktober", "november", "december"];
const YEAR_BEFORE: [&str; 11] = ["in", "jaar", "sinds", "vanaf", "voor", "na", "tot", "van", "rond", "eind", "begin"];
const ABBREVIATIONS: [(&str, &str); 6] =
    [("bijv", "bijvoorbeeld"), ("enz", "enzovoort"), ("ca", "circa"), ("dr", "doctor"), ("nr", "nummer"), ("evt", "eventueel")];

/// Normalizes a Dutch script into [`Token`]s.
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
                    out.push(Token::Word("min".into()));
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
                out.push(Token::Word("procent".into()));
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
        '&' => "en",
        '+' => "plus",
        '@' => "at",
        '#' => "hekje",
        '/' => "schuine streep",
        '=' => "is gelijk aan",
        _ => "",
    }
}

fn currency_word(c: char) -> &'static str {
    match c {
        '$' => "dollar",
        _ => "euro",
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
        words.push("komma".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, rest, int_end + 1 + frac_len));
    }
    // written ordinal: `5e`, `5de`, `20ste`
    if readable && !after.starts_with(['.', ',']) {
        let value: u64 = digits.parse().ok()?;
        let suffix = read_word(after).0.to_lowercase();
        let ok = matches!(suffix.as_str(), "e" | "de" | "ste");
        if ok && value > 0 && value < 1000 && after_is_boundary(after.get(suffix.len()..).unwrap_or("")) {
            return Some((vec![ordinal_word(value)], int_end + suffix.len()));
        }
    }
    // a year read as hundreds (1100..=1999) after a month or a year preposition
    if digits.len() == 4 && after_is_boundary(after) && prev.as_deref().is_some_and(|p| is_month(p) || YEAR_BEFORE.contains(&p)) {
        let value: u64 = digits.parse().ok()?;
        if (1100..2000).contains(&value) {
            return Some(finish_suffix(year_words(value), rest, int_end));
        }
    }
    let words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, rest, int_end))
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
            words.push("procent".into());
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
    let mut words = vec![below_hundred(h)];
    words.push("uur".into());
    if m > 0 {
        words.push(below_hundred(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits): millions and above and the thousands group as separate words.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["nul".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        words.push(below_thousand(billions));
        words.push("miljard".to_string());
    }
    if millions > 0 {
        words.push(below_thousand(millions));
        words.push("miljoen".to_string());
    }
    if thousands > 0 {
        words.push(if thousands == 1 { "duizend".to_string() } else { format!("{}duizend", below_thousand(thousands)) });
    }
    if low > 0 {
        words.push(below_thousand(low));
    }
    words
}

/// 1..=999 as one compound (`honderdeen`, `tweehonderdvijftig`); a bare 100 is `honderd`.
fn below_thousand(n: u64) -> String {
    let h = n / 100;
    let r = n % 100;
    let mut s = String::new();
    if h == 1 {
        s.push_str("honderd");
    } else if h > 1 {
        s.push_str(&below_hundred(h));
        s.push_str("honderd");
    }
    if r > 0 {
        s.push_str(&below_hundred(r));
    }
    s
}

/// 0..=99 as one word (`eenentwintig`, `tweeëntwintig`).
fn below_hundred(n: u64) -> String {
    let n = usize::try_from(n).unwrap_or(0);
    match n {
        0 => "nul".into(),
        1..=9 => UNITS.get(n).copied().unwrap_or("").into(),
        10..=19 => TEENS.get(n - 10).copied().unwrap_or("").into(),
        _ => {
            let (t, u) = (n / 10, n % 10);
            let tens = TENS.get(t).copied().unwrap_or("");
            if u == 0 {
                tens.into()
            } else {
                let unit = UNITS.get(u).copied().unwrap_or("");
                let join = if unit.ends_with('e') { "ën" } else { "en" };
                format!("{unit}{join}{tens}")
            }
        }
    }
}

/// A year 1100..=1999 as hundreds, two words: `1999` → `negentienhonderd negenennegentig`.
fn year_words(n: u64) -> Vec<String> {
    let (h, r) = (n / 100, n % 100);
    let mut v = vec![format!("{}honderd", below_hundred(h))];
    if r > 0 {
        v.push(below_hundred(r));
    }
    v
}

/// Ordinal for 1..=999 (`vijfde`, `twintigste`, `honderdeerste`).
fn ordinal_word(n: u64) -> String {
    let n_us = usize::try_from(n).unwrap_or(0);
    let r = n_us % 100;
    if n_us < 20 {
        ORD_SMALL.get(n_us).copied().unwrap_or("").to_string()
    } else if (1..20).contains(&r) {
        let head = below_thousand(n - r as u64);
        format!("{head}{}", ORD_SMALL.get(r).copied().unwrap_or(""))
    } else {
        format!("{}ste", below_thousand(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Nl)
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
        assert_eq!(words("0"), "nul");
        assert_eq!(words("1"), "een");
        assert_eq!(words("13"), "dertien");
        assert_eq!(words("21"), "eenentwintig");
        assert_eq!(words("22"), "tweeëntwintig");
        assert_eq!(words("33"), "drieëndertig");
        assert_eq!(words("99"), "negenennegentig");
        assert_eq!(words("100"), "honderd");
        assert_eq!(words("101"), "honderdeen");
        assert_eq!(words("250"), "tweehonderdvijftig");
        assert_eq!(words("1234"), "duizend tweehonderdvierendertig");
        assert_eq!(words("2026"), "tweeduizend zesentwintig");
    }

    #[test]
    fn millions_are_separate_words() {
        assert_eq!(words("1.000.000"), "een miljoen");
        assert_eq!(words("2.300.000"), "twee miljoen driehonderdduizend");
        assert_eq!(words("3.000.000.000"), "drie miljard");
    }

    #[test]
    fn decimals_percent_money_negative() {
        assert_eq!(words("3,5"), "drie komma vijf");
        assert_eq!(words("0,25"), "nul komma twee vijf");
        assert_eq!(words("50%"), "vijftig procent");
        assert_eq!(words("5 €"), "vijf euro");
        assert_eq!(words("€5"), "vijf euro");
        assert_eq!(words("-7"), "min zeven");
    }

    #[test]
    fn clock_times() {
        assert_eq!(words("14:30"), "veertien uur dertig");
        assert_eq!(words("9:05"), "negen uur vijf");
        assert_eq!(words("21:00"), "eenentwintig uur");
    }

    #[test]
    fn written_ordinals() {
        assert_eq!(words("de 5e keer"), "de vijfde keer");
        assert_eq!(words("de 1e"), "de eerste");
        assert_eq!(words("de 3de"), "de derde");
        assert_eq!(words("de 20ste"), "de twintigste");
        assert_eq!(words("de 21ste"), "de eenentwintigste");
        assert_eq!(words("de 100ste"), "de honderdste");
        assert_eq!(words("5 december"), "vijf december");
    }

    #[test]
    fn years_as_hundreds() {
        assert_eq!(words("in 1999"), "in negentienhonderd negenennegentig");
        assert_eq!(words("in 1900"), "in negentienhonderd");
        assert_eq!(words("december 2026"), "december tweeduizend zesentwintig");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("ca. 5 en enz."), "circa vijf en enzovoort");
        assert_eq!(words("a & b"), "a en b");
    }

    #[test]
    fn pauses_and_sentence_ends() {
        let t = top("Hallo. [pause 1s] Wereld!", Lang::Nl).expect("normalizes");
        assert!(t.contains(&Token::Pause { millis: 1000 }));
        assert!(t.contains(&Token::SentenceEndWith('!')));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for s in ["", "-", "9".repeat(5000).as_str(), "0000000000000000", "12:", "1.", "..1.2.3,,4", "€", "[pause", "ä\u{0}ö", "1.000.000.000.000", "5e", "e5"]
        {
            let _ = top(s, Lang::Nl).expect("never errors below the size limit");
        }
        assert!(top(&"x".repeat(MAX_INPUT + 1), Lang::Nl).is_err());
    }

    #[test]
    fn over_long_numbers_are_read_digit_by_digit() {
        assert_eq!(words("1234567890123"), "een twee drie vier vijf zes zeven acht negen nul een twee drie");
    }
}

//! Indonesian text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Id`](crate::Lang::Id), written from Indonesian
//! orthography (the irregular `seratus`, `seribu`, `sebelas`, `sepuluh`; the `belas`/`puluh`
//! compounds; no inflection of nouns after a number), not from another project's code. Structure
//! and limits follow `hu.rs`, `de.rs` and `vi.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `seribu dua ratus tiga puluh empat`, `2026` →
//! `dua ribu dua puluh enam`), negatives (`minus`), the decimal comma (`3,5` → `tiga koma lima`),
//! digit groups separated by a dot, a space or a no-break space, percent (`5%` → `lima persen`),
//! `€`/`$`/`EUR` after a number (`5 €` → `lima euro`, `5 $` → `lima dolar`), clock times (`14:30` →
//! `pukul empat belas tiga puluh`), a few common abbreviations, symbols and the `[pause 1s]`
//! markers. Dates need no rule: `5 Desember` is read word by word (`lima Desember`).
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), ordinals (`kelima`), a
//! currency symbol before a number, and measurement units. Hostile input never panics: every index
//! is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["nol", "satu", "dua", "tiga", "empat", "lima", "enam", "tujuh", "delapan", "sembilan"];
const ABBREVIATIONS: [(&str, &str); 7] = [
    ("dll", "dan lain lain"),
    ("dsb", "dan sebagainya"),
    ("dst", "dan seterusnya"),
    ("tgl", "tanggal"),
    ("tlp", "telepon"),
    ("hlm", "halaman"),
    ("jl", "jalan"),
];

/// Normalizes a Slovenian script into [`Token`]s.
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
                        out.push(Token::Word(currency_word(c, Some(5)).into()));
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
                out.push(Token::Word(percent_word(Some(5)).into()));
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
        '&' => "dan",
        '+' => "tambah",
        '@' => "et",
        '#' => "pagar",
        '/' => "garis miring",
        '=' => "sama dengan",
        _ => "",
    }
}

/// The currency noun after a number (Indonesian does not inflect): `euro`, `dolar`.
fn currency_word(c: char, _value: Option<u64>) -> &'static str {
    if c == '$' { "dolar" } else { "euro" }
}

/// `persen` after any number.
fn percent_word(_value: Option<u64>) -> &'static str {
    "persen"
}

// ---------------------------------------------------------------------- numbers

/// A number at the start of `rest` (digits first), as spoken words and the bytes it used.
fn parse_number(rest: &str, _prev: Option<String>) -> Option<(Vec<String>, usize)> {
    if let Some(r) = parse_time(rest) {
        return Some(r);
    }
    let (digits, int_end) = read_digit_groups(rest)?;
    let readable = digits.len() <= MAX_CARDINAL_DIGITS && !(digits.len() > 1 && digits.starts_with('0'));
    let after = rest.get(int_end..).unwrap_or("");
    // decimal comma: `3,5` → tre komma fem (the fraction digit by digit)
    if let Some(frac_part) = after.strip_prefix(',')
        && frac_part.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        let frac_len = frac_part.bytes().take_while(u8::is_ascii_digit).count();
        let frac = frac_part.get(..frac_len)?;
        let mut words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
        words.push("koma".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, None, rest, int_end + 1 + frac_len));
    }
    let value = if readable { digits.parse::<u64>().ok() } else { None };
    let words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, value, rest, int_end))
}

fn after_is_boundary(after: &str) -> bool {
    !after.chars().next().is_some_and(char::is_alphanumeric)
}

/// Percent and currency words right after a number (`50%`, `5 €`, `5 EUR`); `value` picks the noun form.
fn finish_suffix(mut words: Vec<String>, value: Option<u64>, rest: &str, used: usize) -> (Vec<String>, usize) {
    let after = rest.get(used..).unwrap_or("");
    let trimmed = after.trim_start_matches([' ', '\u{a0}']);
    let gap = after.len() - trimmed.len();
    let take = if gap > 1 { 0 } else { gap };
    match trimmed.chars().next() {
        Some('%') => {
            words.push(percent_word(value).into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('E' | 'e') => {
            let name = read_word(trimmed).0;
            if matches!(name.to_lowercase().as_str(), "eur" | "euro") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
                words.push(currency_word('€', value).into());
                return (words, used + take + name.len());
            }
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
    let mut words = vec!["pukul".to_string()];
    words.extend(cardinal_words(h));
    if m > 0 {
        words.extend(cardinal_words(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits), each word separate, the larger group first.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["nol".into()];
    }
    let mut words: Vec<String> = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    if billions > 0 {
        words.extend(group_words(billions));
        words.push("miliar".into());
    }
    if millions > 0 {
        words.extend(group_words(millions));
        words.push("juta".into());
    }
    if thousands == 1 {
        words.push("seribu".into());
    } else if thousands > 1 {
        words.extend(group_words(thousands));
        words.push("ribu".into());
    }
    words.extend(group_words(n % 1000));
    words
}

/// 0..=999 as words (`seratus dua puluh tiga`); empty for 0.
fn group_words(n: u64) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let rest = usize::try_from(n % 100).unwrap_or(0);
    let mut v: Vec<String> = Vec::new();
    match h {
        0 => {}
        1 => v.push("seratus".into()),
        _ => {
            v.push(UNITS.get(h).copied().unwrap_or("").to_string());
            v.push("ratus".into());
        }
    }
    match rest {
        0 => {}
        1..=9 => v.push(UNITS.get(rest).copied().unwrap_or("").to_string()),
        10 => v.push("sepuluh".into()),
        11 => v.push("sebelas".into()),
        12..=19 => {
            v.push(UNITS.get(rest - 10).copied().unwrap_or("").to_string());
            v.push("belas".into());
        }
        _ => {
            v.push(UNITS.get(rest / 10).copied().unwrap_or("").to_string());
            v.push("puluh".into());
            if rest % 10 > 0 {
                v.push(UNITS.get(rest % 10).copied().unwrap_or("").to_string());
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Id)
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
    fn cardinals_with_the_irregular_forms() {
        assert_eq!(words("0"), "nol");
        assert_eq!(words("5"), "lima");
        assert_eq!(words("10"), "sepuluh");
        assert_eq!(words("11"), "sebelas");
        assert_eq!(words("15"), "lima belas");
        assert_eq!(words("21"), "dua puluh satu");
        assert_eq!(words("99"), "sembilan puluh sembilan");
        assert_eq!(words("100"), "seratus");
        assert_eq!(words("101"), "seratus satu");
        assert_eq!(words("200"), "dua ratus");
        assert_eq!(words("123"), "seratus dua puluh tiga");
    }

    #[test]
    fn scale_words() {
        assert_eq!(words("1000"), "seribu");
        assert_eq!(words("1234"), "seribu dua ratus tiga puluh empat");
        assert_eq!(words("2026"), "dua ribu dua puluh enam");
        assert_eq!(words("100.000"), "seratus ribu");
        assert_eq!(words("1.000.000"), "satu juta");
        assert_eq!(words("2.500.000"), "dua juta lima ratus ribu");
        assert_eq!(words("3.000.000.000"), "tiga miliar");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "minus lima");
        assert_eq!(words("3,5"), "tiga koma lima");
    }

    #[test]
    fn money_and_percent_do_not_inflect() {
        assert_eq!(words("1 €"), "satu euro");
        assert_eq!(words("5 €"), "lima euro");
        assert_eq!(words("4 EUR"), "empat euro");
        assert_eq!(words("$5"), "lima dolar");
        assert_eq!(words("5%"), "lima persen");
        assert_eq!(words("25 %"), "dua puluh lima persen");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "pukul empat belas tiga puluh");
        assert_eq!(words("9:00"), "pukul sembilan");
        assert_eq!(words("5 Desember"), "lima Desember");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("dll. dan tgl. x"), "dan lain lain dan tanggal x");
        assert_eq!(words("A & B"), "A dan B");
        assert_eq!(words("a=b"), "a sama dengan b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Halo [pause 1s] dunia", Lang::Id).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}", "d.l.l.", "jl."] {
            let _ = top(text, Lang::Id);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Id).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Id).is_err());
    }
}

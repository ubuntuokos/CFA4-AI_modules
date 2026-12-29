//! Vietnamese text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Vi`](crate::Lang::Vi), written from Vietnamese
//! orthography (the decimal number words with their tone variants: `hai mươi mốt`, `hai mươi
//! lăm`, `hai mươi tư`; `linh` and `không trăm` inside a number; no inflection of nouns after a
//! number), not from another project's code. Structure and limits follow `hu.rs`, `de.rs` and
//! `kk.rs`.
//!
//! Covered: cardinals up to 12 digits (`1005` → `một nghìn không trăm linh năm`, `2026` → `hai
//! nghìn không trăm hai mươi sáu`), negatives (`âm`), the decimal comma (`3,5` → `ba phẩy
//! năm`), digit groups separated by a dot, a space or a no-break space, percent (`5%` → `năm
//! phần trăm`), `€`/`$`/`EUR` after a number (`5 €` → `năm euro`, `5 $` → `năm đô la`), clock times
//! (`14:30` → `mười bốn giờ ba mươi phút`), a few common abbreviations, symbols and the `[pause
//! 1s]` markers. Dates need no rule: `5 tháng 12` is read word by word (`năm tháng mười hai`).
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the southern `ngàn`, ordinals
//! (`thứ năm`), a currency symbol before a number, and measurement units. Hostile input never
//! panics: every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["không", "một", "hai", "ba", "bốn", "năm", "sáu", "bảy", "tám", "chín"];
const ABBREVIATIONS: [(&str, &str); 3] = [("vd", "ví dụ"), ("tp", "thành phố"), ("đt", "điện thoại")];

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
                    out.push(Token::Word("âm".into()));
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
        '&' => "và",
        '+' => "cộng",
        '@' => "a còng",
        '#' => "thăng",
        '/' => "gạch chéo",
        '=' => "bằng",
        _ => "",
    }
}

/// The currency noun after a number (Vietnamese does not inflect): `euro`, `đô la`.
fn currency_word(c: char, _value: Option<u64>) -> &'static str {
    if c == '$' { "đô la" } else { "euro" }
}

/// `phần trăm` after any number.
fn percent_word(_value: Option<u64>) -> &'static str {
    "phần trăm"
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
        words.push("phẩy".into());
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
    let mut words = cardinal_words(h);
    words.push("giờ".into());
    if m > 0 {
        words.extend(cardinal_words(m));
        words.push("phút".into());
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits), each word separate, the larger group first. A lower group
/// below 100 after a scale word starts with `không trăm` (`một nghìn không trăm linh năm`).
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["không".into()];
    }
    let mut words: Vec<String> = Vec::new();
    let mut leading = true;
    for (group, scale) in [(n / 1_000_000_000, "tỷ"), (n / 1_000_000 % 1000, "triệu"), (n / 1000 % 1000, "nghìn"), (n % 1000, "")] {
        if group == 0 {
            continue;
        }
        words.extend(group_words(group, leading));
        if !scale.is_empty() {
            words.push(scale.into());
        }
        leading = false;
    }
    words
}

/// 1..=999 as words; a group that is not the leading one starts with `không trăm` below 100.
fn group_words(n: u64, leading: bool) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let rest = usize::try_from(n % 100).unwrap_or(0);
    let mut v: Vec<String> = Vec::new();
    if h > 0 || !leading {
        v.push(UNITS.get(h).copied().unwrap_or("").to_string());
        v.push("trăm".into());
    }
    let tens = rest / 10;
    let unit = rest % 10;
    match tens {
        0 => {
            if unit > 0 {
                if h > 0 || !leading {
                    v.push("linh".into());
                }
                v.push(UNITS.get(unit).copied().unwrap_or("").to_string());
            }
        }
        1 => {
            v.push("mười".into());
            if unit > 0 {
                v.push(if unit == 5 { "lăm" } else { UNITS.get(unit).copied().unwrap_or("") }.to_string());
            }
        }
        _ => {
            v.push(UNITS.get(tens).copied().unwrap_or("").to_string());
            v.push("mươi".into());
            if unit > 0 {
                let word = match unit {
                    1 => "mốt",
                    4 => "tư",
                    5 => "lăm",
                    _ => UNITS.get(unit).copied().unwrap_or(""),
                };
                v.push(word.to_string());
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
        top(text, Lang::Vi)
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
    fn cardinals_with_their_tone_variants() {
        assert_eq!(words("0"), "không");
        assert_eq!(words("5"), "năm");
        assert_eq!(words("10"), "mười");
        assert_eq!(words("15"), "mười lăm");
        assert_eq!(words("21"), "hai mươi mốt");
        assert_eq!(words("24"), "hai mươi tư");
        assert_eq!(words("25"), "hai mươi lăm");
        assert_eq!(words("99"), "chín mươi chín");
        assert_eq!(words("100"), "một trăm");
        assert_eq!(words("105"), "một trăm linh năm");
        assert_eq!(words("110"), "một trăm mười");
        assert_eq!(words("123"), "một trăm hai mươi ba");
    }

    #[test]
    fn scale_words_and_empty_hundreds() {
        assert_eq!(words("1000"), "một nghìn");
        assert_eq!(words("1005"), "một nghìn không trăm linh năm");
        assert_eq!(words("1050"), "một nghìn không trăm năm mươi");
        assert_eq!(words("1234"), "một nghìn hai trăm ba mươi tư");
        assert_eq!(words("2026"), "hai nghìn không trăm hai mươi sáu");
        assert_eq!(words("2.000.000"), "hai triệu");
        assert_eq!(words("2.000.001"), "hai triệu không trăm linh một");
        assert_eq!(words("3.000.000.000"), "ba tỷ");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "âm năm");
        assert_eq!(words("3,5"), "ba phẩy năm");
    }

    #[test]
    fn money_and_percent_do_not_inflect() {
        assert_eq!(words("1 €"), "một euro");
        assert_eq!(words("5 €"), "năm euro");
        assert_eq!(words("4 EUR"), "bốn euro");
        assert_eq!(words("$5"), "năm đô la");
        assert_eq!(words("5%"), "năm phần trăm");
        assert_eq!(words("25 %"), "hai mươi lăm phần trăm");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "mười bốn giờ ba mươi phút");
        assert_eq!(words("9:00"), "chín giờ");
        assert_eq!(words("5 tháng 12"), "năm tháng mười hai");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("vd. và đt. x"), "ví dụ và điện thoại x");
        assert_eq!(words("A & B"), "A và B");
        assert_eq!(words("a=b"), "a bằng b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Xin chào [pause 1s] thế giới", Lang::Vi).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}", "v.d.", "đt."] {
            let _ = top(text, Lang::Vi);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Vi).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Vi).is_err());
    }
}

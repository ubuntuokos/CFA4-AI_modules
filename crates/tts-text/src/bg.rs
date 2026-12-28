//! Bulgarian text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Bg`](crate::Lang::Bg), written from Bulgarian
//! orthography (`и` before the last number word, masculine `един`/`два` before `лев`/`процент`/
//! `милион`, feminine `една`/`две` before `хиляди`, ordinal dates), not from another project's
//! code. Structure and limits follow `hu.rs`, `de.rs` and `el.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `хиляда двеста тридесет и четири`, `2026` → `две
//! хиляди и двадесет и шест`), negatives (`минус`), the decimal comma (`3,5` → `три запетая
//! пет`), digit groups separated by a dot, a space or a no-break space, percent, `лв`/`€`/`$` after
//! a number with the count-dependent noun (`1 лв` → `един лев`, `5 лв` → `пет лева`), clock times
//! (`14:30` → `четиринадесет и тридесет`), a day before a month, with or without the dot, as an
//! ordinal (`5 декември` → `пети декември`), a few common abbreviations, symbols and the `[pause
//! 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the declension of numbers
//! and the gender agreement before nouns other than the ones above, other `5-ти`-style ordinals,
//! ordinal years, a currency symbol before a number (always the plural form), and measurement
//! units. Hostile input never panics: every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

/// Neuter units (`едно`); the masculine and feminine forms are made by [`masculine`] and [`feminine`].
const UNITS: [&str; 10] = ["нула", "едно", "две", "три", "четири", "пет", "шест", "седем", "осем", "девет"];
const TEENS: [&str; 10] =
    ["десет", "единадесет", "дванадесет", "тринадесет", "четиринадесет", "петнадесет", "шестнадесет", "седемнадесет", "осемнадесет", "деветнадесет"];
const TENS: [&str; 10] = ["", "", "двадесет", "тридесет", "четиридесет", "петдесет", "шестдесет", "седемдесет", "осемдесет", "деветдесет"];
const HUNDREDS: [&str; 10] = ["", "сто", "двеста", "триста", "четиристотин", "петстотин", "шестстотин", "седемстотин", "осемстотин", "деветстотин"];
/// Masculine ordinals of the days (`пети`), 0..=20.
const DAY_SMALL: [&str; 21] = [
    "нулев",
    "първи",
    "втори",
    "трети",
    "четвърти",
    "пети",
    "шести",
    "седми",
    "осми",
    "девети",
    "десети",
    "единадесети",
    "дванадесети",
    "тринадесети",
    "четиринадесети",
    "петнадесети",
    "шестнадесети",
    "седемнадесети",
    "осемнадесети",
    "деветнадесети",
    "двадесети",
];
/// The ordinal of a unit after `и` inside a compound day (`двадесет и първи`).
const DAY_TAIL: [&str; 10] = ["", "първи", "втори", "трети", "четвърти", "пети", "шести", "седми", "осми", "девети"];
const MONTHS: [&str; 12] = ["януари", "февруари", "март", "април", "май", "юни", "юли", "август", "септември", "октомври", "ноември", "декември"];
const ABBREVIATIONS: [(&str, &str); 6] =
    [("напр", "например"), ("вкл", "включително"), ("тел", "телефон"), ("ул", "улица"), ("бр", "брой"), ("стр", "страница")];

/// Normalizes a Bulgarian script into [`Token`]s.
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
                    out.push(Token::Word("минус".into()));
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
        '&' => "и",
        '+' => "плюс",
        '@' => "кльомба",
        '#' => "диез",
        '/' => "наклонена черта",
        '=' => "равно",
        _ => "",
    }
}

/// The currency noun for a count: `лев`/`лева`, `долар`/`долара`; `евро` never changes.
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    match (c, value) {
        ('$', Some(1)) => "долар",
        ('$', _) => "долара",
        ('л', Some(1)) => "лев",
        ('л', _) => "лева",
        _ => "евро",
    }
}

/// `процент` for exactly 1, `процента` otherwise.
fn percent_word(value: Option<u64>) -> &'static str {
    if value == Some(1) { "процент" } else { "процента" }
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
        words.push("запетая".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, None, rest, int_end + 1 + frac_len));
    }
    // a day before a month, with or without the dot: `5 december` → femte december
    if readable && (1..=2).contains(&digits.len()) {
        let value: u64 = digits.parse().ok()?;
        let dot = usize::from(after.starts_with('.'));
        let tail = after.get(dot..).unwrap_or("");
        let spaced = tail.starts_with([' ', '\u{a0}']);
        let next = read_word(tail.trim_start_matches([' ', '\u{a0}'])).0.to_lowercase();
        if spaced && (1..=31).contains(&value) && is_month(&next) {
            return Some((day_words(value), int_end + dot));
        }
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
            masculine(&mut words);
            words.push(percent_word(value).into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            if c == '$' {
                masculine(&mut words);
            }
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('Л' | 'л') => {
            let name = read_word(trimmed).0;
            if matches!(name.to_lowercase().as_str(), "лв" | "лев" | "лева") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
                masculine(&mut words);
                words.push(currency_word('л', value).into());
                return (words, used + take + name.len());
            }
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
    if m > 0 {
        words.push("и".into());
        words.extend(cardinal_words(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// `един`/`два` for a final `едно`/`две` (before `лев`, `процент`, `милион`).
fn masculine(words: &mut [String]) {
    if let Some(last) = words.last_mut() {
        match last.as_str() {
            "едно" => *last = "един".into(),
            "две" => *last = "два".into(),
            _ => {}
        }
    }
}

/// `една` for a final `едно` (before `хиляди`).
fn feminine(words: &mut [String]) {
    if let Some(last) = words.last_mut()
        && last == "едно"
    {
        *last = "една".into();
    }
}

/// Spoken words for `n` (≤ 12 digits), neuter, with `и` before the last number word.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["нула".into()];
    }
    // parts: (number words, noun); each part's own `и` is inside its number words
    let mut parts: Vec<(Vec<String>, Option<String>)> = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        let mut w = below_thousand(billions);
        masculine(&mut w);
        parts.push((w, Some(if billions == 1 { "милиард" } else { "милиарда" }.into())));
    }
    if millions > 0 {
        let mut w = below_thousand(millions);
        masculine(&mut w);
        parts.push((w, Some(if millions == 1 { "милион" } else { "милиона" }.into())));
    }
    if thousands == 1 {
        parts.push((vec!["хиляда".into()], None));
    } else if thousands > 1 {
        let mut w = below_thousand(thousands);
        feminine(&mut w);
        parts.push((w, Some("хиляди".into())));
    }
    if low > 0 {
        parts.push((below_thousand(low), None));
    }
    let count = parts.len();
    let mut words = Vec::new();
    for (i, (nums, noun)) in parts.into_iter().enumerate() {
        // `и` before a last part that is one number word (`хиляда и едно`, `милион и пет хиляди`)
        if count > 1 && i + 1 == count && nums.len() == 1 {
            words.push("и".into());
        }
        words.extend(nums);
        words.extend(noun);
    }
    words
}

/// 1..=999 as separate words with `и` before the last one (`двеста тридесет и четири`).
fn below_thousand(n: u64) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let r = n % 100;
    let mut v = Vec::new();
    if h > 0 {
        v.push(HUNDREDS.get(h).copied().unwrap_or("").to_string());
    }
    v.extend(below_hundred_words(r));
    if v.len() > 1 {
        let last = v.len() - 1;
        v.insert(last, "и".into());
    }
    v
}

/// 1..=99 as words (`двадесет и шест`, the `и` already inside); empty for 0.
fn below_hundred_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    match n {
        0 => vec![],
        1..=9 => vec![UNITS.get(n).copied().unwrap_or("").to_string()],
        10..=19 => vec![TEENS.get(n - 10).copied().unwrap_or("").to_string()],
        _ => {
            let mut v = vec![TENS.get(n / 10).copied().unwrap_or("").to_string()];
            if n % 10 > 0 {
                v.push(UNITS.get(n % 10).copied().unwrap_or("").to_string());
            }
            v
        }
    }
}

/// A day 1..=31 as masculine ordinal words (`пети`, `двадесет и първи`, `тридесети`).
fn day_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    match n {
        0..=20 => vec![DAY_SMALL.get(n).copied().unwrap_or("").to_string()],
        21..=29 => vec!["двадесет".to_string(), "и".to_string(), DAY_TAIL.get(n - 20).copied().unwrap_or("").to_string()],
        30 => vec!["тридесети".to_string()],
        _ => vec!["тридесет".to_string(), "и".to_string(), "първи".to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Bg)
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
        assert_eq!(words("0"), "нула");
        assert_eq!(words("1"), "едно");
        assert_eq!(words("13"), "тринадесет");
        assert_eq!(words("21"), "двадесет и едно");
        assert_eq!(words("99"), "деветдесет и девет");
        assert_eq!(words("100"), "сто");
        assert_eq!(words("200"), "двеста");
        assert_eq!(words("123"), "сто двадесет и три");
        assert_eq!(words("1000"), "хиляда");
        assert_eq!(words("1001"), "хиляда и едно");
        assert_eq!(words("21000"), "двадесет и една хиляди");
        assert_eq!(words("120000"), "сто и двадесет хиляди");
        assert_eq!(words("1234"), "хиляда двеста тридесет и четири");
        assert_eq!(words("2026"), "две хиляди двадесет и шест");
    }

    #[test]
    fn millions_and_billions() {
        assert_eq!(words("1.000.000"), "един милион");
        assert_eq!(words("2.300.000"), "два милиона и триста хиляди");
        assert_eq!(words("1.000.000.000"), "един милиард");
        assert_eq!(words("3.000.000.000"), "три милиарда");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "минус пет");
        assert_eq!(words("3,5"), "три запетая пет");
        assert_eq!(words("0,25"), "нула запетая две пет");
    }

    #[test]
    fn money_and_percent() {
        assert_eq!(words("1 лв"), "един лев");
        assert_eq!(words("2 лв"), "два лева");
        assert_eq!(words("5 лв"), "пет лева");
        assert_eq!(words("5 €"), "пет евро");
        assert_eq!(words("5 EUR"), "пет евро");
        assert_eq!(words("$5"), "пет долара");
        assert_eq!(words("1%"), "един процент");
        assert_eq!(words("50 %"), "петдесет процента");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "четиринадесет и тридесет");
        assert_eq!(words("9:05"), "девет и пет");
        assert_eq!(words("0:00"), "нула");
        assert_eq!(words("5 декември"), "пети декември");
        assert_eq!(words("5. декември"), "пети декември");
        assert_eq!(words("22 май"), "двадесет и втори май");
        assert_eq!(words("30 юни"), "тридесети юни");
        assert_eq!(words("31 юли"), "тридесет и първи юли");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("напр. и тел. x"), "например и телефон x");
        assert_eq!(words("A & B"), "A и B");
        assert_eq!(words("a=b"), "a равно b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Здравей [pause 1s] свят", Lang::Bg).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}"] {
            let _ = top(text, Lang::Bg);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Bg).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Bg).is_err());
    }
}

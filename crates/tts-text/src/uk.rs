//! Ukrainian text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Uk`](crate::Lang::Uk), written from Ukrainian orthography
//! (cardinals with the three plural forms of `тисяча`/`мільйон`/`мільярд`, the feminine `одна`/`дві`
//! before `тисяча`, genitive dates), not from another project's code. Structure and limits follow
//! `hu.rs`, `de.rs`, `pl.rs` and `ru.rs`.
//!
//! Covered: cardinals up to 12 digits in the nominative (`1234` → `одна тисяча двісті тридцять
//! чотири`, `2026` → `дві тисячі двадцять шість`), negatives (`мінус`), the decimal comma (`3,5` →
//! `три кома п'ять`), digit groups separated by a dot, a space or a no-break space, percent, `₴`/
//! `грн`/`€`/`$` after a number with the count-dependent noun (`1 грн` → `одна гривня`, `5 грн` →
//! `п'ять гривень`), clock times (`14:30` → `чотирнадцять тридцять`), a day before a genitive month as
//! a genitive ordinal (`5 грудня` → `п'ятого грудня`), a few common abbreviations, symbols and the
//! `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1), declension of numbers after prepositions,
//! ordinal years, `5-й`-style ordinals, a currency symbol before a number (always the genitive plural
//! form), and measurement units. Hostile input never panics: every index is a `get()`, every number
//! is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["нуль", "один", "два", "три", "чотири", "п'ять", "шість", "сім", "вісім", "дев'ять"];
const TEENS: [&str; 10] =
    ["десять", "одинадцять", "дванадцять", "тринадцять", "чотирнадцять", "п'ятнадцять", "шістнадцять", "сімнадцять", "вісімнадцять", "дев'ятнадцять"];
const TENS: [&str; 10] = ["", "", "двадцять", "тридцять", "сорок", "п'ятдесят", "шістдесят", "сімдесят", "вісімдесят", "дев'яносто"];
const HUNDREDS: [&str; 10] = ["", "сто", "двісті", "триста", "чотириста", "п'ятсот", "шістсот", "сімсот", "вісімсот", "дев'ятсот"];
/// Genitive neuter ordinals of the days (`п'ятого`), 0..=19.
const DAY_SMALL: [&str; 20] = [
    "нульового",
    "першого",
    "другого",
    "третього",
    "четвертого",
    "п'ятого",
    "шостого",
    "сьомого",
    "восьмого",
    "дев'ятого",
    "десятого",
    "одинадцятого",
    "дванадцятого",
    "тринадцятого",
    "чотирнадцятого",
    "п'ятнадцятого",
    "шістнадцятого",
    "сімнадцятого",
    "вісімнадцятого",
    "дев'ятнадцятого",
];
const MONTHS: [&str; 12] = ["січня", "лютого", "березня", "квітня", "травня", "червня", "липня", "серпня", "вересня", "жовтня", "листопада", "грудня"];
const ABBREVIATIONS: [(&str, &str); 6] =
    [("напр", "наприклад"), ("проф", "професор"), ("вул", "вулиця"), ("тел", "телефон"), ("стор", "сторінка"), ("рис", "малюнок")];

/// Normalizes a Ukrainian script into [`Token`]s.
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
                    out.push(Token::Word("мінус".into()));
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
        '&' => "і",
        '+' => "плюс",
        '@' => "равлик",
        '#' => "решітка",
        '/' => "коса риска",
        '=' => "дорівнює",
        _ => "",
    }
}

/// The currency noun for a count (`None` = a fraction, genitive singular): `євро` never changes.
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    let form = plural_form(value);
    match (c, form) {
        ('$', Plural::One) => "долар",
        ('$', Plural::Few) => "долари",
        ('$', Plural::Fraction) => "долара",
        ('$', Plural::Many) => "доларів",
        ('h', Plural::One) => "гривня",
        ('h', Plural::Few | Plural::Fraction) => "гривні",
        ('h', Plural::Many) => "гривень",
        _ => "євро",
    }
}

/// `відсоток`, `відсотки`, `відсотків` for a count.
fn percent_word(value: Option<u64>) -> &'static str {
    match plural_form(value) {
        Plural::One => "відсоток",
        Plural::Few => "відсотки",
        Plural::Fraction => "відсотка",
        Plural::Many => "відсотків",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plural {
    One,
    Few,
    Many,
    Fraction,
}

/// The Ukrainian plural class of a count: 1 (not 11), 2–4 (not 12–14), the rest; `None` for a fraction.
fn plural_form(value: Option<u64>) -> Plural {
    match value {
        None => Plural::Fraction,
        Some(n) if n % 10 == 1 && n % 100 != 11 => Plural::One,
        Some(n) if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => Plural::Few,
        Some(_) => Plural::Many,
    }
}

// ---------------------------------------------------------------------- numbers

/// A number at the start of `rest` (digits first), as spoken words and the bytes it used.
/// `_prev` (the word before it) is not needed for Polish: dates are told by the word after.
fn parse_number(rest: &str, _prev: Option<String>) -> Option<(Vec<String>, usize)> {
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
        words.push("кома".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, None, rest, int_end + 1 + frac_len));
    }
    // a day before a genitive month: `5 grudnia` → пятого декабря
    if readable && (1..=2).contains(&digits.len()) && after.starts_with([' ', '\u{a0}']) {
        let value: u64 = digits.parse().ok()?;
        let next = read_word(after.trim_start_matches([' ', '\u{a0}'])).0.to_lowercase();
        if (1..=31).contains(&value) && is_month(&next) {
            return Some((day_words(value), int_end));
        }
    }
    let value = if readable { digits.parse::<u64>().ok() } else { None };
    let words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, value, rest, int_end))
}

/// `гривня` is feminine: a final `один`/`два` becomes `одна`/`дві` (not for a fraction).
fn feminine_last(words: &mut [String], value: Option<u64>) {
    if value.is_none() {
        return;
    }
    if let Some(last) = words.last_mut() {
        match last.as_str() {
            "один" => *last = "одна".into(),
            "два" => *last = "дві".into(),
            _ => {}
        }
    }
}

/// Percent and currency words right after a number (`50%`, `5 €`, `5 грн`); `value` picks the noun form.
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
        Some('₴') => {
            feminine_last(&mut words, value);
            words.push(currency_word('h', value).into());
            return (words, used + take + '₴'.len_utf8());
        }
        Some('г') if trimmed.starts_with("грн") || trimmed.starts_with("грив") => {
            let name = read_word(trimmed).0;
            if matches!(name.as_str(), "грн" | "гривня" | "гривні" | "гривень") {
                feminine_last(&mut words, value);
                words.push(currency_word('h', value).into());
                let skip = name.len() + usize::from(trimmed.get(name.len()..).is_some_and(|r| r.starts_with('.')));
                return (words, used + take + skip);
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
    let mut words = vec![if h == 0 { "нуль".to_string() } else { below_hundred_words(h, false).join(" ") }];
    words.push(below_hundred(m));
    if m == 0 {
        words.push("нуль".into());
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// The plural noun for a thousands/millions/billions group: `тисяча`, `тисячі`, `тисяч`.
fn group_noun(n: u64, one: &str, few: &str, many: &str) -> String {
    match plural_form(Some(n)) {
        Plural::One => one,
        Plural::Few => few,
        _ => many,
    }
    .to_string()
}

/// Spoken words for `n` (≤ 12 digits), nominative: each group is its own words; `одна`/`дві` before `тисяча`.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["нуль".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        words.extend(below_thousand(billions, false));
        words.push(group_noun(billions, "мільярд", "мільярди", "мільярдів"));
    }
    if millions > 0 {
        words.extend(below_thousand(millions, false));
        words.push(group_noun(millions, "мільйон", "мільйони", "мільйонів"));
    }
    if thousands > 0 {
        words.extend(below_thousand(thousands, true));
        words.push(group_noun(thousands, "тисяча", "тисячі", "тисяч"));
    }
    if low > 0 {
        words.extend(below_thousand(low, false));
    }
    words
}

/// 1..=999 as separate words (`двісті тридцять чотири`); `feminine` turns a final 1 and 2 into `одна` and `дві`.
fn below_thousand(n: u64, feminine: bool) -> Vec<String> {
    let mut v = Vec::new();
    let h = usize::try_from(n / 100).unwrap_or(0);
    let r = n % 100;
    if h > 0 {
        v.push(HUNDREDS.get(h).copied().unwrap_or("").to_string());
    }
    if r > 0 {
        v.extend(below_hundred_words(r, feminine));
    }
    v
}

/// 1..=99 as separate words (`двадцять шість`).
fn below_hundred_words(n: u64, feminine: bool) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    let unit = |u: usize| -> String {
        match (feminine, u) {
            (true, 1) => "одна".to_string(),
            (true, 2) => "дві".to_string(),
            _ => UNITS.get(u).copied().unwrap_or("").to_string(),
        }
    };
    match n {
        0 => vec![],
        1..=9 => vec![unit(n)],
        10..=19 => vec![TEENS.get(n - 10).copied().unwrap_or("").to_string()],
        _ => {
            let mut v = vec![TENS.get(n / 10).copied().unwrap_or("").to_string()];
            if n % 10 > 0 {
                v.push(unit(n % 10));
            }
            v
        }
    }
}

/// 0..=99 as one phrase (`тридцять`, `нуль п'ять` for a number below ten with a leading zero).
fn below_hundred(n: u64) -> String {
    if n == 0 {
        return "нуль".into();
    }
    let p = below_hundred_words(n, false).join(" ");
    if n < 10 { format!("нуль {p}") } else { p }
}

/// A day 1..=31 as genitive ordinal words (`п'ятого`, `двадцять першого`, `тридцятого`).
fn day_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    if n < 20 {
        vec![DAY_SMALL.get(n).copied().unwrap_or("").to_string()]
    } else {
        let mut v = Vec::new();
        if n % 10 == 0 {
            v.push(if n < 30 { "двадцятого" } else { "тридцятого" }.to_string());
        } else {
            v.push(if n < 30 { "двадцять" } else { "тридцять" }.to_string());
            v.push(DAY_SMALL.get(n % 10).copied().unwrap_or("").to_string());
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Uk)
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
        assert_eq!(words("0"), "нуль");
        assert_eq!(words("1"), "один");
        assert_eq!(words("13"), "тринадцять");
        assert_eq!(words("21"), "двадцять один");
        assert_eq!(words("99"), "дев'яносто дев'ять");
        assert_eq!(words("100"), "сто");
        assert_eq!(words("205"), "двісті п'ять");
        assert_eq!(words("1234"), "одна тисяча двісті тридцять чотири");
        assert_eq!(words("2026"), "дві тисячі двадцять шість");
        assert_eq!(words("5000"), "п'ять тисяч");
        assert_eq!(words("11000"), "одинадцять тисяч");
        assert_eq!(words("21000"), "двадцять одна тисяча");
        assert_eq!(words("22000"), "двадцять дві тисячі");
    }

    #[test]
    fn millions_use_their_plural_forms() {
        assert_eq!(words("1.000.000"), "один мільйон");
        assert_eq!(words("2.300.000"), "два мільйони триста тисяч");
        assert_eq!(words("5.000.000"), "п'ять мільйонів");
        assert_eq!(words("3.000.000.000"), "три мільярди");
    }

    #[test]
    fn decimals_percent_money_negative() {
        assert_eq!(words("3,5"), "три кома п'ять");
        assert_eq!(words("0,25"), "нуль кома два п'ять");
        assert_eq!(words("50%"), "п'ятдесят відсотків");
        assert_eq!(words("1%"), "один відсоток");
        assert_eq!(words("1 грн."), "одна гривня");
        assert_eq!(words("3 грн"), "три гривні");
        assert_eq!(words("5 ₴"), "п'ять гривень");
        assert_eq!(words("22 грн"), "двадцять дві гривні");
        assert_eq!(words("12 грн"), "дванадцять гривень");
        assert_eq!(words("5 €"), "п'ять євро");
        assert_eq!(words("2 $"), "два долари");
        assert_eq!(words("-7"), "мінус сім");
    }

    #[test]
    fn clock_times() {
        assert_eq!(words("14:30"), "чотирнадцять тридцять");
        assert_eq!(words("9:05"), "дев'ять нуль п'ять");
        assert_eq!(words("21:00"), "двадцять один нуль нуль");
    }

    #[test]
    fn days_before_a_month_are_genitive_ordinals() {
        assert_eq!(words("5 грудня"), "п'ятого грудня");
        assert_eq!(words("1 травня"), "першого травня");
        assert_eq!(words("21 травня"), "двадцять першого травня");
        assert_eq!(words("30 листопада"), "тридцятого листопада");
        assert_eq!(words("5 грудня 2026"), "п'ятого грудня дві тисячі двадцять шість");
        assert_eq!(words("5 людей"), "п'ять людей");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("напр. 5 і стор."), "наприклад п'ять і сторінка");
        assert_eq!(words("a & b"), "a і b");
    }

    #[test]
    fn pauses_and_sentence_ends() {
        let t = top("Привіт. [pause 1s] Світе!", Lang::Uk).expect("normalizes");
        assert!(t.contains(&Token::Pause { millis: 1000 }));
        assert!(t.contains(&Token::SentenceEndWith('!')));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for s in [
            "",
            "-",
            "9".repeat(5000).as_str(),
            "0000000000000000",
            "12:",
            "1.",
            "..1.2.3,,4",
            "€",
            "[pause",
            "ä\u{0}ö",
            "1.000.000.000.000",
            "5 г",
            "5 грн",
            "5 грив",
            "5 грнx",
            "99 грудня",
            "0 травня",
        ] {
            let _ = top(s, Lang::Uk).expect("never errors below the size limit");
        }
        assert!(top(&"x".repeat(MAX_INPUT + 1), Lang::Uk).is_err());
    }

    #[test]
    fn over_long_numbers_are_read_digit_by_digit() {
        assert_eq!(words("1234567890123"), "один два три чотири п'ять шість сім вісім дев'ять нуль один два три");
    }
}

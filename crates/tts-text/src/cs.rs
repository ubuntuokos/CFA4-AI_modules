//! Czech text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Cs`](crate::Lang::Cs), written from Czech orthography
//! (cardinals with the plural forms of `tisíc`/`milion`/`miliarda`, `dvě stě`/`tři sta`/`pět set`,
//! genitive dates), not from another project's code. Structure and limits follow `hu.rs`, `de.rs`
//! and `pl.rs`.
//!
//! Covered: cardinals up to 12 digits in the nominative (`1234` → `tisíc dvě stě třicet čtyři`,
//! `2026` → `dva tisíce dvacet šest`), negatives (`mínus`), the decimal comma (`3,5` → `tři celé
//! pět`), digit groups separated by a dot, a space or a no-break space, percent, `Kč`/`€`/`$` after
//! a number with the count-dependent noun (`1 Kč` → `jedna koruna`, `5 Kč` → `pět korun`), clock
//! times (`14:30` → `čtrnáct třicet`), a day before a genitive month, with or without the dot, as a
//! genitive ordinal (`5. prosince` → `pátého prosince`, `21. května` → `jednadvacátého května`), a
//! few common abbreviations, symbols and the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1), declension of numbers after
//! prepositions, the `-a`/`-y` agreement after compound numbers such as `21` or `22` (the genitive
//! plural is used), other `5.`-style ordinals, ordinal years, a currency symbol before a number
//! (always the genitive plural form), and measurement units. Hostile input never panics: every
//! index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["nula", "jedna", "dva", "tři", "čtyři", "pět", "šest", "sedm", "osm", "devět"];
const TEENS: [&str; 10] = ["deset", "jedenáct", "dvanáct", "třináct", "čtrnáct", "patnáct", "šestnáct", "sedmnáct", "osmnáct", "devatenáct"];
const TENS: [&str; 10] = ["", "", "dvacet", "třicet", "čtyřicet", "padesát", "šedesát", "sedmdesát", "osmdesát", "devadesát"];
/// Genitive masculine ordinals of the days (`pátého`), 0..=20.
const DAY_SMALL: [&str; 21] = [
    "nultého",
    "prvního",
    "druhého",
    "třetího",
    "čtvrtého",
    "pátého",
    "šestého",
    "sedmého",
    "osmého",
    "devátého",
    "desátého",
    "jedenáctého",
    "dvanáctého",
    "třináctého",
    "čtrnáctého",
    "patnáctého",
    "šestnáctého",
    "sedmnáctého",
    "osmnáctého",
    "devatenáctého",
    "dvacátého",
];
/// Prefixes of the compound days 21..=29 (`jedn-a-dvacátého`).
const DAY_PREFIX: [&str; 10] = ["", "jedn", "dva", "tři", "čtyři", "pět", "šest", "sedm", "osm", "devět"];
const MONTHS: [&str; 12] = ["ledna", "února", "března", "dubna", "května", "června", "července", "srpna", "září", "října", "listopadu", "prosince"];
const ABBREVIATIONS: [(&str, &str); 7] =
    [("např", "například"), ("tj", "to jest"), ("atd", "a tak dále"), ("apod", "a podobně"), ("tzv", "takzvaný"), ("tel", "telefon"), ("str", "strana")];

/// Normalizes a Czech script into [`Token`]s.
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
                    out.push(Token::Word("mínus".into()));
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
        '&' => "a",
        '+' => "plus",
        '@' => "zavináč",
        '#' => "křížek",
        '/' => "lomeno",
        '=' => "rovná se",
        _ => "",
    }
}

/// The currency noun for a count (`None` = a fraction, genitive singular): `euro` never changes.
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    let form = plural_form(value);
    match (c, form) {
        ('$', Plural::One) => "dolar",
        ('$', Plural::Few) => "dolary",
        ('$', Plural::Fraction) => "dolaru",
        ('$', Plural::Many) => "dolarů",
        ('k', Plural::One) => "koruna",
        ('k', Plural::Few | Plural::Fraction) => "koruny",
        ('k', Plural::Many) => "korun",
        _ => "euro",
    }
}

/// `procento`, `procenta`, `procent` for a count.
fn percent_word(value: Option<u64>) -> &'static str {
    match plural_form(value) {
        Plural::One => "procento",
        Plural::Few | Plural::Fraction => "procenta",
        Plural::Many => "procent",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plural {
    One,
    Few,
    Many,
    Fraction,
}

/// The Czech plural class of a count: exactly 1, exactly 2–4, the rest (genitive plural); `None` for a fraction.
fn plural_form(value: Option<u64>) -> Plural {
    match value {
        None => Plural::Fraction,
        Some(1) => Plural::One,
        Some(2..=4) => Plural::Few,
        Some(_) => Plural::Many,
    }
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
    // decimal comma: `3,5` → tři celé pět (the fraction digit by digit)
    if let Some(frac_part) = after.strip_prefix(',')
        && frac_part.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        let frac_len = frac_part.bytes().take_while(u8::is_ascii_digit).count();
        let frac = frac_part.get(..frac_len)?;
        let value = if readable { digits.parse::<u64>().ok() } else { None };
        let mut words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
        words.push(
            match value {
                Some(0 | 1) => "celá",
                Some(2..=4) => "celé",
                _ => "celých",
            }
            .into(),
        );
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, None, rest, int_end + 1 + frac_len));
    }
    // a day before a genitive month, with or without the dot: `5. prosince` → pátého prosince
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

/// `koruna` is feminine: an exact 2 is `dvě` (not for a fraction).
fn feminine_two(words: &mut [String], value: Option<u64>) {
    if value == Some(2)
        && let Some(last) = words.last_mut()
        && last == "dva"
    {
        *last = "dvě".into();
    }
}

/// `procento` and `euro` are neuter: an exact 1 is `jedno`.
fn neuter_one(words: &mut [String], value: Option<u64>) {
    if value == Some(1)
        && let Some(last) = words.last_mut()
        && last == "jedna"
    {
        *last = "jedno".into();
    }
}

/// Percent and currency words right after a number (`50%`, `5 €`, `5 Kč`); `value` picks the noun form.
fn finish_suffix(mut words: Vec<String>, value: Option<u64>, rest: &str, used: usize) -> (Vec<String>, usize) {
    let after = rest.get(used..).unwrap_or("");
    let trimmed = after.trim_start_matches([' ', '\u{a0}']);
    let gap = after.len() - trimmed.len();
    let take = if gap > 1 { 0 } else { gap };
    match trimmed.chars().next() {
        Some('%') => {
            neuter_one(&mut words, value);
            words.push(percent_word(value).into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            if c == '€' {
                neuter_one(&mut words, value);
            }
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('K' | 'k') => {
            let name = read_word(trimmed).0;
            if matches!(name.to_lowercase().as_str(), "kč" | "koruna" | "koruny" | "korun") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
                feminine_two(&mut words, value);
                words.push(currency_word('k', value).into());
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
    let mut words = below_hundred_words(h, 0);
    if words.is_empty() {
        words.push("nula".into());
    }
    if m > 0 {
        if m < 10 {
            words.push("nula".into());
        }
        words.extend(below_hundred_words(m, 0));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// The plural noun for a thousands/millions/billions group: `tisíc`, `tisíce`, `tisíc`.
fn group_noun(n: u64, one: &str, few: &str, many: &str) -> String {
    match plural_form(Some(n)) {
        Plural::One => one,
        Plural::Few => few,
        _ => many,
    }
    .to_string()
}

/// Spoken words for `n` (≤ 12 digits), nominative: each group is its own words.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["nula".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        words.extend(below_thousand(billions, 2));
        words.push(group_noun(billions, "miliarda", "miliardy", "miliard"));
    }
    if millions > 0 {
        words.extend(below_thousand(millions, 1));
        words.push(group_noun(millions, "milion", "miliony", "milionů"));
    }
    if thousands > 0 {
        if thousands > 1 {
            words.extend(below_thousand(thousands, 0));
        }
        words.push(group_noun(thousands, "tisíc", "tisíce", "tisíc"));
    }
    if low > 0 {
        words.extend(below_thousand(low, 0));
    }
    words
}

/// 1..=999 as separate words (`dvě stě třicet čtyři`, `pět set`); `gender`: 0 `jedna`/`dva`, 1 `jeden`/`dva`, 2 `jedna`/`dvě`.
fn below_thousand(n: u64, gender: u8) -> Vec<String> {
    let mut v = Vec::new();
    let h = usize::try_from(n / 100).unwrap_or(0);
    let r = n % 100;
    match h {
        0 => {}
        1 => v.push("sto".to_string()),
        2 => v.extend(["dvě".to_string(), "stě".to_string()]),
        3 | 4 => v.extend([UNITS.get(h).copied().unwrap_or("").to_string(), "sta".to_string()]),
        _ => v.extend([UNITS.get(h).copied().unwrap_or("").to_string(), "set".to_string()]),
    }
    v.extend(below_hundred_words(r, gender));
    v
}

/// 1..=99 as separate words (`dvacet šest`).
fn below_hundred_words(n: u64, gender: u8) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    let unit = |u: usize| -> String {
        match (gender, u) {
            (1, 1) => "jeden".to_string(),
            (2, 2) => "dvě".to_string(),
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

/// A day 1..=31 as genitive ordinal words (`pátého`, `jednadvacátého`, `třicátého`, `jedenatřicátého`).
fn day_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    let word = match n {
        0..=20 => DAY_SMALL.get(n).copied().unwrap_or("").to_string(),
        21..=29 => format!("{}advacátého", DAY_PREFIX.get(n - 20).copied().unwrap_or("")),
        30 => "třicátého".to_string(),
        _ => "jedenatřicátého".to_string(),
    };
    vec![word]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Cs)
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
        assert_eq!(words("0"), "nula");
        assert_eq!(words("1"), "jedna");
        assert_eq!(words("13"), "třináct");
        assert_eq!(words("21"), "dvacet jedna");
        assert_eq!(words("99"), "devadesát devět");
        assert_eq!(words("100"), "sto");
        assert_eq!(words("200"), "dvě stě");
        assert_eq!(words("300"), "tři sta");
        assert_eq!(words("500"), "pět set");
        assert_eq!(words("1000"), "tisíc");
        assert_eq!(words("1234"), "tisíc dvě stě třicet čtyři");
        assert_eq!(words("2026"), "dva tisíce dvacet šest");
        assert_eq!(words("5000"), "pět tisíc");
        assert_eq!(words("22000"), "dvacet dva tisíc");
    }

    #[test]
    fn millions_use_their_plural_forms() {
        assert_eq!(words("1.000.000"), "jeden milion");
        assert_eq!(words("2.300.000"), "dva miliony tři sta tisíc");
        assert_eq!(words("5.000.000"), "pět milionů");
        assert_eq!(words("1.000.000.000"), "jedna miliarda");
        assert_eq!(words("2.000.000.000"), "dvě miliardy");
        assert_eq!(words("3.000.000.000"), "tři miliardy");
    }

    #[test]
    fn decimals_percent_money_negative() {
        assert_eq!(words("3,5"), "tři celé pět");
        assert_eq!(words("0,25"), "nula celá dva pět");
        assert_eq!(words("5,5"), "pět celých pět");
        assert_eq!(words("50%"), "padesát procent");
        assert_eq!(words("1%"), "jedno procento");
        assert_eq!(words("1 Kč"), "jedna koruna");
        assert_eq!(words("2 Kč"), "dvě koruny");
        assert_eq!(words("3 Kč"), "tři koruny");
        assert_eq!(words("5 Kč"), "pět korun");
        assert_eq!(words("1 €"), "jedno euro");
        assert_eq!(words("5 €"), "pět euro");
        assert_eq!(words("2 $"), "dva dolary");
        assert_eq!(words("-7"), "mínus sedm");
    }

    #[test]
    fn clock_times() {
        assert_eq!(words("14:30"), "čtrnáct třicet");
        assert_eq!(words("9:05"), "devět nula pět");
        assert_eq!(words("21:00"), "dvacet jedna");
        assert_eq!(words("0:00"), "nula");
    }

    #[test]
    fn days_before_a_month_are_genitive_ordinals() {
        assert_eq!(words("5. prosince"), "pátého prosince");
        assert_eq!(words("5 prosince"), "pátého prosince");
        assert_eq!(words("1. května"), "prvního května");
        assert_eq!(words("21. května"), "jednadvacátého května");
        assert_eq!(words("22. května"), "dvaadvacátého května");
        assert_eq!(words("30. listopadu"), "třicátého listopadu");
        assert_eq!(words("31. října"), "jedenatřicátého října");
        assert_eq!(words("5. prosince 2026"), "pátého prosince dva tisíce dvacet šest");
        assert_eq!(words("5 lidí"), "pět lidí");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("např. 5 a atd."), "například pět a a tak dále");
        assert_eq!(words("a & b"), "a a b");
    }

    #[test]
    fn pauses_and_sentence_ends() {
        let t = top("Ahoj. [pause 1s] Světe!", Lang::Cs).expect("normalizes");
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
            "5 K",
            "5 Kčx",
            "99. prosince",
            "0. května",
            "5.",
        ] {
            let _ = top(s, Lang::Cs).expect("never errors below the size limit");
        }
        assert!(top(&"x".repeat(MAX_INPUT + 1), Lang::Cs).is_err());
    }

    #[test]
    fn over_long_numbers_are_read_digit_by_digit() {
        assert_eq!(words("1234567890123"), "jedna dva tři čtyři pět šest sedm osm devět nula jedna dva tři");
    }
}

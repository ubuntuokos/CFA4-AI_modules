//! Slovenian text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Sl`](crate::Lang::Sl), written from Slovenian
//! orthography (the dual number: `dva evra`, `dva odstotka`; `trije evri`; `pet evrov`; compound
//! tens such as `enaindvajset`; genitive ordinal dates), not from another project's code.
//! Structure and limits follow `hu.rs`, `de.rs` and `sr.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `tisoč dvesto štiriintrideset`, `2026` → `dva
//! tisoč šestindvajset`), negatives (`minus`), the decimal comma (`3,5` → `tri vejica pet`), digit
//! groups separated by a dot, a space or a no-break space, percent (`1%` → `en odstotek`, `2%` →
//! `dva odstotka`, `5%` → `pet odstotkov`), `€`/`$`/`EUR` after a number with the dual and plural
//! nouns (`2 €` → `dva evra`, `3 €` → `trije evri`, `5 €` → `pet evrov`), clock times (`14:30` →
//! `štirinajst trideset`), a day before a month, with or without the dot, as an ordinal (`5.
//! december` → `peti december`, `5. decembra` → `petega decembra`), a few common abbreviations,
//! symbols and the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the declension of numbers
//! and the gender agreement before nouns other than the ones above, other `5.`-style ordinals,
//! ordinal years, a currency symbol before a number (always the genitive plural form), and
//! measurement units. Hostile input never panics: every index is a `get()`, every number is
//! bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

/// Units (`ena`); the masculine forms before a noun are made by [`masculine`].
const UNITS: [&str; 10] = ["nič", "ena", "dva", "tri", "štiri", "pet", "šest", "sedem", "osem", "devet"];
const TEENS: [&str; 10] = ["deset", "enajst", "dvanajst", "trinajst", "štirinajst", "petnajst", "šestnajst", "sedemnajst", "osemnajst", "devetnajst"];
const TENS: [&str; 10] = ["", "", "dvajset", "trideset", "štirideset", "petdeset", "šestdeset", "sedemdeset", "osemdeset", "devetdeset"];
const HUNDREDS: [&str; 10] = ["", "sto", "dvesto", "tristo", "štiristo", "petsto", "šeststo", "sedemsto", "osemsto", "devetsto"];
/// Nominative ordinals of the days (`peti`), 0..=20.
const DAY_SMALL: [&str; 21] = [
    "ničti",
    "prvi",
    "drugi",
    "tretji",
    "četrti",
    "peti",
    "šesti",
    "sedmi",
    "osmi",
    "deveti",
    "deseti",
    "enajsti",
    "dvanajsti",
    "trinajsti",
    "štirinajsti",
    "petnajsti",
    "šestnajsti",
    "sedemnajsti",
    "osemnajsti",
    "devetnajsti",
    "dvajseti",
];
/// The nominative months.
const MONTHS: [&str; 12] = ["januar", "februar", "marec", "april", "maj", "junij", "julij", "avgust", "september", "oktober", "november", "december"];
/// The genitive months (`decembra`).
const MONTHS_GENITIVE: [&str; 12] =
    ["januarja", "februarja", "marca", "aprila", "maja", "junija", "julija", "avgusta", "septembra", "oktobra", "novembra", "decembra"];
const ABBREVIATIONS: [(&str, &str); 7] =
    [("npr", "na primer"), ("itd", "in tako dalje"), ("tj", "to je"), ("ul", "ulica"), ("št", "številka"), ("tel", "telefon"), ("str", "stran")];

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

/// `Some(false)` for a nominative month name, `Some(true)` for a genitive one (`decembra`).
fn month_case(word: &str) -> Option<bool> {
    if MONTHS.contains(&word) { Some(false) } else { MONTHS_GENITIVE.contains(&word).then_some(true) }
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
        '&' => "in",
        '+' => "plus",
        '@' => "afna",
        '#' => "lojtra",
        '/' => "poševnica",
        '=' => "enako",
        _ => "",
    }
}

/// The Slovenian noun class of a count: 1 (singular), 2 (dual), 3–4 (plural), the rest (genitive
/// plural); a fraction takes the dual-like genitive singular.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plural {
    One,
    Two,
    Few,
    Many,
}

fn plural_form(value: Option<u64>) -> Plural {
    match value {
        Some(1) => Plural::One,
        None | Some(2) => Plural::Two,
        Some(3 | 4) => Plural::Few,
        Some(_) => Plural::Many,
    }
}

/// The currency noun for a count: `evro`, `dolar`.
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    match (c, plural_form(value)) {
        ('$', Plural::One) => "dolar",
        ('$', Plural::Two) => "dolarja",
        ('$', Plural::Few) => "dolarji",
        ('$', Plural::Many) => "dolarjev",
        (_, Plural::One) => "evro",
        (_, Plural::Two) => "evra",
        (_, Plural::Few) => "evri",
        (_, Plural::Many) => "evrov",
    }
}

/// `odstotek`, `odstotka`, `odstotki`, `odstotkov` for a count.
fn percent_word(value: Option<u64>) -> &'static str {
    match plural_form(value) {
        Plural::One => "odstotek",
        Plural::Two => "odstotka",
        Plural::Few => "odstotki",
        Plural::Many => "odstotkov",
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
    // decimal comma: `3,5` → tre komma fem (the fraction digit by digit)
    if let Some(frac_part) = after.strip_prefix(',')
        && frac_part.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        let frac_len = frac_part.bytes().take_while(u8::is_ascii_digit).count();
        let frac = frac_part.get(..frac_len)?;
        let mut words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
        words.push("vejica".into());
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
        if spaced
            && (1..=31).contains(&value)
            && let Some(genitive) = month_case(&next)
        {
            return Some((day_words(value, genitive), int_end + dot));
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
            masculine(&mut words, value);
            words.push(percent_word(value).into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            masculine(&mut words, value);
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('E' | 'e') => {
            let name = read_word(trimmed).0;
            if matches!(name.to_lowercase().as_str(), "eur" | "evro" | "evra" | "euro") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
                masculine(&mut words, value);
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
        words.extend(cardinal_words(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// The masculine forms of a bare final `ena`/`tri`/`štiri` before a noun: `en`, `trije`, `štirje`.
fn masculine(words: &mut [String], value: Option<u64>) {
    if let Some(last) = words.last_mut() {
        let new = match (value, last.as_str()) {
            (Some(1), "ena") => "en",
            (Some(3), "tri") => "trije",
            (Some(4), "štiri") => "štirje",
            _ => return,
        };
        *last = new.into();
    }
}

/// `dve` for a final `dva` before `milijardi` (feminine).
fn feminine(words: &mut [String], value: u64) {
    if value == 2
        && let Some(last) = words.last_mut()
    {
        *last = "dve".into();
    }
}

/// Spoken words for `n` (≤ 12 digits), each word separate, compound tens in one word.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["nič".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        let mut w = below_thousand(billions);
        feminine(&mut w, billions);
        words.extend(w);
        words.push(
            match plural_form(Some(billions)) {
                Plural::One => "milijarda",
                Plural::Two => "milijardi",
                Plural::Few => "milijarde",
                Plural::Many => "milijard",
            }
            .into(),
        );
    }
    if millions > 0 {
        let mut w = below_thousand(millions);
        masculine(&mut w, Some(millions));
        words.extend(w);
        words.push(
            match plural_form(Some(millions)) {
                Plural::One => "milijon",
                Plural::Two => "milijona",
                Plural::Few => "milijoni",
                Plural::Many => "milijonov",
            }
            .into(),
        );
    }
    if thousands == 1 {
        words.push("tisoč".into());
    } else if thousands > 1 {
        words.extend(below_thousand(thousands));
        words.push("tisoč".into());
    }
    if low > 0 {
        words.extend(below_thousand(low));
    }
    words
}

/// 1..=999 as separate words (`dvesto triindvajset`).
fn below_thousand(n: u64) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let mut v = Vec::new();
    if h > 0 {
        v.push(HUNDREDS.get(h).copied().unwrap_or("").to_string());
    }
    v.extend(below_hundred_words(n % 100));
    v
}

/// 1..=99 as one word (`triindvajset`); empty for 0.
fn below_hundred_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    match n {
        0 => vec![],
        1..=9 => vec![UNITS.get(n).copied().unwrap_or("").to_string()],
        10..=19 => vec![TEENS.get(n - 10).copied().unwrap_or("").to_string()],
        _ => {
            let tens = TENS.get(n / 10).copied().unwrap_or("");
            if n % 10 > 0 { vec![format!("{}in{tens}", UNITS.get(n % 10).copied().unwrap_or(""))] } else { vec![tens.to_string()] }
        }
    }
}

/// A day 1..=31 as ordinal words: nominative (`peti`) or genitive (`petega`) before a genitive month.
fn day_words(n: u64, genitive: bool) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    let word = match n {
        0..=20 => DAY_SMALL.get(n).copied().unwrap_or("").to_string(),
        21..=29 => {
            let unit = UNITS.get(n - 20).copied().unwrap_or("");
            format!("{unit}indvajseti")
        }
        30 => "trideseti".to_string(),
        _ => "enaintrideseti".to_string(),
    };
    if genitive {
        let stem = word.strip_suffix('i').unwrap_or(&word);
        vec![format!("{stem}ega")]
    } else {
        vec![word]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Sl)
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
        assert_eq!(words("0"), "nič");
        assert_eq!(words("1"), "ena");
        assert_eq!(words("13"), "trinajst");
        assert_eq!(words("21"), "enaindvajset");
        assert_eq!(words("34"), "štiriintrideset");
        assert_eq!(words("99"), "devetindevetdeset");
        assert_eq!(words("100"), "sto");
        assert_eq!(words("200"), "dvesto");
        assert_eq!(words("123"), "sto triindvajset");
        assert_eq!(words("1000"), "tisoč");
        assert_eq!(words("1234"), "tisoč dvesto štiriintrideset");
        assert_eq!(words("2026"), "dva tisoč šestindvajset");
    }

    #[test]
    fn millions_and_billions_use_the_dual_and_plural() {
        assert_eq!(words("1.000.000"), "en milijon");
        assert_eq!(words("2.000.000"), "dva milijona");
        assert_eq!(words("3.000.000"), "trije milijoni");
        assert_eq!(words("5.000.000"), "pet milijonov");
        assert_eq!(words("2.300.000"), "dva milijona tristo tisoč");
        assert_eq!(words("1.000.000.000"), "ena milijarda");
        assert_eq!(words("2.000.000.000"), "dve milijardi");
        assert_eq!(words("3.000.000.000"), "tri milijarde");
        assert_eq!(words("5.000.000.000"), "pet milijard");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "minus pet");
        assert_eq!(words("3,5"), "tri vejica pet");
        assert_eq!(words("0,25"), "nič vejica dva pet");
    }

    #[test]
    fn money_and_percent_follow_the_number_class() {
        assert_eq!(words("1 €"), "en evro");
        assert_eq!(words("2 €"), "dva evra");
        assert_eq!(words("3 €"), "trije evri");
        assert_eq!(words("4 EUR"), "štirje evri");
        assert_eq!(words("5 €"), "pet evrov");
        assert_eq!(words("$5"), "pet dolarjev");
        assert_eq!(words("1%"), "en odstotek");
        assert_eq!(words("2%"), "dva odstotka");
        assert_eq!(words("5 %"), "pet odstotkov");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "štirinajst trideset");
        assert_eq!(words("9:05"), "devet pet");
        assert_eq!(words("0:00"), "nič");
        assert_eq!(words("5 december"), "peti december");
        assert_eq!(words("5. decembra"), "petega decembra");
        assert_eq!(words("3. maja"), "tretjega maja");
        assert_eq!(words("22 marec"), "dvaindvajseti marec");
        assert_eq!(words("30. junija"), "tridesetega junija");
        assert_eq!(words("31. julija"), "enaintridesetega julija");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("npr. in tel. x"), "na primer in telefon x");
        assert_eq!(words("A & B"), "A in B");
        assert_eq!(words("a=b"), "a enako b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Pozdravljen [pause 1s] svet", Lang::Sl).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}"] {
            let _ = top(text, Lang::Sl);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Sl).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Sl).is_err());
    }
}

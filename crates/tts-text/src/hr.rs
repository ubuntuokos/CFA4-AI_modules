//! Croatian text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Hr`](crate::Lang::Hr), written from Croatian
//! orthography (the three plural classes of `tisuća`/`milijarda`, feminine `jedna`/`dvije` before
//! them, masculine `jedan` before `milijun`/`euro`, `posto` after a number, ordinal dates), not
//! from another project's code. Structure and limits follow `hu.rs`, `de.rs` and `sr.rs`.
//!
//! **No Piper voice exists for Croatian** (owner decision 2026-12-29: the Croatian speech output
//! stays unavailable and is shown as such; no silent substitute). This front end is ready so that
//! a Croatian voice works at once when one is added.
//!
//! Covered: cardinals up to 12 digits (`1234` → `tisuću dvjesto trideset četiri`, `2026` → `dvije
//! tisuće dvadeset šest`), negatives (`minus`), the decimal comma (`3,5` → `tri zarez pet`), digit
//! groups separated by a dot, a space or a no-break space, percent (`5%` → `pet posto`), `€`/`$`
//! /`EUR` after a number with the count-dependent noun (`1 €` → `jedan euro`, `5 €` → `pet eura`),
//! clock times (`14:30` → `četrnaest i trideset`), a day before a month, with or without the dot,
//! as an ordinal (`5. prosinac` → `peti prosinac`, `5. prosinca` → `petog prosinca`), a few common
//! abbreviations, symbols and the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the declension of numbers
//! and the gender agreement before nouns other than the ones above, other `5.`-style ordinals,
//! ordinal years, a currency symbol before a number (always the plural form), and measurement
//! units. Hostile input never panics: every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

/// Masculine units (`jedan`); the feminine forms are made by [`feminine`].
const UNITS: [&str; 10] = ["nula", "jedan", "dva", "tri", "četiri", "pet", "šest", "sedam", "osam", "devet"];
const TEENS: [&str; 10] = ["deset", "jedanaest", "dvanaest", "trinaest", "četrnaest", "petnaest", "šesnaest", "sedamnaest", "osamnaest", "devetnaest"];
const TENS: [&str; 10] = ["", "", "dvadeset", "trideset", "četrdeset", "pedeset", "šezdeset", "sedamdeset", "osamdeset", "devedeset"];
const HUNDREDS: [&str; 10] = ["", "sto", "dvjesto", "tristo", "četristo", "petsto", "šesto", "sedamsto", "osamsto", "devetsto"];
/// Masculine nominative ordinals of the days (`peti`), 0..=20.
const DAY_SMALL: [&str; 21] = [
    "nulti",
    "prvi",
    "drugi",
    "treći",
    "četvrti",
    "peti",
    "šesti",
    "sedmi",
    "osmi",
    "deveti",
    "deseti",
    "jedanaesti",
    "dvanaesti",
    "trinaesti",
    "četrnaesti",
    "petnaesti",
    "šesnaesti",
    "sedamnaesti",
    "osamnaesti",
    "devetnaesti",
    "dvadeseti",
];
/// The ordinal of a unit after the tens inside a compound day (`dvadeset prvi`).
const DAY_TAIL: [&str; 10] = ["", "prvi", "drugi", "treći", "četvrti", "peti", "šesti", "sedmi", "osmi", "deveti"];
/// The nominative months.
const MONTHS: [&str; 12] = ["siječanj", "veljača", "ožujak", "travanj", "svibanj", "lipanj", "srpanj", "kolovoz", "rujan", "listopad", "studeni", "prosinac"];
/// The genitive months (`prosinca`).
const MONTHS_GENITIVE: [&str; 12] =
    ["siječnja", "veljače", "ožujka", "travnja", "svibnja", "lipnja", "srpnja", "kolovoza", "rujna", "listopada", "studenoga", "prosinca"];
const ABBREVIATIONS: [(&str, &str); 7] =
    [("npr", "na primjer"), ("itd", "i tako dalje"), ("tj", "to jest"), ("ul", "ulica"), ("br", "broj"), ("tel", "telefon"), ("str", "stranica")];

/// Normalizes a Croatian text into [`Token`]s.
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
        '&' => "i",
        '+' => "plus",
        '@' => "et",
        '#' => "ljestve",
        '/' => "kosa crta",
        '=' => "jednako",
        _ => "",
    }
}

/// The three plural classes of a count: exactly 1 (not 11), 2–4 (not 12–14), the rest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plural {
    One,
    Few,
    Many,
}

fn plural_form(value: Option<u64>) -> Plural {
    match value {
        Some(n) if n % 10 == 1 && n % 100 != 11 => Plural::One,
        Some(n) if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => Plural::Few,
        _ => Plural::Many,
    }
}

/// The currency noun for a count (`None` = a fraction, genitive style `eura`).
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    match (c, plural_form(value)) {
        ('$', Plural::One) => "dolar",
        ('$', _) => "dolara",
        (_, Plural::One) => "euro",
        _ => "eura",
    }
}

/// `posto` never changes.
fn percent_word(_value: Option<u64>) -> &'static str {
    "posto"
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
        words.push("zarez".into());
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
            words.push(percent_word(value).into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('E' | 'e') => {
            let name = read_word(trimmed).0;
            if matches!(name.to_lowercase().as_str(), "eur" | "euro" | "eura") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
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
        words.push("i".into());
        words.extend(cardinal_words(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// `jedna`/`dvije` for a final `jedan`/`dva` (before `tisuća`, `milijarda`).
fn feminine(words: &mut [String]) {
    if let Some(last) = words.last_mut() {
        match last.as_str() {
            "jedan" => *last = "jedna".into(),
            "dva" => *last = "dvije".into(),
            _ => {}
        }
    }
}

/// The count noun after a number: `one`, `few` (2–4) or `many` (the genitive plural).
fn noun(n: u64, one: &str, few: &str, many: &str) -> String {
    match plural_form(Some(n)) {
        Plural::One => one,
        Plural::Few => few,
        Plural::Many => many,
    }
    .to_string()
}

/// Spoken words for `n` (≤ 12 digits), masculine, each word separate.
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
        let mut w = below_thousand(billions);
        feminine(&mut w);
        words.extend(w);
        words.push(noun(billions, "milijarda", "milijarde", "milijardi"));
    }
    if millions > 0 {
        words.extend(below_thousand(millions));
        words.push(noun(millions, "milijun", "milijuna", "milijuna"));
    }
    if thousands == 1 {
        words.push("tisuću".into());
    } else if thousands > 1 {
        let mut w = below_thousand(thousands);
        feminine(&mut w);
        words.extend(w);
        words.push(noun(thousands, "tisuća", "tisuće", "tisuća"));
    }
    if low > 0 {
        words.extend(below_thousand(low));
    }
    words
}

/// 1..=999 as separate words (`dvjesto dvadeset tri`).
fn below_thousand(n: u64) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let mut v = Vec::new();
    if h > 0 {
        v.push(HUNDREDS.get(h).copied().unwrap_or("").to_string());
    }
    v.extend(below_hundred_words(n % 100));
    v
}

/// 1..=99 as separate words (`dvadeset šest`); empty for 0.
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

/// A day 1..=31 as ordinal words: nominative (`peti`) or genitive (`petog`) before a genitive month.
fn day_words(n: u64, genitive: bool) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    let mut v = match n {
        0..=20 => vec![DAY_SMALL.get(n).copied().unwrap_or("").to_string()],
        21..=29 => vec!["dvadeset".to_string(), DAY_TAIL.get(n - 20).copied().unwrap_or("").to_string()],
        30 => vec!["trideset".to_string()],
        _ => vec!["trideset".to_string(), "prvi".to_string()],
    };
    if n == 30 {
        v = vec!["trideseti".to_string()];
    }
    if genitive && let Some(last) = v.last_mut() {
        *last = if last == "treći" { "trećeg".to_string() } else { format!("{}og", last.strip_suffix('i').unwrap_or(last)) };
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Hr)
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
    fn cardinals_and_the_thousand_classes() {
        assert_eq!(words("0"), "nula");
        assert_eq!(words("13"), "trinaest");
        assert_eq!(words("21"), "dvadeset jedan");
        assert_eq!(words("200"), "dvjesto");
        assert_eq!(words("1000"), "tisuću");
        assert_eq!(words("1234"), "tisuću dvjesto trideset četiri");
        assert_eq!(words("2026"), "dvije tisuće dvadeset šest");
        assert_eq!(words("5000"), "pet tisuća");
        assert_eq!(words("21.000"), "dvadeset jedna tisuća");
        assert_eq!(words("1.000.000"), "jedan milijun");
        assert_eq!(words("2.000.000"), "dva milijuna");
        assert_eq!(words("2.000.000.000"), "dvije milijarde");
        assert_eq!(words("5.000.000.000"), "pet milijardi");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "minus pet");
        assert_eq!(words("3,5"), "tri zarez pet");
    }

    #[test]
    fn money_and_percent() {
        assert_eq!(words("1 €"), "jedan euro");
        assert_eq!(words("5 €"), "pet eura");
        assert_eq!(words("4 EUR"), "četiri eura");
        assert_eq!(words("$5"), "pet dolara");
        assert_eq!(words("5%"), "pet posto");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "četrnaest i trideset");
        assert_eq!(words("5 prosinac"), "peti prosinac");
        assert_eq!(words("5. prosinca"), "petog prosinca");
        assert_eq!(words("3. svibnja"), "trećeg svibnja");
        assert_eq!(words("31. srpnja"), "trideset prvog srpnja");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("npr. i tel. x"), "na primjer i telefon x");
        assert_eq!(words("A & B"), "A i B");
        assert_eq!(words("a=b"), "a jednako b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Bok [pause 1s] svijete", Lang::Hr).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}", "n.p.r.", "tel."] {
            let _ = top(text, Lang::Hr);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Hr).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Hr).is_err());
    }
}

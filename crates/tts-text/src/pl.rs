//! Polish text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Pl`](crate::Lang::Pl), written from Polish orthography
//! (cardinals with the three plural forms of `tysiąc`/`milion`/`miliard`, genitive dates, feminine
//! clock hours), not from another project's code. Structure and limits follow `hu.rs` and `de.rs`.
//!
//! Covered: cardinals up to 12 digits in the nominative (`1234` → `tysiąc dwieście trzydzieści
//! cztery`, `2026` → `dwa tysiące dwadzieścia sześć`), negatives (`minus`), the decimal comma
//! (`3,5` → `trzy przecinek pięć`), digit groups separated by a dot, a space or a no-break space,
//! percent, `zł`/`€`/`$` after a number with the count-dependent noun (`1 zł` → `jeden złoty`, `5 zł`
//! → `pięć złotych`), clock times (`14:30` → `czternasta trzydzieści`), a day before a genitive month
//! as a genitive ordinal (`5 grudnia` → `piątego grudnia`, `21 maja` → `dwudziestego pierwszego
//! maja`), a few common abbreviations, symbols and the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1), declension of numbers after prepositions,
//! ordinal years, `5.`-style ordinals, a currency symbol before a number (always the genitive plural
//! form), and measurement units. Hostile input never panics: every index is a `get()`, every number
//! is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["zero", "jeden", "dwa", "trzy", "cztery", "pięć", "sześć", "siedem", "osiem", "dziewięć"];
const TEENS: [&str; 10] =
    ["dziesięć", "jedenaście", "dwanaście", "trzynaście", "czternaście", "piętnaście", "szesnaście", "siedemnaście", "osiemnaście", "dziewiętnaście"];
const TENS: [&str; 10] =
    ["", "", "dwadzieścia", "trzydzieści", "czterdzieści", "pięćdziesiąt", "sześćdziesiąt", "siedemdziesiąt", "osiemdziesiąt", "dziewięćdziesiąt"];
const HUNDREDS: [&str; 10] = ["", "sto", "dwieście", "trzysta", "czterysta", "pięćset", "sześćset", "siedemset", "osiemset", "dziewięćset"];
/// Genitive neuter ordinals of the days (`piątego`), 0..=19, then the tens.
const DAY_SMALL: [&str; 20] = [
    "zerowego",
    "pierwszego",
    "drugiego",
    "trzeciego",
    "czwartego",
    "piątego",
    "szóstego",
    "siódmego",
    "ósmego",
    "dziewiątego",
    "dziesiątego",
    "jedenastego",
    "dwunastego",
    "trzynastego",
    "czternastego",
    "piętnastego",
    "szesnastego",
    "siedemnastego",
    "osiemnastego",
    "dziewiętnastego",
];
/// Feminine nominative ordinals of the hours (`czternasta`), 0..=19.
const HOUR_SMALL: [&str; 20] = [
    "zerowa",
    "pierwsza",
    "druga",
    "trzecia",
    "czwarta",
    "piąta",
    "szósta",
    "siódma",
    "ósma",
    "dziewiąta",
    "dziesiąta",
    "jedenasta",
    "dwunasta",
    "trzynasta",
    "czternasta",
    "piętnasta",
    "szesnasta",
    "siedemnasta",
    "osiemnasta",
    "dziewiętnasta",
];
const MONTHS: [&str; 12] =
    ["stycznia", "lutego", "marca", "kwietnia", "maja", "czerwca", "lipca", "sierpnia", "września", "października", "listopada", "grudnia"];
const ABBREVIATIONS: [(&str, &str); 9] = [
    ("np", "na przykład"),
    ("itd", "i tak dalej"),
    ("itp", "i tym podobne"),
    ("tzn", "to znaczy"),
    ("tzw", "tak zwany"),
    ("dr", "doktor"),
    ("ul", "ulica"),
    ("nr", "numer"),
    ("godz", "godzina"),
];

/// Normalizes a Polish script into [`Token`]s.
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
        '&' => "i",
        '+' => "plus",
        '@' => "małpa",
        '#' => "kratka",
        '/' => "ukośnik",
        '=' => "równa się",
        _ => "",
    }
}

/// The currency noun for a count (`None` = a fraction, genitive singular): `euro` never changes.
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    let form = plural_form(value);
    match (c, form) {
        ('$', Plural::One) => "dolar",
        ('$', Plural::Few) => "dolary",
        ('$', Plural::Many) => "dolarów",
        ('$', Plural::Fraction) => "dolara",
        ('z', Plural::One) => "złoty",
        ('z', Plural::Few) => "złote",
        ('z', Plural::Many) => "złotych",
        ('z', Plural::Fraction) => "złotego",
        _ => "euro",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plural {
    One,
    Few,
    Many,
    Fraction,
}

/// The Polish plural class of a count: 1, 2–4 (not 12–14), the rest; `None` for a fraction.
fn plural_form(value: Option<u64>) -> Plural {
    match value {
        None => Plural::Fraction,
        Some(1) => Plural::One,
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
        words.push("przecinek".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, None, rest, int_end + 1 + frac_len));
    }
    // a day before a genitive month: `5 grudnia` → piątego grudnia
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

fn after_is_boundary(after: &str) -> bool {
    !after.chars().next().is_some_and(char::is_alphanumeric)
}

/// Percent and currency words right after a number (`50%`, `5 €`, `5 zł`); `value` picks the noun form.
fn finish_suffix(mut words: Vec<String>, value: Option<u64>, rest: &str, used: usize) -> (Vec<String>, usize) {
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
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('z') if trimmed.starts_with("zł") && after_is_boundary(trimmed.get("zł".len()..).unwrap_or("")) => {
            words.push(currency_word('z', value).into());
            return (words, used + take + "zł".len());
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
    let mut words = vec![hour_word(h)];
    if m > 0 {
        words.push(below_hundred(m));
    } else if h == 0 {
        words = vec!["północ".into()];
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// The plural noun for a thousands/millions/billions group: `tysiąc`, `tysiące`, `tysięcy`.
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
        return vec!["zero".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        if billions > 1 {
            words.extend(below_thousand(billions));
        }
        words.push(group_noun(billions, "miliard", "miliardy", "miliardów"));
    }
    if millions > 0 {
        if millions > 1 {
            words.extend(below_thousand(millions));
        }
        words.push(group_noun(millions, "milion", "miliony", "milionów"));
    }
    if thousands > 0 {
        if thousands > 1 {
            words.extend(below_thousand(thousands));
        }
        words.push(group_noun(thousands, "tysiąc", "tysiące", "tysięcy"));
    }
    if low > 0 {
        words.extend(below_thousand(low));
    }
    words
}

/// 1..=999 as separate words (`dwieście trzydzieści cztery`).
fn below_thousand(n: u64) -> Vec<String> {
    let mut v = Vec::new();
    let h = usize::try_from(n / 100).unwrap_or(0);
    let r = n % 100;
    if h > 0 {
        v.push(HUNDREDS.get(h).copied().unwrap_or("").to_string());
    }
    if r > 0 {
        v.extend(below_hundred_words(r));
    }
    v
}

/// 1..=99 as separate words (`dwadzieścia sześć`).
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

/// 0..=99 as one phrase (`trzydzieści`, `zero pięć` for a minute below ten).
fn below_hundred(n: u64) -> String {
    if n == 0 {
        return "zero".into();
    }
    let p = below_hundred_words(n).join(" ");
    if n < 10 { format!("zero {p}") } else { p }
}

/// The feminine ordinal hour (`czternasta`, `dwudziesta pierwsza`), 0..=23.
fn hour_word(h: u64) -> String {
    let h = usize::try_from(h).unwrap_or(0);
    if h < 20 {
        HOUR_SMALL.get(h).copied().unwrap_or("").to_string()
    } else {
        let last = HOUR_SMALL.get(h - 20).copied().unwrap_or("");
        if h == 20 { "dwudziesta".to_string() } else { format!("dwudziesta {last}") }
    }
}

/// A day 1..=31 as genitive ordinal words (`piątego`, `dwudziestego pierwszego`, `trzydziestego`).
fn day_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    if n < 20 {
        vec![DAY_SMALL.get(n).copied().unwrap_or("").to_string()]
    } else {
        let mut v = vec![if n < 30 { "dwudziestego" } else { "trzydziestego" }.to_string()];
        if n % 10 > 0 {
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
        top(text, Lang::Pl)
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
        assert_eq!(words("0"), "zero");
        assert_eq!(words("1"), "jeden");
        assert_eq!(words("13"), "trzynaście");
        assert_eq!(words("21"), "dwadzieścia jeden");
        assert_eq!(words("99"), "dziewięćdziesiąt dziewięć");
        assert_eq!(words("100"), "sto");
        assert_eq!(words("205"), "dwieście pięć");
        assert_eq!(words("1234"), "tysiąc dwieście trzydzieści cztery");
        assert_eq!(words("2026"), "dwa tysiące dwadzieścia sześć");
        assert_eq!(words("5000"), "pięć tysięcy");
        assert_eq!(words("12000"), "dwanaście tysięcy");
        assert_eq!(words("22000"), "dwadzieścia dwa tysiące");
    }

    #[test]
    fn millions_use_their_plural_forms() {
        assert_eq!(words("1.000.000"), "milion");
        assert_eq!(words("2.300.000"), "dwa miliony trzysta tysięcy");
        assert_eq!(words("5.000.000"), "pięć milionów");
        assert_eq!(words("3.000.000.000"), "trzy miliardy");
    }

    #[test]
    fn decimals_percent_money_negative() {
        assert_eq!(words("3,5"), "trzy przecinek pięć");
        assert_eq!(words("0,25"), "zero przecinek dwa pięć");
        assert_eq!(words("50%"), "pięćdziesiąt procent");
        assert_eq!(words("1 zł"), "jeden złoty");
        assert_eq!(words("3 zł"), "trzy złote");
        assert_eq!(words("5 zł"), "pięć złotych");
        assert_eq!(words("22 zł"), "dwadzieścia dwa złote");
        assert_eq!(words("12 zł"), "dwanaście złotych");
        assert_eq!(words("5 €"), "pięć euro");
        assert_eq!(words("2 $"), "dwa dolary");
        assert_eq!(words("-7"), "minus siedem");
    }

    #[test]
    fn clock_times() {
        assert_eq!(words("14:30"), "czternasta trzydzieści");
        assert_eq!(words("9:05"), "dziewiąta zero pięć");
        assert_eq!(words("21:00"), "dwudziesta pierwsza");
        assert_eq!(words("0:00"), "północ");
    }

    #[test]
    fn days_before_a_month_are_genitive_ordinals() {
        assert_eq!(words("5 grudnia"), "piątego grudnia");
        assert_eq!(words("1 maja"), "pierwszego maja");
        assert_eq!(words("21 maja"), "dwudziestego pierwszego maja");
        assert_eq!(words("30 listopada"), "trzydziestego listopada");
        assert_eq!(words("5 grudnia 2026"), "piątego grudnia dwa tysiące dwadzieścia sześć");
        assert_eq!(words("5 osób"), "pięć osób");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("np. 5 i itd."), "na przykład pięć i i tak dalej");
        assert_eq!(words("a & b"), "a i b");
    }

    #[test]
    fn pauses_and_sentence_ends() {
        let t = top("Cześć. [pause 1s] Świat!", Lang::Pl).expect("normalizes");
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
            "5 z",
            "5 zł",
            "99 grudnia",
            "0 maja",
        ] {
            let _ = top(s, Lang::Pl).expect("never errors below the size limit");
        }
        assert!(top(&"x".repeat(MAX_INPUT + 1), Lang::Pl).is_err());
    }

    #[test]
    fn over_long_numbers_are_read_digit_by_digit() {
        assert_eq!(words("1234567890123"), "jeden dwa trzy cztery pięć sześć siedem osiem dziewięć zero jeden dwa trzy");
    }
}

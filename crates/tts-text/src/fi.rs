//! Finnish text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Fi`](crate::Lang::Fi), written from Finnish
//! orthography (compound number words such as `kaksikymmentäkuusi`, the partitive after a number
//! as in `viisi euroa`, ordinal dates before a partitive month), not from another project's code.
//! Structure and limits follow `hu.rs`, `de.rs` and `da.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `tuhat kaksisataakolmekymmentäneljä`, `2026` →
//! `kaksituhatta kaksikymmentäkuusi`), negatives (`miinus`), the decimal comma (`3,5` → `kolme
//! pilkku viisi`), digit groups separated by a dot, a space or a no-break space, percent, `€`/`$`
//! after a number with the singular for exactly 1 and the partitive otherwise (`1 €` → `yksi
//! euro`, `5 €` → `viisi euroa`, `5 %` → `viisi prosenttia`), clock times (`14:30` →
//! `neljätoista kolmekymmentä`), a day before a partitive month, with or without the dot, as an
//! ordinal (`5. joulukuuta` → `viides joulukuuta`), a few common abbreviations, symbols and the
//! `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the inflection of numbers
//! and ordinals in other cases than the nominative, other `5.`-style ordinals, ordinal years, a
//! currency symbol before a number (always the partitive), and measurement units. Hostile input
//! never panics: every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["nolla", "yksi", "kaksi", "kolme", "neljä", "viisi", "kuusi", "seitsemän", "kahdeksan", "yhdeksän"];
/// 10..=19 (`yksitoista` = unit + `toista`; 10 is `kymmenen`).
const TEENS: [&str; 10] = [
    "kymmenen",
    "yksitoista",
    "kaksitoista",
    "kolmetoista",
    "neljätoista",
    "viisitoista",
    "kuusitoista",
    "seitsemäntoista",
    "kahdeksantoista",
    "yhdeksäntoista",
];
const TENS: [&str; 10] =
    ["", "", "kaksikymmentä", "kolmekymmentä", "neljäkymmentä", "viisikymmentä", "kuusikymmentä", "seitsemänkymmentä", "kahdeksankymmentä", "yhdeksänkymmentä"];
/// Nominative ordinals of the days (`viides`), 0..=20.
const DAY_SMALL: [&str; 21] = [
    "nollas",
    "ensimmäinen",
    "toinen",
    "kolmas",
    "neljäs",
    "viides",
    "kuudes",
    "seitsemäs",
    "kahdeksas",
    "yhdeksäs",
    "kymmenes",
    "yhdestoista",
    "kahdestoista",
    "kolmastoista",
    "neljästoista",
    "viidestoista",
    "kuudestoista",
    "seitsemästoista",
    "kahdeksastoista",
    "yhdeksästoista",
    "kahdeskymmenes",
];
/// The ordinal of a unit inside a compound day (`kahdeskymmenes` + `ensimmäinen`).
const DAY_TAIL: [&str; 10] = ["", "ensimmäinen", "toinen", "kolmas", "neljäs", "viides", "kuudes", "seitsemäs", "kahdeksas", "yhdeksäs"];
const MONTHS: [&str; 12] = [
    "tammikuuta",
    "helmikuuta",
    "maaliskuuta",
    "huhtikuuta",
    "toukokuuta",
    "kesäkuuta",
    "heinäkuuta",
    "elokuuta",
    "syyskuuta",
    "lokakuuta",
    "marraskuuta",
    "joulukuuta",
];
const ABBREVIATIONS: [(&str, &str); 8] = [
    ("esim", "esimerkiksi"),
    ("jne", "ja niin edelleen"),
    ("ym", "ynnä muuta"),
    ("yms", "ynnä muuta sellaista"),
    ("mm", "muun muassa"),
    ("klo", "kello"),
    ("puh", "puhelin"),
    ("ks", "katso"),
];

/// Normalizes a Finnish script into [`Token`]s.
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
                    out.push(Token::Word("miinus".into()));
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
        '&' => "ja",
        '+' => "plus",
        '@' => "ät-merkki",
        '#' => "risuaita",
        '/' => "vinoviiva",
        '=' => "yhtä kuin",
        _ => "",
    }
}

/// The currency noun for a count: singular for exactly 1, the partitive otherwise (`None` = a fraction).
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    match (c, value) {
        ('$', Some(1)) => "dollari",
        ('$', _) => "dollaria",
        (_, Some(1)) => "euro",
        _ => "euroa",
    }
}

/// `prosentti` for exactly 1, `prosenttia` otherwise.
fn percent_word(value: Option<u64>) -> &'static str {
    if value == Some(1) { "prosentti" } else { "prosenttia" }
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
        words.push("pilkku".into());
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
            words.push(percent_word(value).into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            words.push(currency_word(c, value).into());
            return (words, used + take + c.len_utf8());
        }
        Some('E' | 'e') => {
            let name = read_word(trimmed).0;
            if matches!(name.to_lowercase().as_str(), "eur" | "euro" | "euroa") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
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
    let mut words = below_hundred_word(h);
    if words.is_empty() {
        words.push("nolla".into());
    }
    if m > 0 {
        if m < 10 {
            words.push("nolla".into());
        }
        words.extend(below_hundred_word(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits): each group is its own words, below 1000 one compound word.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["nolla".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        words.extend(group(billions, "miljardi", "miljardia"));
    }
    if millions > 0 {
        words.extend(group(millions, "miljoona", "miljoonaa"));
    }
    if thousands > 0 {
        if thousands > 1 {
            // `kaksituhatta`: the thousand word is partitive after a count
            let mut head = below_thousand(thousands);
            head.push(String::new());
            let compound: String = head.concat();
            words.push(format!("{compound}tuhatta"));
        } else {
            words.push("tuhat".into());
        }
    }
    if low > 0 {
        words.extend(below_thousand(low));
    }
    words
}

/// A millions/billions group: `miljoona`, `kaksi miljoonaa` (the noun after a count is partitive).
fn group(n: u64, one: &str, many: &str) -> Vec<String> {
    if n == 1 {
        vec![one.into()]
    } else {
        let mut v = below_thousand(n);
        v.push(many.into());
        v
    }
}

/// 1..=999 as one compound word (`kaksisataakolmekymmentäneljä`, `sata`).
fn below_thousand(n: u64) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let r = n % 100;
    let mut word = String::new();
    match h {
        0 => {}
        1 => word.push_str("sata"),
        _ => {
            word.push_str(UNITS.get(h).copied().unwrap_or(""));
            word.push_str("sataa");
        }
    }
    for w in below_hundred_word(r) {
        word.push_str(&w);
    }
    vec![word]
}

/// 1..=99 as one word (`kaksikymmentäkuusi`); empty for 0.
fn below_hundred_word(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    match n {
        0 => vec![],
        1..=9 => vec![UNITS.get(n).copied().unwrap_or("").to_string()],
        10..=19 => vec![TEENS.get(n - 10).copied().unwrap_or("").to_string()],
        _ => {
            let tens = TENS.get(n / 10).copied().unwrap_or("");
            let unit = if n % 10 > 0 { UNITS.get(n % 10).copied().unwrap_or("") } else { "" };
            vec![format!("{tens}{unit}")]
        }
    }
}

/// A day 1..=31 as ordinal words (`viides`, `kahdeskymmenesensimmäinen`, `kolmaskymmenes`).
fn day_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    let word = match n {
        0..=20 => DAY_SMALL.get(n).copied().unwrap_or("").to_string(),
        21..=29 => format!("kahdeskymmenes{}", DAY_TAIL.get(n - 20).copied().unwrap_or("")),
        30 => "kolmaskymmenes".to_string(),
        _ => "kolmaskymmenesensimmäinen".to_string(),
    };
    vec![word]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Fi)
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
        assert_eq!(words("0"), "nolla");
        assert_eq!(words("1"), "yksi");
        assert_eq!(words("13"), "kolmetoista");
        assert_eq!(words("21"), "kaksikymmentäyksi");
        assert_eq!(words("99"), "yhdeksänkymmentäyhdeksän");
        assert_eq!(words("100"), "sata");
        assert_eq!(words("200"), "kaksisataa");
        assert_eq!(words("1000"), "tuhat");
        assert_eq!(words("1234"), "tuhat kaksisataakolmekymmentäneljä");
        assert_eq!(words("2026"), "kaksituhatta kaksikymmentäkuusi");
        assert_eq!(words("22000"), "kaksikymmentäkaksituhatta");
    }

    #[test]
    fn millions_and_billions() {
        assert_eq!(words("1.000.000"), "miljoona");
        assert_eq!(words("2.300.000"), "kaksi miljoonaa kolmesataatuhatta");
        assert_eq!(words("1.000.000.000"), "miljardi");
        assert_eq!(words("3.000.000.000"), "kolme miljardia");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "miinus viisi");
        assert_eq!(words("3,5"), "kolme pilkku viisi");
        assert_eq!(words("0,25"), "nolla pilkku kaksi viisi");
    }

    #[test]
    fn money_and_percent_take_the_partitive() {
        assert_eq!(words("1 €"), "yksi euro");
        assert_eq!(words("5 €"), "viisi euroa");
        assert_eq!(words("5 EUR"), "viisi euroa");
        assert_eq!(words("$5"), "viisi dollaria");
        assert_eq!(words("1%"), "yksi prosentti");
        assert_eq!(words("50 %"), "viisikymmentä prosenttia");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "neljätoista kolmekymmentä");
        assert_eq!(words("9:05"), "yhdeksän nolla viisi");
        assert_eq!(words("0:00"), "nolla");
        assert_eq!(words("5 joulukuuta"), "viides joulukuuta");
        assert_eq!(words("5. joulukuuta"), "viides joulukuuta");
        assert_eq!(words("22 toukokuuta"), "kahdeskymmenestoinen toukokuuta");
        assert_eq!(words("30 kesäkuuta"), "kolmaskymmenes kesäkuuta");
        assert_eq!(words("31 heinäkuuta"), "kolmaskymmenesensimmäinen heinäkuuta");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("jne. ja klo. x"), "ja niin edelleen ja kello x");
        assert_eq!(words("A & B"), "A ja B");
        assert_eq!(words("a=b"), "a yhtä kuin b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Hei [pause 1s] maailma", Lang::Fi).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}"] {
            let _ = top(text, Lang::Fi);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Fi).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Fi).is_err());
    }
}

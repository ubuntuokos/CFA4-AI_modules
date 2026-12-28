//! Greek text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::El`](crate::Lang::El), written from Greek
//! orthography (neuter cardinals, the feminine `μία`/`τρεις`/`τέσσερις` and `-κόσιες` before
//! `χιλιάδες`, `εκατόν` before more words, genitive months), not from another project's code.
//! Structure and limits follow `hu.rs`, `de.rs` and `fi.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `χίλια διακόσια τριάντα τέσσερα`, `2026` → `δύο
//! χιλιάδες είκοσι έξι`), negatives (`μείον`), the decimal comma (`3,5` → `τρία κόμμα πέντε`),
//! digit groups separated by a dot, a space or a no-break space, percent (`5%` → `πέντε τοις
//! εκατό`), `€`/`$`/`EUR` after a number (`5 €` → `πέντε ευρώ`), clock times (`14:30` →
//! `δεκατέσσερις και τριάντα`), a day before a genitive month, with or without the dot (`5
//! Δεκεμβρίου` → `πέντε Δεκεμβρίου`, `1 Μαΐου` → `πρώτη Μαΐου`), a few common abbreviations,
//! symbols and the `[pause 1s]` markers.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the declension of numbers
//! and `ένα`/`μία`/`ένας` before nouns, ordinals, ordinal years, a currency symbol before a number
//! (always the plural form), and measurement units. Hostile input never panics: every index is a
//! `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["μηδέν", "ένα", "δύο", "τρία", "τέσσερα", "πέντε", "έξι", "επτά", "οκτώ", "εννέα"];
const TEENS: [&str; 10] = ["δέκα", "έντεκα", "δώδεκα", "δεκατρία", "δεκατέσσερα", "δεκαπέντε", "δεκαέξι", "δεκαεπτά", "δεκαοκτώ", "δεκαεννέα"];
const TENS: [&str; 10] = ["", "", "είκοσι", "τριάντα", "σαράντα", "πενήντα", "εξήντα", "εβδομήντα", "ογδόντα", "ενενήντα"];
/// The neuter hundreds 200..=900 (`διακόσια`); 100 is `εκατό`/`εκατόν`.
const HUNDREDS: [&str; 10] = ["", "εκατό", "διακόσια", "τριακόσια", "τετρακόσια", "πεντακόσια", "εξακόσια", "επτακόσια", "οκτακόσια", "εννιακόσια"];
const MONTHS: [&str; 12] =
    ["ιανουαρίου", "φεβρουαρίου", "μαρτίου", "απριλίου", "μαΐου", "ιουνίου", "ιουλίου", "αυγούστου", "σεπτεμβρίου", "οκτωβρίου", "νοεμβρίου", "δεκεμβρίου"];
const ABBREVIATIONS: [(&str, &str); 4] = [("κλπ", "και λοιπά"), ("τηλ", "τηλέφωνο"), ("αρ", "αριθμός"), ("σελ", "σελίδα")];

/// Normalizes a Greek script into [`Token`]s.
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
                    out.push(Token::Word("μείον".into()));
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
                out.push(Token::Word("τοις".into()));
                out.push(Token::Word("εκατό".into()));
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
        '&' => "και",
        '+' => "συν",
        '@' => "παπάκι",
        '#' => "δίεση",
        '/' => "κάθετος",
        '=' => "ίσον",
        _ => "",
    }
}

/// The currency noun for a count: `ευρώ` never changes, the dollar has a singular and a plural.
fn currency_word(c: char, value: Option<u64>) -> &'static str {
    match (c, value) {
        ('$', Some(1)) => "δολάριο",
        ('$', _) => "δολάρια",
        _ => "ευρώ",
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
        words.push("κόμμα".into());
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
            words.extend(["τοις".to_string(), "εκατό".to_string()]);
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
    // the hour is feminine (`δεκατέσσερις`), the minutes are neuter; `και` joins them
    let mut words = cardinal_words(h);
    feminize(&mut words);
    if m > 0 {
        words.push("και".into());
        words.extend(cardinal_words(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// The feminine forms of the words before `χιλιάδες` or an hour: `μία`, `τρεις`, `τέσσερις`, `-κόσιες`.
fn feminize(words: &mut [String]) {
    for w in words {
        let f = match w.as_str() {
            "ένα" => "μία".to_string(),
            "τρία" => "τρεις".to_string(),
            "τέσσερα" => "τέσσερις".to_string(),
            "δεκατρία" => "δεκατρείς".to_string(),
            "δεκατέσσερα" => "δεκατέσσερις".to_string(),
            other => match other.strip_suffix("κόσια") {
                Some(stem) => format!("{stem}κόσιες"),
                None => continue,
            },
        };
        *w = f;
    }
}

/// Spoken words for `n` (≤ 12 digits), neuter, each word separate.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["μηδέν".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        words.extend(group(billions, "δισεκατομμύριο", "δισεκατομμύρια"));
    }
    if millions > 0 {
        words.extend(group(millions, "εκατομμύριο", "εκατομμύρια"));
    }
    if thousands > 0 {
        if thousands == 1 {
            words.push("χίλια".into());
        } else {
            let mut head = below_thousand(thousands);
            feminize(&mut head);
            words.extend(head);
            words.push("χιλιάδες".into());
        }
    }
    if low > 0 {
        words.extend(below_thousand(low));
    }
    words
}

/// A millions/billions group: `ένα εκατομμύριο`, `δύο εκατομμύρια`.
fn group(n: u64, one: &str, many: &str) -> Vec<String> {
    let mut v = below_thousand(n);
    v.push(if n == 1 { one } else { many }.into());
    v
}

/// 1..=999 as separate words (`διακόσια είκοσι τρία`); 100 is `εκατόν` before more words.
fn below_thousand(n: u64) -> Vec<String> {
    let h = usize::try_from(n / 100).unwrap_or(0);
    let r = n % 100;
    let mut v = Vec::new();
    match h {
        0 => {}
        1 if r > 0 => v.push("εκατόν".to_string()),
        _ => v.push(HUNDREDS.get(h).copied().unwrap_or("").to_string()),
    }
    v.extend(below_hundred_words(r));
    v
}

/// 1..=99 as separate words (`είκοσι έξι`); empty for 0.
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

/// A day 1..=31: `πρώτη` for the first, the neuter cardinal otherwise.
fn day_words(n: u64) -> Vec<String> {
    if n == 1 { vec!["πρώτη".to_string()] } else { cardinal_words(n) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::El)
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
        assert_eq!(words("0"), "μηδέν");
        assert_eq!(words("1"), "ένα");
        assert_eq!(words("13"), "δεκατρία");
        assert_eq!(words("21"), "είκοσι ένα");
        assert_eq!(words("99"), "ενενήντα εννέα");
        assert_eq!(words("100"), "εκατό");
        assert_eq!(words("123"), "εκατόν είκοσι τρία");
        assert_eq!(words("200"), "διακόσια");
        assert_eq!(words("1000"), "χίλια");
        assert_eq!(words("1234"), "χίλια διακόσια τριάντα τέσσερα");
        assert_eq!(words("2026"), "δύο χιλιάδες είκοσι έξι");
    }

    #[test]
    fn thousands_take_the_feminine() {
        assert_eq!(words("3000"), "τρεις χιλιάδες");
        assert_eq!(words("4000"), "τέσσερις χιλιάδες");
        assert_eq!(words("21000"), "είκοσι μία χιλιάδες");
        assert_eq!(words("200000"), "διακόσιες χιλιάδες");
        assert_eq!(words("13000"), "δεκατρείς χιλιάδες");
    }

    #[test]
    fn millions_and_billions() {
        assert_eq!(words("1.000.000"), "ένα εκατομμύριο");
        assert_eq!(words("2.300.000"), "δύο εκατομμύρια τριακόσιες χιλιάδες");
        assert_eq!(words("1.000.000.000"), "ένα δισεκατομμύριο");
        assert_eq!(words("3.000.000.000"), "τρία δισεκατομμύρια");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "μείον πέντε");
        assert_eq!(words("3,5"), "τρία κόμμα πέντε");
        assert_eq!(words("0,25"), "μηδέν κόμμα δύο πέντε");
    }

    #[test]
    fn money_and_percent() {
        assert_eq!(words("5 €"), "πέντε ευρώ");
        assert_eq!(words("5 EUR"), "πέντε ευρώ");
        assert_eq!(words("$5"), "πέντε δολάρια");
        assert_eq!(words("1 $"), "ένα δολάριο");
        assert_eq!(words("5%"), "πέντε τοις εκατό");
        assert_eq!(words("50 %"), "πενήντα τοις εκατό");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "δεκατέσσερις και τριάντα");
        assert_eq!(words("9:05"), "εννέα και πέντε");
        assert_eq!(words("1:00"), "μία");
        assert_eq!(words("0:00"), "μηδέν");
        assert_eq!(words("5 Δεκεμβρίου"), "πέντε Δεκεμβρίου");
        assert_eq!(words("5. Δεκεμβρίου"), "πέντε Δεκεμβρίου");
        assert_eq!(words("1 Μαΐου"), "πρώτη Μαΐου");
        assert_eq!(words("21 Ιουνίου"), "είκοσι ένα Ιουνίου");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("κλπ. και τηλ. x"), "και λοιπά και τηλέφωνο x");
        assert_eq!(words("A & B"), "A και B");
        assert_eq!(words("a=b"), "a ίσον b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("Γεια [pause 1s] κόσμε", Lang::El).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}"] {
            let _ = top(text, Lang::El);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::El).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::El).is_err());
    }
}

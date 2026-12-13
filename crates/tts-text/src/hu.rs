//! Hungarian text normalization (NY-2, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Hu`](crate::Lang::Hu): the English rules in
//! `normalize.rs` hard-code English words, so Hungarian has its own pass. Clean-room: the
//! rules come from Hungarian orthography (the number-word rules of AkH. 12 and the usual
//! date, time and ordinal forms), not from another project's code.
//!
//! Covered: cardinals up to 12 digits (`1234` → `ezerkétszázharmincnégy` as group words),
//! negatives (`mínusz`), decimal commas (`3,5` → `három egész öt tized`), digit groups
//! separated by a space, a no-break space or a dot (`12 345`), percent, `Ft`/`€`/`$`,
//! clock times (`14:30`), ordinals (`5. fejezet`), dates (`2026. december 5.` → day as
//! `ötödike`), a few common abbreviations, symbols and the `[pause 1s]` markers.
//!
//! Not covered yet (the next step of NY-2, G2P): the phoneme step for Hungarian, suffixed
//! numbers (`5-én`, `10-es`), and measurement units other than the ones above.
//! Hostile input never panics: every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;
const MAX_FRACTION_DIGITS: usize = 3;

const UNITS: [&str; 10] = ["nulla", "egy", "kettő", "három", "négy", "öt", "hat", "hét", "nyolc", "kilenc"];
const TENS: [&str; 10] = ["", "tíz", "húsz", "harminc", "negyven", "ötven", "hatvan", "hetven", "nyolcvan", "kilencven"];
const SCALES: [&str; 4] = ["", "ezer", "millió", "milliárd"];
const MONTHS: [&str; 12] =
    ["január", "február", "március", "április", "május", "június", "július", "augusztus", "szeptember", "október", "november", "december"];
const ABBREVIATIONS: [(&str, &str); 6] =
    [("pl", "például"), ("stb", "és a többi"), ("kb", "körülbelül"), ("dr", "doktor"), ("ún", "úgynevezett"), ("ill", "illetve")];

/// Normalizes a Hungarian script into [`Token`]s.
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
                    out.push(Token::Word("mínusz".into()));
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
                        out.push(Token::Word(currency_word(c).into()));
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
                // A run of terminators is one sentence end; `?` beats `!` beats `.`.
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
                out.push(Token::Word("százalék".into()));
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
        '&' => "és",
        '+' => "plusz",
        '@' => "kukac",
        '#' => "kettőskereszt",
        '/' => "per",
        '=' => "egyenlő",
        _ => "",
    }
}

fn currency_word(c: char) -> &'static str {
    match c {
        '$' => "dollár",
        _ => "euró",
    }
}

// ---------------------------------------------------------------------- numbers

/// A number at the start of `rest` (digits first), as spoken words and the bytes it used.
/// `prev` is the lower-cased word before it, which tells a month day from an ordinal.
fn parse_number(rest: &str, prev: Option<String>) -> Option<(Vec<String>, usize)> {
    // clock time: 14:30
    if let Some(r) = parse_time(rest) {
        return Some(r);
    }
    let (digits, int_end) = read_digit_groups(rest)?;
    let mut words: Vec<String>;
    let mut used = int_end;
    let readable = digits.len() <= MAX_CARDINAL_DIGITS && !(digits.len() > 1 && digits.starts_with('0'));
    // decimal comma
    let after = rest.get(int_end..).unwrap_or("");
    if let Some(frac_part) = after.strip_prefix(',')
        && frac_part.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        let frac_len = frac_part.bytes().take_while(u8::is_ascii_digit).count();
        let frac = frac_part.get(..frac_len)?;
        words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
        words.push("egész".into());
        if frac_len <= MAX_FRACTION_DIGITS {
            words.extend(cardinal_words(frac.parse::<u64>().ok()?));
            words.push(["tized", "század", "ezred"].get(frac_len.checked_sub(1)?).copied()?.into());
        } else {
            words.extend(digit_words(frac));
        }
        used += 1 + frac_len;
        return Some(finish_suffix(words, rest, used));
    }
    // ordinal / date forms: `5.` before a lower-case word, a day after a month, a year before a month
    if readable && after.starts_with('.') {
        let value: u64 = digits.parse().ok()?;
        let tail = after.get(1..).unwrap_or("");
        let after_space = tail.trim_start_matches([' ', '\u{a0}']);
        let spaced = after_space.len() != tail.len();
        let next_word = read_word(after_space).0.to_lowercase();
        if prev.as_deref().is_some_and(is_month) && (1..=31).contains(&value) && !next_is_digit(after, 1) {
            return Some((vec![day_of_month_word(value)], int_end + 1));
        }
        if spaced && is_month(&next_word) {
            return Some((cardinal_words(value), int_end + 1));
        }
        if spaced && after_space.chars().next().is_some_and(char::is_lowercase) && value > 0 {
            return Some((vec![ordinal_word(value)], int_end + 1));
        }
    }
    words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, rest, used))
}

/// Percent and currency words right after a number (`50%`, `1500 Ft`, `5 €`).
fn finish_suffix(mut words: Vec<String>, rest: &str, used: usize) -> (Vec<String>, usize) {
    let after = rest.get(used..).unwrap_or("");
    let trimmed = after.trim_start_matches([' ', '\u{a0}']);
    let gap = after.len() - trimmed.len();
    let take = if gap > 1 { 0 } else { gap };
    let mut chars = trimmed.chars();
    match chars.next() {
        Some('%') => {
            words.push("százalék".into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$')) => {
            words.push(currency_word(c).into());
            return (words, used + take + c.len_utf8());
        }
        Some('F') if trimmed.starts_with("Ft") && !trimmed.chars().nth(2).is_some_and(char::is_alphanumeric) => {
            words.push("forint".into());
            return (words, used + take + 2);
        }
        _ => {}
    }
    (words, used)
}

/// The digits of an integer with optional 3-digit groups (space, no-break space, dot), and its byte length.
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
    words.push("óra".into());
    if m > 0 {
        words.extend(cardinal_words(m));
        words.push("perc".into());
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits), one word per three-digit group, most significant first.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["nulla".into()];
    }
    let mut groups: Vec<u64> = Vec::new();
    let mut rest = n;
    while rest > 0 {
        groups.push(rest % 1000);
        rest /= 1000;
    }
    let mut words = Vec::new();
    for (i, g) in groups.iter().enumerate().rev() {
        if *g == 0 {
            continue;
        }
        let scale = SCALES.get(i).copied().unwrap_or("");
        if i == 0 {
            words.push(group_word(*g, false));
        } else if i == 1 && *g == 1 {
            words.push("ezer".into());
        } else {
            words.push(format!("{}{scale}", group_word(*g, true)));
        }
    }
    words
}

/// One group of 1..=999. `scaled`: a thousand/million word follows, so 2 is `két`.
fn group_word(g: u64, scaled: bool) -> String {
    let h = (g / 100) as usize;
    let t = ((g % 100) / 10) as usize;
    let u = (g % 10) as usize;
    let mut s = String::new();
    match h {
        0 => {}
        1 => s.push_str("száz"),
        2 => s.push_str("kétszáz"),
        _ => {
            s.push_str(UNITS.get(h).copied().unwrap_or(""));
            s.push_str("száz");
        }
    }
    let unit = if u == 2 && scaled { "két" } else { UNITS.get(u).copied().unwrap_or("") };
    match t {
        0 => {
            if u > 0 {
                s.push_str(unit);
            }
        }
        1 => {
            s.push_str(if u == 0 { "tíz" } else { "tizen" });
            if u > 0 {
                s.push_str(unit);
            }
        }
        2 => {
            s.push_str(if u == 0 { "húsz" } else { "huszon" });
            if u > 0 {
                s.push_str(unit);
            }
        }
        _ => {
            s.push_str(TENS.get(t).copied().unwrap_or(""));
            if u > 0 {
                s.push_str(unit);
            }
        }
    }
    s
}

/// The ordinal word (`ötödik`) for 1..=999 999; larger values read as cardinals.
fn ordinal_word(n: u64) -> String {
    if n == 0 {
        return "nulladik".into();
    }
    if n >= 1_000_000 {
        return cardinal_words(n).join("");
    }
    let (high, low) = (n / 1000 * 1000, n % 1000);
    if low == 0 {
        let g = n / 1000;
        let prefix = if g == 1 { String::new() } else { group_word(g, true) };
        return format!("{prefix}ezredik");
    }
    let head = if high > 0 { cardinal_words(high).join("") } else { String::new() };
    format!("{head}{}", ordinal_below_thousand(low, high == 0))
}

/// Ordinal of 1..=999.
fn ordinal_below_thousand(n: u64, alone: bool) -> String {
    let (h, rest) = (n / 100, n % 100);
    let mut s = String::new();
    if h == 0 {
        return ordinal_below_hundred(rest, alone);
    }
    if rest == 0 {
        // 100, 200, ... → századik, kétszázadik, háromszázadik
        match h {
            1 => {}
            2 => s.push_str("két"),
            _ => s.push_str(UNITS.get(h as usize).copied().unwrap_or("")),
        }
        s.push_str("századik");
        return s;
    }
    if h > 0 {
        s.push_str(&group_word(h * 100, false));
    }
    s.push_str(&ordinal_below_hundred(rest, false));
    s
}

/// Ordinal of 1..=99. `alone`: nothing precedes it, so 1 and 2 are `első` and `második`.
fn ordinal_below_hundred(n: u64, alone: bool) -> String {
    const SIMPLE: [&str; 10] = ["nulladik", "első", "második", "harmadik", "negyedik", "ötödik", "hatodik", "hetedik", "nyolcadik", "kilencedik"];
    let (t, u) = ((n / 10) as usize, (n % 10) as usize);
    let simple = |u: usize| SIMPLE.get(u).copied().unwrap_or("");
    match (t, u) {
        (0, _) if alone => simple(u).into(),
        (0, _) => tail_ordinal(u).into(),
        (1, 0) => "tizedik".into(),
        (1, _) => format!("tizen{}", tail_ordinal(u)),
        (2, 0) => "huszadik".into(),
        (2, _) => format!("huszon{}", tail_ordinal(u)),
        (_, 0) => tens_ordinal(t).into(),
        _ => format!("{}{}", TENS.get(t).copied().unwrap_or(""), tail_ordinal(u)),
    }
}

/// The ordinal of a unit after a tens prefix (`egyedik`, `kettedik`; `első` is only used alone).
fn tail_ordinal(u: usize) -> &'static str {
    match u {
        1 => "egyedik",
        2 => "kettedik",
        3 => "harmadik",
        4 => "negyedik",
        5 => "ötödik",
        6 => "hatodik",
        7 => "hetedik",
        8 => "nyolcadik",
        9 => "kilencedik",
        _ => "",
    }
}

/// Ordinals of 30, 40, ... 90 (the ending follows vowel harmony).
fn tens_ordinal(t: usize) -> &'static str {
    match t {
        3 => "harmincadik",
        4 => "negyvenedik",
        5 => "ötvenedik",
        6 => "hatvanadik",
        7 => "hetvenedik",
        8 => "nyolcvanadik",
        9 => "kilencvenedik",
        _ => "",
    }
}

/// The day of a month as in dates: `elseje`, `másodika`, `ötödike`.
fn day_of_month_word(day: u64) -> String {
    if day == 1 {
        return "elseje".into();
    }
    let ordinal = ordinal_word(day);
    let stem = ordinal.strip_suffix("ik").unwrap_or(&ordinal);
    let back = stem.chars().rev().find(|c| "aáoóuúeéiíöőüű".contains(*c)).is_some_and(|c| "aáoóuú".contains(c));
    format!("{stem}{}", if back { "ika" } else { "ike" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str) -> String {
        let tokens = normalize(text).unwrap();
        let mut s = String::new();
        for t in tokens {
            if !s.is_empty() {
                s.push(' ');
            }
            match t {
                Token::Word(w) => s.push_str(&w),
                Token::Pause { millis } => s.push_str(&format!("[{millis}]")),
                Token::SentenceEnd => s.push('|'),
                Token::SentenceEndWith(c) => {
                    s.push('|');
                    s.push(c);
                }
                Token::Punct(c) => s.push(c),
            }
        }
        s
    }

    fn card(n: u64) -> String {
        cardinal_words(n).join(" ")
    }

    #[test]
    fn small_cardinals() {
        assert_eq!(card(0), "nulla");
        assert_eq!(card(1), "egy");
        assert_eq!(card(2), "kettő");
        assert_eq!(card(10), "tíz");
        assert_eq!(card(12), "tizenkettő");
        assert_eq!(card(20), "húsz");
        assert_eq!(card(22), "huszonkettő");
        assert_eq!(card(31), "harmincegy");
        assert_eq!(card(99), "kilencvenkilenc");
    }

    #[test]
    fn hundreds_and_thousands() {
        assert_eq!(card(100), "száz");
        assert_eq!(card(200), "kétszáz");
        assert_eq!(card(321), "háromszázhuszonegy");
        assert_eq!(card(1000), "ezer");
        assert_eq!(card(1001), "ezer egy");
        assert_eq!(card(2000), "kétezer");
        assert_eq!(card(12_000), "tizenkétezer");
        assert_eq!(card(2026), "kétezer huszonhat");
        assert_eq!(card(100_000), "százezer");
        assert_eq!(card(222_222), "kétszázhuszonkétezer kétszázhuszonkettő");
    }

    #[test]
    fn millions_and_billions() {
        assert_eq!(card(1_000_000), "egymillió");
        assert_eq!(card(2_000_000), "kétmillió");
        assert_eq!(card(1_200_000), "egymillió kétszázezer");
        assert_eq!(card(3_000_000_000), "hárommilliárd");
        assert_eq!(
            card(999_999_999_999),
            "kilencszázkilencvenkilencmilliárd kilencszázkilencvenkilencmillió kilencszázkilencvenkilencezer kilencszázkilencvenkilenc"
        );
    }

    #[test]
    fn plain_text_and_punctuation() {
        assert_eq!(say("Szia, világ!"), "Szia , világ |!");
        assert_eq!(say("őszi árvíztűrő tükörfúrógép"), "őszi árvíztűrő tükörfúrógép");
        assert_eq!(say("Mi ez?!"), "Mi ez |?");
    }

    #[test]
    fn numbers_in_text() {
        assert_eq!(say("Van 3 alma."), "Van három alma |");
        assert_eq!(say("12 345 ember"), "tizenkétezer háromszáznegyvenöt ember");
        assert_eq!(say("1.000.000 forint"), "egymillió forint");
        assert_eq!(say("-5 fok"), "mínusz öt fok");
        assert_eq!(say("a-5"), "a - öt");
    }

    #[test]
    fn decimals_use_a_comma() {
        assert_eq!(say("3,5"), "három egész öt tized");
        assert_eq!(say("0,25"), "nulla egész huszonöt század");
        assert_eq!(say("2,05"), "kettő egész öt század");
        assert_eq!(say("1,125"), "egy egész százhuszonöt ezred");
    }

    #[test]
    fn long_fractions_read_digit_by_digit() {
        assert_eq!(say("3,14159"), "három egész egy négy egy öt kilenc");
    }

    #[test]
    fn percent_and_currency() {
        assert_eq!(say("50%"), "ötven százalék");
        assert_eq!(say("50 %"), "ötven százalék");
        assert_eq!(say("1500 Ft"), "ezer ötszáz forint");
        assert_eq!(say("5 €"), "öt euró");
        assert_eq!(say("$10"), "tíz dollár");
        assert_eq!(say("100 Ftság"), "száz Ftság");
    }

    #[test]
    fn clock_times() {
        assert_eq!(say("14:30"), "tizennégy óra harminc perc");
        assert_eq!(say("9:05"), "kilenc óra öt perc");
        assert_eq!(say("20:00"), "húsz óra");
        assert_eq!(say("25:00"), "huszonöt : nulla nulla");
    }

    #[test]
    fn ordinals_before_lower_case_words() {
        assert_eq!(say("a 3. fejezet"), "a harmadik fejezet");
        assert_eq!(say("a 21. század"), "a huszonegyedik század");
        assert_eq!(say("a 12. hét"), "a tizenkettedik hét");
        assert_eq!(say("a 100. alkalom"), "a századik alkalom");
        assert_eq!(say("a 200. alkalom"), "a kétszázadik alkalom");
        assert_eq!(say("az 1000. nap"), "az ezredik nap");
        assert_eq!(say("a 30. nap"), "a harmincadik nap");
        assert_eq!(say("a 40. nap"), "a negyvenedik nap");
        assert_eq!(say("a 102. nap"), "a százkettedik nap");
        assert_eq!(say("a 2000. nap"), "a kétezredik nap");
        assert_eq!(say("a 2001. nap"), "a kétezeregyedik nap");
    }

    #[test]
    fn a_dot_before_a_capital_ends_the_sentence() {
        assert_eq!(say("Van 3. Aztán jön."), "Van három | Aztán jön |");
    }

    #[test]
    fn dates() {
        assert_eq!(say("2026. december 5."), "kétezer huszonhat december ötödike");
        assert_eq!(say("2026. május 1."), "kétezer huszonhat május elseje");
        assert_eq!(say("március 2."), "március másodika");
        assert_eq!(say("január 31."), "január harmincegyedike");
        assert_eq!(say("május 22."), "május huszonkettedike");
    }

    #[test]
    fn abbreviations_keep_their_dot() {
        assert_eq!(say("pl. alma"), "például alma");
        assert_eq!(say("Kovács dr. úr"), "Kovács doktor úr");
        assert_eq!(say("alma, körte stb."), "alma , körte és a többi");
    }

    #[test]
    fn symbols_and_pauses() {
        assert_eq!(say("a & b"), "a és b");
        assert_eq!(say("x + y"), "x plusz y");
        assert_eq!(say("a [pause 1s] b"), "a [1000] b");
    }

    #[test]
    fn zero_padded_and_huge_numbers_read_digit_by_digit() {
        assert_eq!(say("007"), "nulla nulla hét");
        assert_eq!(say("1234567890123"), "egy kettő három négy öt hat hét nyolc kilenc nulla egy kettő három");
    }

    #[test]
    fn day_word_harmony() {
        assert_eq!(day_of_month_word(2), "másodika");
        assert_eq!(day_of_month_word(5), "ötödike");
        assert_eq!(day_of_month_word(7), "hetedike");
        assert_eq!(day_of_month_word(8), "nyolcadika");
        assert_eq!(day_of_month_word(20), "huszadika");
    }

    #[test]
    fn too_long_input_is_an_error() {
        assert_eq!(normalize(&"a".repeat(MAX_INPUT + 1)), Err(NormalizeError::TooLong));
    }

    #[test]
    fn hostile_input_never_panics() {
        for input in [
            "",
            "-",
            "--5",
            "$",
            "€€€",
            "[",
            "[pause",
            "1,",
            ",5",
            "99:99",
            "1.",
            "1. ",
            "1 . 2",
            "..!?",
            "'",
            "a'",
            "ő'ő",
            "\u{a0}\u{a0}",
            "5 %%",
            "12 34",
            "1 2345",
            "999 999 999 999 999",
            "😀3,😀",
            "3.\u{a0}december",
        ] {
            assert!(std::panic::catch_unwind(|| normalize(input)).is_ok(), "{input:?}");
        }
        let mut s = String::new();
        for i in 0..5000 {
            s.push_str(&format!("{i}. {i},{i} {i}:{i} "));
        }
        assert!(normalize(&s).is_ok());
    }
}

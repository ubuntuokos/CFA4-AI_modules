//! Telugu text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Te`](crate::Lang::Te), written from Telugu
//! orthography (the Indian number scale: `వెయ్యి`, `లక్ష`, `కోటి`; the combining forms `నూట`,
//! `వందల`, `వేల`, `లక్షల`, `కోట్ల` before more words; the irregular tens), not from another
//! project's code. Structure and limits follow `hu.rs`, `de.rs` and `id.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `వెయ్యి రెండు వందల ముప్పై నాలుగు`, `2026` → `రెండు
//! వేల ఇరవై ఆరు`, `250000` → `రెండు లక్షల యాభై వేలు`), negatives (`మైనస్`), the decimal comma (`3,5` →
//! `మూడు పాయింట్ ఐదు`), digit groups separated by a dot, a space or a no-break space (three digits
//! each), percent (`5%` → `ఐదు శాతం`), `€`/`$`/`EUR` after a number (`5 €` → `ఐదు యూరో`, `5 $` → `ఐదు
//! డాలర్`), clock times (`14:30` → `పద్నాలుగు ముప్పై`), a few common abbreviations, symbols and the
//! `[pause 1s]` markers. Dates need no rule: `5 డిసెంబర్` is read word by word.
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1 handles it), the case endings of numbers
//! (`ఐదుకు`), ordinals (`ఐదవ`), the Indian digit grouping `1,00,000`, a currency symbol before a
//! number, and measurement units. Hostile input never panics: every index is a `get()`, every
//! number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["సున్న", "ఒకటి", "రెండు", "మూడు", "నాలుగు", "ఐదు", "ఆరు", "ఏడు", "ఎనిమిది", "తొమ్మిది"];
const TEENS: [&str; 10] = ["పది", "పదకొండు", "పన్నెండు", "పదమూడు", "పద్నాలుగు", "పదిహేను", "పదహారు", "పదిహేడు", "పద్దెనిమిది", "పంతొమ్మిది"];
const TENS: [&str; 10] = ["", "", "ఇరవై", "ముప్పై", "నలభై", "యాభై", "అరవై", "డెబ్బై", "ఎనభై", "తొంభై"];
const ABBREVIATIONS: [(&str, &str); 2] = [("ఉదా", "ఉదాహరణకు"), ("పు", "పుట")];

/// A scale word in its four forms: alone with a count of one, before more words with a count of
/// one, alone with a larger count, before more words with a larger count.
struct Scale {
    one: &'static str,
    one_more: &'static str,
    many: &'static str,
    many_more: &'static str,
}

const CRORE: Scale = Scale { one: "కోటి", one_more: "కోటి", many: "కోట్లు", many_more: "కోట్ల" };
const LAKH: Scale = Scale { one: "లక్ష", one_more: "లక్ష", many: "లక్షలు", many_more: "లక్షల" };
const THOUSAND: Scale = Scale { one: "వెయ్యి", one_more: "వెయ్యి", many: "వేలు", many_more: "వేల" };
const HUNDRED: Scale = Scale { one: "వంద", one_more: "నూట", many: "వందలు", many_more: "వందల" };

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
                    out.push(Token::Word("మైనస్".into()));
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
    text.get(..pos).and_then(|b| b.chars().next_back()).is_some_and(is_word_char)
}

/// The word token that directly precedes the cursor, if the last token is a word.
fn prev_word(out: &[Token]) -> Option<String> {
    match out.last() {
        Some(Token::Word(w)) => Some(w.to_lowercase()),
        _ => None,
    }
}

/// A letter, a digit, or a Telugu combining mark (vowel signs, the virama): Rust's `is_alphabetic`
/// does not count the marks, so a word such as `డిసెంబర్` would be cut at its virama.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\u{0C00}'..='\u{0C04}' | '\u{0C3E}'..='\u{0C4D}' | '\u{0C55}'..='\u{0C56}' | '\u{0C62}'..='\u{0C63}')
}

/// A word of letters (and inner apostrophes) and the bytes it used.
fn read_word(rest: &str) -> (String, usize) {
    let mut word = String::new();
    let mut used = 0usize;
    let mut chars = rest.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        let inner_apostrophe = matches!(ch, '\'' | '’') && !word.is_empty() && chars.peek().is_some_and(|(_, n)| is_word_char(*n));
        if is_word_char(ch) || inner_apostrophe {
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
        '&' => "మరియు",
        '+' => "ప్లస్",
        '@' => "ఎట్",
        '#' => "హ్యాష్",
        '/' => "స్లాష్",
        '=' => "సమానం",
        _ => "",
    }
}

/// The currency noun after a number (Telugu keeps it unchanged): `యూరో`, `డాలర్`.
fn currency_word(c: char, _value: Option<u64>) -> &'static str {
    if c == '$' { "డాలర్" } else { "యూరో" }
}

/// `శాతం` after any number.
fn percent_word(_value: Option<u64>) -> &'static str {
    "శాతం"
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
        words.push("పాయింట్".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, None, rest, int_end + 1 + frac_len));
    }
    let value = if readable { digits.parse::<u64>().ok() } else { None };
    let words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, value, rest, int_end))
}

fn after_is_boundary(after: &str) -> bool {
    !after.chars().next().is_some_and(is_word_char)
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
            if matches!(name.to_lowercase().as_str(), "eur" | "euro" | "యూరో") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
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

/// Spoken words for `n` (≤ 12 digits), each word separate, on the Indian scale (crore, lakh,
/// thousand, hundred).
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["సున్న".into()];
    }
    let mut words: Vec<String> = Vec::new();
    let mut rest = n;
    for (unit, scale) in [(10_000_000, &CRORE), (100_000, &LAKH), (1000, &THOUSAND), (100, &HUNDRED)] {
        let count = rest / unit;
        rest %= unit;
        if count == 0 {
            continue;
        }
        let more = rest > 0;
        if count == 1 {
            words.push(if more { scale.one_more } else { scale.one }.into());
        } else {
            words.extend(cardinal_words(count));
            words.push(if more { scale.many_more } else { scale.many }.into());
        }
    }
    words.extend(below_hundred_words(rest));
    words
}

/// 1..=99 as words (`ఇరవై ఒకటి`); empty for 0.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Te)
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
    fn small_cardinals() {
        assert_eq!(words("0"), "సున్న");
        assert_eq!(words("5"), "ఐదు");
        assert_eq!(words("10"), "పది");
        assert_eq!(words("14"), "పద్నాలుగు");
        assert_eq!(words("21"), "ఇరవై ఒకటి");
        assert_eq!(words("99"), "తొంభై తొమ్మిది");
    }

    #[test]
    fn the_indian_scale_with_its_combining_forms() {
        assert_eq!(words("100"), "వంద");
        assert_eq!(words("101"), "నూట ఒకటి");
        assert_eq!(words("200"), "రెండు వందలు");
        assert_eq!(words("205"), "రెండు వందల ఐదు");
        assert_eq!(words("1000"), "వెయ్యి");
        assert_eq!(words("1234"), "వెయ్యి రెండు వందల ముప్పై నాలుగు");
        assert_eq!(words("2026"), "రెండు వేల ఇరవై ఆరు");
        assert_eq!(words("5000"), "ఐదు వేలు");
        assert_eq!(words("100.000"), "లక్ష");
        assert_eq!(words("250.000"), "రెండు లక్షల యాభై వేలు");
        assert_eq!(words("10.000.000"), "కోటి");
        assert_eq!(words("30.000.000"), "మూడు కోట్లు");
    }

    #[test]
    fn negatives_and_decimals() {
        assert_eq!(words("-5"), "మైనస్ ఐదు");
        assert_eq!(words("3,5"), "మూడు పాయింట్ ఐదు");
    }

    #[test]
    fn money_and_percent_keep_the_noun_unchanged() {
        assert_eq!(words("1 €"), "ఒకటి యూరో");
        assert_eq!(words("5 €"), "ఐదు యూరో");
        assert_eq!(words("4 EUR"), "నాలుగు యూరో");
        assert_eq!(words("$5"), "ఐదు డాలర్");
        assert_eq!(words("5%"), "ఐదు శాతం");
        assert_eq!(words("25 %"), "ఇరవై ఐదు శాతం");
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(words("14:30"), "పద్నాలుగు ముప్పై");
        assert_eq!(words("9:00"), "తొమ్మిది");
        assert_eq!(words("5 డిసెంబర్"), "ఐదు డిసెంబర్");
    }

    #[test]
    fn telugu_words_keep_their_combining_marks() {
        // the virama (U+0C4D) and the vowel signs are not `alphabetic` in Rust
        assert_eq!(words("డిసెంబర్ ఐదు"), "డిసెంబర్ ఐదు");
        assert_eq!(words("5న"), "ఐదు న");
        assert_eq!(words("నమస్తే ప్రపంచం"), "నమస్తే ప్రపంచం");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("ఉదా. మరియు పు. x"), "ఉదాహరణకు మరియు పుట x");
        assert_eq!(words("A & B"), "A మరియు B");
        assert_eq!(words("a=b"), "a సమానం b");
    }

    #[test]
    fn pause_markers_survive() {
        let tokens = top("నమస్తే [pause 1s] ప్రపంచం", Lang::Te).expect("normalizes");
        assert!(tokens.iter().any(|t| matches!(t, Token::Pause { millis: 1000 })));
    }

    #[test]
    fn hostile_input_never_panics() {
        for text in ["-", "1.", "99999999999999999999", "000", "12:", "1.000.", "[", "1 %%", "\u{a0}1\u{a0}", "5.\u{0}", "ఉ.ఉ.", "పు."] {
            let _ = top(text, Lang::Te);
        }
        let long = "9".repeat(5000);
        assert!(top(&long, Lang::Te).is_ok());
        assert!(top(&"x".repeat(1_048_577), Lang::Te).is_err());
    }
}

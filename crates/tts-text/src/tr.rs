//! Turkish text normalization (NY-2b-3, CFA4-AI-NYELVI-LEFEDETTSEG): script → spoken words.
//!
//! A self-contained front end behind [`Lang::Tr`](crate::Lang::Tr), written from Turkish orthography
//! (number words are separate words, `bin` without `bir`, `yüzde` before the number), not from
//! another project's code. Structure and limits follow `hu.rs` and `de.rs`.
//!
//! Covered: cardinals up to 12 digits (`1234` → `bin iki yüz otuz dört`, `2026` → `iki bin yirmi
//! altı`, `1.000.000` → `bir milyon`), negatives (`eksi`), the decimal comma (`3,5` → `üç virgül
//! beş`), digit groups separated by a dot, a space or a no-break space, percent in front of the
//! number (`50%` and `%50` → `yüzde elli`), `TL`/`₺`/`€`/`$` (`5 TL` → `beş lira`, `5 €` → `beş
//! avro`), clock times (`14:30` → `on dört otuz`), a few common abbreviations, symbols and the
//! `[pause 1s]` markers. Turkish has no case or plural agreement after a number, and dates read
//! the day as a cardinal (`5 Aralık` → `beş Aralık`).
//!
//! Not covered yet: the phoneme step (espeak-ng, NY-2b-1), written ordinals (`5.`, `5'inci`),
//! vowel-harmony suffixes on numbers (`5'te`), and measurement units. Hostile input never panics:
//! every index is a `get()`, every number is bounded.

use crate::normalize::{NormalizeError, Token, parse_pause};

const MAX_INPUT: usize = 1_048_576;
const MAX_CARDINAL_DIGITS: usize = 12;

const UNITS: [&str; 10] = ["sıfır", "bir", "iki", "üç", "dört", "beş", "altı", "yedi", "sekiz", "dokuz"];
const TENS: [&str; 10] = ["", "on", "yirmi", "otuz", "kırk", "elli", "altmış", "yetmiş", "seksen", "doksan"];
const ABBREVIATIONS: [(&str, &str); 7] =
    [("örn", "örneğin"), ("vb", "ve benzeri"), ("vs", "vesaire"), ("dr", "doktor"), ("prof", "profesör"), ("no", "numara"), ("cad", "cadde")];

/// Normalizes a Turkish script into [`Token`]s.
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
                if let Some((words, used)) = parse_number(rest.get(1..).unwrap_or("")) {
                    pos += 1 + used;
                    out.push(Token::Word("eksi".into()));
                    out.extend(words.into_iter().map(Token::Word));
                } else {
                    pos += 1;
                    out.push(Token::Punct(c));
                }
            }
            '$' | '€' | '₺' if next_is_digit(rest, c.len_utf8()) => {
                let skip = c.len_utf8();
                match parse_number(rest.get(skip..).unwrap_or("")) {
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
            _ if c.is_ascii_digit() => match parse_number(rest) {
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
                out.push(Token::Word("yüzde".into()));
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
        '&' => "ve",
        '+' => "artı",
        '@' => "et",
        '#' => "diyez",
        '/' => "bölü",
        '=' => "eşittir",
        _ => "",
    }
}

fn currency_word(c: char) -> &'static str {
    match c {
        '$' => "dolar",
        '₺' => "lira",
        _ => "avro",
    }
}

// ---------------------------------------------------------------------- numbers

/// A number at the start of `rest` (digits first), as spoken words and the bytes it used.
fn parse_number(rest: &str) -> Option<(Vec<String>, usize)> {
    if let Some(r) = parse_time(rest) {
        return Some(r);
    }
    let (digits, int_end) = read_digit_groups(rest)?;
    let readable = digits.len() <= MAX_CARDINAL_DIGITS && !(digits.len() > 1 && digits.starts_with('0'));
    let after = rest.get(int_end..).unwrap_or("");
    // decimal comma: `3,5` → üç virgül beş (the fraction digit by digit)
    if let Some(frac_part) = after.strip_prefix(',')
        && frac_part.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        let frac_len = frac_part.bytes().take_while(u8::is_ascii_digit).count();
        let frac = frac_part.get(..frac_len)?;
        let mut words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
        words.push("virgül".into());
        words.extend(digit_words(frac));
        return Some(finish_suffix(words, rest, int_end + 1 + frac_len));
    }
    let words = if readable { cardinal_words(digits.parse::<u64>().ok()?) } else { digit_words(&digits) };
    Some(finish_suffix(words, rest, int_end))
}

fn after_is_boundary(after: &str) -> bool {
    !after.chars().next().is_some_and(char::is_alphanumeric)
}

/// Percent and currency words right after a number (`50%`, `5 €`, `5 TL`); `yüzde` goes in front.
fn finish_suffix(mut words: Vec<String>, rest: &str, used: usize) -> (Vec<String>, usize) {
    let after = rest.get(used..).unwrap_or("");
    let trimmed = after.trim_start_matches([' ', '\u{a0}']);
    let gap = after.len() - trimmed.len();
    let take = if gap > 1 { 0 } else { gap };
    match trimmed.chars().next() {
        Some('%') => {
            words.insert(0, "yüzde".into());
            return (words, used + take + 1);
        }
        Some(c @ ('€' | '$' | '₺')) => {
            words.push(currency_word(c).into());
            return (words, used + take + c.len_utf8());
        }
        Some('T' | 't') => {
            let name = read_word(trimmed).0;
            if name.eq_ignore_ascii_case("tl") && after_is_boundary(trimmed.get(name.len()..).unwrap_or("")) {
                words.push(currency_word('₺').into());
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
    let mut words = below_hundred_words(h);
    if words.is_empty() {
        words.push("sıfır".into());
    }
    if m > 0 {
        if m < 10 {
            words.push("sıfır".into());
        }
        words.extend(below_hundred_words(m));
    }
    Some((words, h_len + 3))
}

fn digit_words(digits: &str) -> Vec<String> {
    digits.chars().filter_map(|c| c.to_digit(10)).filter_map(|d| UNITS.get(d as usize)).map(|w| (*w).to_string()).collect()
}

/// Spoken words for `n` (≤ 12 digits): every group is its own words; `bin` stands without `bir`.
fn cardinal_words(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["sıfır".into()];
    }
    let mut words = Vec::new();
    let billions = n / 1_000_000_000;
    let millions = n / 1_000_000 % 1000;
    let thousands = n / 1000 % 1000;
    let low = n % 1000;
    if billions > 0 {
        words.extend(below_thousand(billions));
        words.push("milyar".into());
    }
    if millions > 0 {
        words.extend(below_thousand(millions));
        words.push("milyon".into());
    }
    if thousands > 0 {
        if thousands > 1 {
            words.extend(below_thousand(thousands));
        }
        words.push("bin".into());
    }
    if low > 0 {
        words.extend(below_thousand(low));
    }
    words
}

/// 1..=999 as separate words (`iki yüz otuz dört`); a bare 100 is `yüz`.
fn below_thousand(n: u64) -> Vec<String> {
    let mut v = Vec::new();
    let h = n / 100;
    let r = n % 100;
    match h {
        0 => {}
        1 => v.push("yüz".to_string()),
        _ => {
            v.push(UNITS.get(usize::try_from(h).unwrap_or(0)).copied().unwrap_or("").to_string());
            v.push("yüz".to_string());
        }
    }
    v.extend(below_hundred_words(r));
    v
}

/// 1..=99 as separate words (`yirmi altı`).
fn below_hundred_words(n: u64) -> Vec<String> {
    let n = usize::try_from(n).unwrap_or(0);
    if n == 0 {
        return vec![];
    }
    let (t, u) = (n / 10, n % 10);
    let mut v = Vec::new();
    if t > 0 {
        v.push(TENS.get(t).copied().unwrap_or("").to_string());
    }
    if u > 0 {
        v.push(UNITS.get(u).copied().unwrap_or("").to_string());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lang, normalize as top};

    fn words(text: &str) -> String {
        top(text, Lang::Tr)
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
        assert_eq!(words("0"), "sıfır");
        assert_eq!(words("1"), "bir");
        assert_eq!(words("13"), "on üç");
        assert_eq!(words("21"), "yirmi bir");
        assert_eq!(words("99"), "doksan dokuz");
        assert_eq!(words("100"), "yüz");
        assert_eq!(words("205"), "iki yüz beş");
        assert_eq!(words("1000"), "bin");
        assert_eq!(words("1234"), "bin iki yüz otuz dört");
        assert_eq!(words("2026"), "iki bin yirmi altı");
        assert_eq!(words("5000"), "beş bin");
    }

    #[test]
    fn millions_are_separate_words() {
        assert_eq!(words("1.000.000"), "bir milyon");
        assert_eq!(words("2.300.000"), "iki milyon üç yüz bin");
        assert_eq!(words("3.000.000.000"), "üç milyar");
    }

    #[test]
    fn decimals_percent_money_negative() {
        assert_eq!(words("3,5"), "üç virgül beş");
        assert_eq!(words("0,25"), "sıfır virgül iki beş");
        assert_eq!(words("50%"), "yüzde elli");
        assert_eq!(words("%50"), "yüzde elli");
        assert_eq!(words("5 TL"), "beş lira");
        assert_eq!(words("5 ₺"), "beş lira");
        assert_eq!(words("₺5"), "beş lira");
        assert_eq!(words("5 €"), "beş avro");
        assert_eq!(words("2 $"), "iki dolar");
        assert_eq!(words("-7"), "eksi yedi");
    }

    #[test]
    fn clock_times() {
        assert_eq!(words("14:30"), "on dört otuz");
        assert_eq!(words("9:05"), "dokuz sıfır beş");
        assert_eq!(words("21:00"), "yirmi bir");
        assert_eq!(words("0:00"), "sıfır");
    }

    #[test]
    fn dates_read_the_day_as_a_cardinal() {
        assert_eq!(words("5 Aralık 2026"), "beş Aralık iki bin yirmi altı");
    }

    #[test]
    fn abbreviations_and_symbols() {
        assert_eq!(words("örn. 5 ve vb."), "örneğin beş ve ve benzeri");
        assert_eq!(words("a & b"), "a ve b");
    }

    #[test]
    fn pauses_and_sentence_ends() {
        let t = top("Merhaba. [pause 1s] Dünya!", Lang::Tr).expect("normalizes");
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
            "5 T",
            "5 TLx",
            "%",
            "%%5",
            "₺",
        ] {
            let _ = top(s, Lang::Tr).expect("never errors below the size limit");
        }
        assert!(top(&"x".repeat(MAX_INPUT + 1), Lang::Tr).is_err());
    }

    #[test]
    fn over_long_numbers_are_read_digit_by_digit() {
        assert_eq!(words("1234567890123"), "bir iki üç dört beş altı yedi sekiz dokuz sıfır bir iki üç");
    }
}

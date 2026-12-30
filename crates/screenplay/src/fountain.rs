// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! Bounded Fountain subset (<https://fountain.io/syntax/>).
//!
//! Carried: title page, scene headings (standard and forced) with `#numbers#`, action (also
//! forced `!`), character (also forced `@`), parenthetical, dialogue, transitions, and emphasis
//! that covers a whole line. Notes, boneyards, dual dialogue, lyrics, sections, synopses, page
//! breaks and centered text are reported as losses.

use std::collections::BTreeSet;

use crate::model::{Builder, Losses, check_source, compare_content, sha256_hex};
use crate::{Document, Element, ElementKind, Profile, Receipt, Result, SourceFormat, Span, Style};

const HEADING_PREFIXES: [&str; 6] = ["INT./EXT", "INT/EXT", "INT", "EXT", "EST", "I/E"];
const MARKERS: [(&str, &[Style]); 4] = [("***", &[Style::Bold, Style::Italic]), ("**", &[Style::Bold]), ("*", &[Style::Italic]), ("_", &[Style::Underline])];
const MAX_CHARACTER_CHARS: usize = 65;

fn is_heading(line: &str) -> bool {
    HEADING_PREFIXES.iter().any(|prefix| {
        line.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            && line.get(prefix.len()..).is_some_and(|rest| rest.starts_with(['.', ' ']))
    })
}

fn is_forced_heading(line: &str) -> bool {
    line.strip_prefix('.').is_some_and(|rest| rest.starts_with(char::is_alphanumeric))
}

/// Upper case outside parentheses, with at least one letter.
fn looks_like_character(line: &str) -> bool {
    let name = line.split('(').next().unwrap_or("");
    line.chars().count() <= MAX_CHARACTER_CHARS
        && name.chars().any(char::is_alphabetic)
        && !name.chars().any(char::is_lowercase)
        && !line.ends_with(['.', ':', '!', '?'])
        || (line.ends_with(')') && name.chars().any(char::is_alphabetic) && !name.chars().any(char::is_lowercase))
}

fn looks_like_transition(line: &str) -> bool {
    line.ends_with("TO:") && !line.chars().any(char::is_lowercase)
}

fn is_title_line(line: &str) -> Option<bool> {
    let (key, value) = line.split_once(':')?;
    let mut chars = key.chars();
    let ok = chars.next().is_some_and(|c| c.is_alphanumeric() || c == '_')
        && key.chars().count() <= 41
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '-'));
    ok.then(|| !value.trim().is_empty())
}

fn split_number(heading: &str) -> (&str, Option<&str>) {
    let Some(body) = heading.strip_suffix('#') else { return (heading, None) };
    let Some((head, number)) = body.rsplit_once('#') else { return (heading, None) };
    if number.is_empty() || number.len() > 48 || !head.ends_with(char::is_whitespace) {
        return (heading, None);
    }
    (head.trim_end(), Some(number))
}

/// Emphasis that wraps the whole line; anything else stays literal text.
fn emphasis(line: &str) -> Option<(&str, BTreeSet<Style>)> {
    for (marker, styles) in MARKERS {
        if let Some(inner) = line.strip_prefix(marker).and_then(|r| r.strip_suffix(marker))
            && !inner.is_empty()
            && !inner.contains(marker)
        {
            return Some((inner, styles.iter().copied().collect()));
        }
    }
    None
}

/// Removes `[[notes]]` and `/* boneyards */`, which may span lines.
#[derive(Default)]
struct Comments {
    closing: Option<&'static str>,
}

impl Comments {
    fn strip(&mut self, line: &str) -> (String, bool) {
        let mut kept = String::new();
        let mut rest = line;
        let mut found = self.closing.is_some();
        loop {
            if let Some(closing) = self.closing {
                let Some((_, after)) = rest.split_once(closing) else { break };
                self.closing = None;
                rest = after;
                continue;
            }
            let note = rest.find("[[");
            let boneyard = rest.find("/*");
            let (at, closing) = match (note, boneyard) {
                (Some(n), Some(b)) if n < b => (n, "]]"),
                (Some(n), None) => (n, "]]"),
                (_, Some(b)) => (b, "*/"),
                (None, None) => {
                    kept.push_str(rest);
                    break;
                }
            };
            found = true;
            kept.push_str(rest.get(..at).unwrap_or(""));
            rest = rest.get(at.saturating_add(2)..).unwrap_or("");
            self.closing = Some(closing);
        }
        (kept, found)
    }
}

pub fn import(source: &str, profile: Profile, allow_loss: bool) -> Result<(Document, Receipt)> {
    check_source(source)?;
    let text = source.strip_prefix('\u{feff}').unwrap_or(source).replace("\r\n", "\n").replace('\r', "\n");
    let mut losses = Losses::default();
    let mut comments = Comments::default();
    let lines: Vec<String> = text
        .split('\n')
        .enumerate()
        .map(|(n, line)| {
            let (kept, found) = comments.strip(line);
            if found {
                losses.add(format!("line {}", n.saturating_add(1)), "notes and boneyards are not carried over");
            }
            kept
        })
        .collect();
    let trimmed = |i: usize| lines.get(i).map_or("", |l| l.trim());

    let mut builder = Builder::default();
    let mut i = 0;
    // Title page: `Key: value` lines, with indented continuation lines.
    while let Some(line) = lines.get(i) {
        let continuation = !builder.title_lines.is_empty() && line.starts_with([' ', '\t']) && !line.trim().is_empty();
        let key = is_title_line(line)
            .is_some_and(|has_value| has_value || lines.get(i.saturating_add(1)).is_some_and(|n| n.starts_with([' ', '\t']) && !n.trim().is_empty()));
        if !continuation && !key {
            break;
        }
        builder.title_lines.push(line.trim_end().to_owned());
        if builder.title_lines.len() > crate::MAX_TITLE_LINES {
            return Err(crate::Error::Limit("title lines"));
        }
        i = i.saturating_add(1);
    }

    let mut dialogue = false;
    let mut after_blank = true;
    while i < lines.len() {
        let mut line = trimmed(i);
        let at = format!("line {}", i.saturating_add(1));
        let next_blank = trimmed(i.saturating_add(1)).is_empty();
        i = i.saturating_add(1);
        if line.is_empty() {
            dialogue = false;
            after_blank = true;
            continue;
        }
        let previous_blank = std::mem::replace(&mut after_blank, false);
        if dialogue {
            let kind = if line.len() >= 2 && line.starts_with('(') && line.ends_with(')') {
                line = line.strip_prefix('(').and_then(|l| l.strip_suffix(')')).unwrap_or(line);
                ElementKind::Parenthetical
            } else {
                ElementKind::Dialogue
            };
            push(&mut builder, &mut losses, &at, kind, line)?;
            continue;
        }
        if line.starts_with(['~', '=', '#']) {
            losses.add(at, "lyrics, synopses, sections and page breaks are not carried over");
            continue;
        }
        if let Some(action) = line.strip_prefix('!') {
            push(&mut builder, &mut losses, &at, ElementKind::Action, action)?;
            continue;
        }
        if is_forced_heading(line) || (previous_blank && is_heading(line)) {
            let heading = if is_forced_heading(line) { line.strip_prefix('.').unwrap_or(line).trim() } else { line };
            let (heading, number) = split_number(heading);
            if heading.is_empty() {
                return Err(crate::model::invalid(format!("empty scene heading at {at}")));
            }
            builder.scene(heading.to_owned(), number.map(str::to_owned))?;
            continue;
        }
        if let Some(rest) = line.strip_prefix('>') {
            if let Some(centered) = rest.strip_suffix('<') {
                losses.add(at.as_str(), "centered text is imported as plain action");
                push(&mut builder, &mut losses, &at, ElementKind::Action, centered.trim())?;
            } else {
                push(&mut builder, &mut losses, &at, ElementKind::Transition, rest.trim())?;
            }
            continue;
        }
        if previous_blank && next_blank && !line.starts_with('@') && looks_like_transition(line) {
            push(&mut builder, &mut losses, &at, ElementKind::Transition, line)?;
            continue;
        }
        let forced = line.starts_with('@');
        if forced || (previous_blank && !next_blank && looks_like_character(line)) {
            let mut name = line.strip_prefix('@').unwrap_or(line).trim();
            if let Some(dual) = name.strip_suffix('^') {
                losses.add(at.as_str(), "dual dialogue is imported as consecutive dialogue");
                name = dual.trim_end();
            }
            push(&mut builder, &mut losses, &at, ElementKind::Character, name)?;
            dialogue = true;
            continue;
        }
        push(&mut builder, &mut losses, &at, ElementKind::Action, line)?;
    }
    let doc = builder.build(profile, SourceFormat::Fountain)?;
    let receipt = losses.finish("Fountain import", SourceFormat::Fountain, sha256_hex(source.as_bytes()), allow_loss)?;
    Ok((doc, receipt))
}

fn push(builder: &mut Builder, losses: &mut Losses, at: &str, kind: ElementKind, line: &str) -> Result<()> {
    let line = line.trim();
    if line.is_empty() {
        losses.add(at, "a marker without text is not carried over");
        return Ok(());
    }
    let styled = matches!(kind, ElementKind::Action | ElementKind::Dialogue).then(|| emphasis(line)).flatten();
    match styled {
        Some((inner, styles)) => builder.element(kind, inner.to_owned(), vec![Span { text: inner.to_owned(), styles }]),
        None => builder.element(kind, line.to_owned(), Vec::new()),
    }
}

/// The element text with its emphasis markers, or a loss if Fountain cannot express the styling.
fn marked(element: &Element, losses: &mut Losses) -> String {
    let mut styles = element.spans.iter().map(|s| &s.styles);
    let Some(first) = styles.next() else { return element.text.clone() };
    if styles.any(|s| s != first) {
        losses.add(element.id.as_str(), "mixed inline styles are not expressible");
        return element.text.clone();
    }
    if first.is_empty() {
        return element.text.clone();
    }
    match MARKERS.iter().find(|(_, s)| s.iter().copied().collect::<BTreeSet<_>>() == *first) {
        Some((marker, _)) => format!("{marker}{}{marker}", element.text),
        None => {
            losses.add(element.id.as_str(), "this style combination is not expressible");
            element.text.clone()
        }
    }
}

fn action_line(text: String) -> String {
    let plain = !text.starts_with(['!', '.', '>', '@', '~', '=', '#'])
        && !is_heading(&text)
        && !looks_like_transition(&text)
        && !looks_like_character(&text)
        && is_title_line(&text).is_none();
    if plain { text } else { format!("!{text}") }
}

pub fn export(doc: &Document, allow_loss: bool) -> Result<(String, Receipt)> {
    doc.validate()?;
    let mut losses = Losses::default();
    let mut blocks: Vec<String> = Vec::new();
    if !doc.title_lines.is_empty() {
        blocks.push(doc.title_lines.join("\n"));
    }
    write_elements(&doc.preamble, &mut blocks, &mut losses);
    for scene in &doc.scenes {
        let mut heading = if is_heading(&scene.heading) { scene.heading.clone() } else { format!(".{}", scene.heading) };
        if let Some(number) = &scene.number {
            heading = format!("{heading} #{number}#");
        }
        blocks.push(heading);
        write_elements(&scene.elements, &mut blocks, &mut losses);
    }
    let mut out = blocks.join("\n\n");
    // A leading blank line keeps a first line such as `CUT TO: x` from being read as a title page.
    if doc.title_lines.is_empty() && out.lines().next().and_then(is_title_line).is_some() {
        out.insert(0, '\n');
    }
    out.push('\n');
    check_source(&out)?;
    // Read the result back: nothing may change silently.
    let (reread, _) = import(&out, doc.profile, true)?;
    compare_content(doc, &reread, &mut losses);
    crate::development::report_loss(doc, &mut losses);
    crate::edit::report_card_loss(doc, &mut losses);
    let receipt = losses.finish("Fountain export", SourceFormat::Fountain, doc.digest()?, allow_loss)?;
    Ok((out, receipt))
}

fn write_elements(elements: &[Element], blocks: &mut Vec<String>, losses: &mut Losses) {
    // Character, parentheticals and dialogue form one block without blank lines.
    let mut speech: Vec<String> = Vec::new();
    let flush = |speech: &mut Vec<String>, blocks: &mut Vec<String>| {
        if !speech.is_empty() {
            blocks.push(std::mem::take(speech).join("\n"));
        }
    };
    let mut iter = elements.iter().peekable();
    while let Some(element) = iter.next() {
        let line = marked(element, losses);
        match element.kind {
            ElementKind::Character => {
                flush(&mut speech, blocks);
                let speaks = iter.peek().is_some_and(|n| matches!(n.kind, ElementKind::Dialogue | ElementKind::Parenthetical));
                speech.push(if speaks && looks_like_character(&line) && !is_heading(&line) && !line.starts_with(['!', '.', '>', '@', '~', '=', '#']) {
                    line
                } else {
                    format!("@{line}")
                });
            }
            ElementKind::Parenthetical | ElementKind::Dialogue => {
                let line = if element.kind == ElementKind::Parenthetical { format!("({line})") } else { line };
                if speech.is_empty() {
                    losses.add(element.id.as_str(), "dialogue or parenthetical without a character");
                    blocks.push(line);
                } else {
                    speech.push(line);
                }
            }
            ElementKind::Action | ElementKind::Shot => {
                flush(&mut speech, blocks);
                if element.kind == ElementKind::Shot {
                    losses.add(element.id.as_str(), "Fountain has no shot element; written as action");
                }
                blocks.push(action_line(line));
            }
            ElementKind::Transition => {
                flush(&mut speech, blocks);
                blocks.push(if looks_like_transition(&line) && !line.starts_with(['!', '.', '>', '@', '~', '=', '#']) && !is_heading(&line) {
                    line
                } else {
                    format!("> {line}")
                });
            }
        }
    }
    flush(&mut speech, blocks);
}

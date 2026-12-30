// SPDX-License-Identifier: GPL-3.0-or-later
//! Plain-text export in the usual screenplay layout for a monospaced font (plan 29.2: PDF and
//! text export). One way only; the Qt6 panel draws the same lines into the PDF.

use std::collections::HashSet;

use crate::{Document, Element, ElementKind, Losses, Receipt, Result, SourceFormat};

/// Characters in a full line.
pub const WIDTH: usize = 60;
/// Script lines on a page, without the page number and the empty line under it.
pub const PAGE_LINES: usize = 50;

pub fn export(doc: &Document, allow_loss: bool) -> Result<(String, Receipt)> {
    doc.validate()?;
    let mut losses = Losses::default();
    let mut out = String::new();
    for line in &doc.title_lines {
        for part in wrap(line, WIDTH) {
            let indent = WIDTH.saturating_sub(part.chars().count()) / 2;
            push(&mut out, indent, &part);
        }
    }
    write_elements(&mut out, &doc.preamble, &mut losses);
    let mut headings = HashSet::new();
    for scene in &doc.scenes {
        blank(&mut out);
        let heading = scene.heading.to_uppercase();
        let heading = match &scene.number {
            Some(number) => format!("{number}. {heading}"),
            None => heading,
        };
        headings.insert(out.lines().count());
        for part in wrap(&heading, WIDTH) {
            push(&mut out, 0, &part);
        }
        write_elements(&mut out, &scene.elements, &mut losses);
    }
    crate::development::report_loss(doc, &mut losses);
    crate::edit::report_card_loss(doc, &mut losses);
    let receipt = losses.finish("Text export", SourceFormat::Text, doc.digest()?, allow_loss)?;
    Ok((paginate(&out, &headings), receipt))
}

/// Pages separated by a form feed, numbered from the second one. A speech is one block and a
/// scene heading (first lines in `headings`) stays with the block under it; only a block longer
/// than a page is split.
fn paginate(text: &str, headings: &HashSet<usize>) -> String {
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut open = false;
    let mut after_heading = false;
    for (number, line) in text.lines().enumerate() {
        if line.is_empty() {
            open = false;
            continue;
        }
        match blocks.last_mut() {
            Some(block) if open => block.push(line),
            Some(block) if after_heading => block.extend(["", line]),
            _ => blocks.push(vec![line]),
        }
        if !open {
            after_heading = headings.contains(&number);
        }
        open = true;
    }

    let mut out = String::new();
    let (mut page, mut used) = (1usize, 0usize);
    for block in blocks {
        let gap = usize::from(used > 0);
        if used > 0 && used.saturating_add(gap).saturating_add(block.len()) > PAGE_LINES {
            used = PAGE_LINES;
        }
        let mut first = true;
        for line in block {
            let gap = usize::from(first && used > 0 && used < PAGE_LINES);
            if used.saturating_add(gap) >= PAGE_LINES {
                page = page.saturating_add(1);
                let label = format!("{page}.");
                out.push('\x0c');
                push(&mut out, WIDTH.saturating_sub(label.len()), &label);
                out.push('\n');
                used = 0;
            } else if gap > 0 {
                out.push('\n');
                used = used.saturating_add(1);
            }
            if !(used == 0 && line.is_empty()) {
                out.push_str(line);
                out.push('\n');
                used = used.saturating_add(1);
            }
            first = false;
        }
    }
    out
}

fn write_elements(out: &mut String, elements: &[Element], losses: &mut Losses) {
    for element in elements {
        if element.spans.iter().any(|s| !s.styles.is_empty()) {
            losses.add(element.id.as_str(), "plain text has no styles");
        }
        let text = &element.text;
        let (indent, width, text) = match element.kind {
            ElementKind::Action | ElementKind::Shot => (0, WIDTH, text.clone()),
            ElementKind::Character => (22, 38, text.to_uppercase()),
            ElementKind::Parenthetical => (16, 26, format!("({text})")),
            ElementKind::Dialogue => (10, 35, text.clone()),
            ElementKind::Transition => (0, WIDTH, text.to_uppercase()),
        };
        // A speech stays together; everything else is separated by an empty line.
        if !matches!(element.kind, ElementKind::Parenthetical | ElementKind::Dialogue) {
            blank(out);
        }
        for part in wrap(&text, width) {
            let indent = if element.kind == ElementKind::Transition { WIDTH.saturating_sub(part.chars().count()) } else { indent };
            push(out, indent, &part);
        }
    }
}

fn blank(out: &mut String) {
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
}

fn push(out: &mut String, indent: usize, line: &str) {
    if !line.is_empty() {
        out.extend(std::iter::repeat_n(' ', indent));
        out.push_str(line);
    }
    out.push('\n');
}

/// Greedy word wrap by characters; a word longer than the line is cut.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0usize;
    for word in text.split_whitespace() {
        let length = word.chars().count();
        if used > 0 && used.saturating_add(1).saturating_add(length) > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        if used > 0 {
            line.push(' ');
            used = used.saturating_add(1);
        }
        for c in word.chars() {
            if used >= width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(c);
            used = used.saturating_add(1);
        }
    }
    lines.push(line);
    lines
}

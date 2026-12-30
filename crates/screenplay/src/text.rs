// SPDX-License-Identifier: GPL-3.0-or-later
//! Plain-text export in the usual screenplay layout for a monospaced font (plan 29.2: PDF and
//! text export). One way only; the Qt6 panel draws the same lines into the PDF.

use crate::{Document, Element, ElementKind, Losses, Receipt, Result, SourceFormat};

/// Characters in a full line.
pub const WIDTH: usize = 60;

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
    for scene in &doc.scenes {
        blank(&mut out);
        let heading = scene.heading.to_uppercase();
        let heading = match &scene.number {
            Some(number) => format!("{number}. {heading}"),
            None => heading,
        };
        for part in wrap(&heading, WIDTH) {
            push(&mut out, 0, &part);
        }
        write_elements(&mut out, &scene.elements, &mut losses);
    }
    crate::development::report_loss(doc, &mut losses);
    let receipt = losses.finish("Text export", SourceFormat::Text, doc.digest()?, allow_loss)?;
    Ok((out, receipt))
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

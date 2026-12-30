// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! Bounded Final Draft FDX subset. The XML reader rejects DTDs (and with them entity
//! declarations); attributes, sections and paragraph types outside the subset are losses.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use roxmltree::{Node, ParsingOptions};

use crate::model::{Builder, Losses, check_source, compare_content, invalid, sha256_hex};
use crate::{Document, Element, ElementKind, Profile, Receipt, Result, SourceFormat, Span, Style};

const MAX_XML_NODES: u32 = 250_000;
const STYLES: [(&str, Style); 3] = [("Bold", Style::Bold), ("Italic", Style::Italic), ("Underline", Style::Underline)];
const KINDS: [(&str, ElementKind); 6] = [
    ("Action", ElementKind::Action),
    ("Character", ElementKind::Character),
    ("Parenthetical", ElementKind::Parenthetical),
    ("Dialogue", ElementKind::Dialogue),
    ("Transition", ElementKind::Transition),
    ("Shot", ElementKind::Shot),
];

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    elements(node).find(|n| n.has_tag_name(name))
}

fn only_attributes(node: Node<'_, '_>, allowed: &[&str]) -> bool {
    node.attributes().all(|a| allowed.contains(&a.name()))
}

/// The `<Text>` runs of a paragraph as one line.
fn runs(paragraph: Node<'_, '_>, at: &str, losses: &mut Losses) -> (String, Vec<Span>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    for part in elements(paragraph) {
        if !part.has_tag_name("Text") {
            losses.add(at, format!("unsupported paragraph section {}", part.tag_name().name()));
            continue;
        }
        let mut value: String = part.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
        if value.contains(['\n', '\r']) {
            losses.add(at, "line breaks inside a paragraph are replaced by spaces");
            value = value.replace("\r\n", " ").replace(['\n', '\r'], " ");
        }
        let mut styles = BTreeSet::new();
        for name in part.attribute("Style").unwrap_or("").split(['+', ',']).filter(|s| !s.is_empty()) {
            match STYLES.iter().find(|(n, _)| *n == name) {
                Some((_, style)) => {
                    styles.insert(*style);
                }
                None => losses.add(at, format!("unsupported text style {name}")),
            }
        }
        if !only_attributes(part, &["Style"]) || elements(part).next().is_some() {
            losses.add(at, "unsupported text attributes or nested XML");
        }
        text.push_str(&value);
        spans.push(Span { text: value, styles });
    }
    if spans.iter().all(|s| s.styles.is_empty()) {
        spans.clear();
    }
    (text, spans)
}

pub fn import(source: &str, profile: Profile, allow_loss: bool) -> Result<(Document, Receipt)> {
    check_source(source)?;
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let options = ParsingOptions { allow_dtd: false, nodes_limit: MAX_XML_NODES, ..ParsingOptions::default() };
    let xml = roxmltree::Document::parse_with_options(text, options).map_err(|e| invalid(format!("invalid FDX XML: {e}")))?;
    let root = xml.root_element();
    let content = root.has_tag_name("FinalDraft").then(|| child(root, "Content")).flatten();
    let Some(content) = content else { return Err(invalid("FDX needs FinalDraft/Content")) };

    let mut losses = Losses::default();
    if !only_attributes(root, &["DocumentType", "Template", "Version"]) {
        losses.add("FinalDraft", "unsupported document attributes");
    }
    if root.attribute("DocumentType").unwrap_or("Script") != "Script" {
        losses.add("FinalDraft", "only script documents are supported");
    }
    for section in elements(root) {
        if !section.has_tag_name("TitlePage") && !section.has_tag_name("Content") {
            losses.add("FinalDraft", format!("section {} is not carried over", section.tag_name().name()));
        }
    }
    if elements(root).filter(|n| n.has_tag_name("Content")).count() > 1 {
        losses.add("FinalDraft", "additional content sections are not carried over");
    }

    let mut builder = Builder::default();
    if let Some(title) = child(root, "TitlePage") {
        let body = child(title, "Content");
        if title.attributes().next().is_some() || elements(title).any(|n| !n.has_tag_name("Content")) {
            losses.add("TitlePage", "unsupported title page structure");
        }
        for paragraph in body.into_iter().flat_map(elements) {
            if !paragraph.has_tag_name("Paragraph") || !only_attributes(paragraph, &["Type", "Alignment"]) {
                losses.add("TitlePage", "unsupported title page content");
            }
            if !paragraph.has_tag_name("Paragraph") {
                continue;
            }
            let (line, spans) = runs(paragraph, "TitlePage", &mut losses);
            if !spans.is_empty() {
                losses.add("TitlePage", "title page styling is not carried over");
            }
            if builder.title_lines.len() >= crate::MAX_TITLE_LINES {
                return Err(crate::Error::Limit("title lines"));
            }
            builder.title_lines.push(line);
        }
    }

    if content.attributes().next().is_some() {
        losses.add("Content", "unsupported content attributes");
    }
    for (index, paragraph) in elements(content).enumerate() {
        let at = format!("paragraph {}", index.saturating_add(1));
        if !paragraph.has_tag_name("Paragraph") {
            losses.add(at, "unsupported content section");
            continue;
        }
        if !only_attributes(paragraph, &["Type", "Number"]) {
            losses.add(at.as_str(), "unsupported paragraph attributes");
        }
        let kind = paragraph.attribute("Type").unwrap_or("Action");
        let (value, spans) = runs(paragraph, &at, &mut losses);
        if kind == "Scene Heading" {
            if !spans.is_empty() {
                losses.add(at, "scene heading styling is not carried over");
            }
            let number = paragraph.attribute("Number").filter(|n| !n.is_empty()).map(str::to_owned);
            builder.scene(value, number)?;
            continue;
        }
        let kind = if kind == "General" { "Action" } else { kind };
        match KINDS.iter().find(|(name, _)| *name == kind) {
            Some((_, mapped)) => builder.element(*mapped, value, spans)?,
            None => losses.add(at, format!("unsupported paragraph type {kind}")),
        }
        // A scene number only belongs to a scene heading.
        if paragraph.attribute("Number").is_some() {
            losses.add("Content", "a number on a non-heading paragraph is not carried over");
        }
    }
    let doc = builder.build(profile, SourceFormat::Fdx)?;
    let receipt = losses.finish("FDX import", SourceFormat::Fdx, sha256_hex(source.as_bytes()), allow_loss)?;
    Ok((doc, receipt))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn text_run(out: &mut String, text: &str, styles: Option<&BTreeSet<Style>>) {
    let names: Vec<&str> = STYLES.iter().filter(|(_, s)| styles.is_some_and(|set| set.contains(s))).map(|(n, _)| *n).collect();
    out.push_str("<Text");
    if !names.is_empty() {
        // Writing to a String cannot fail.
        let _ = write!(out, " Style=\"{}\"", names.join("+"));
    }
    let _ = write!(out, ">{}</Text>", escape(text));
}

fn paragraph(out: &mut String, element: &Element) {
    let name = KINDS.iter().find(|(_, k)| *k == element.kind).map_or("Action", |(n, _)| *n);
    let _ = write!(out, "<Paragraph Type=\"{name}\">");
    if element.spans.is_empty() {
        text_run(out, &element.text, None);
    } else {
        for span in &element.spans {
            text_run(out, &span.text, Some(&span.styles));
        }
    }
    out.push_str("</Paragraph>\n");
}

pub fn export(doc: &Document, allow_loss: bool) -> Result<(String, Receipt)> {
    doc.validate()?;
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<FinalDraft DocumentType=\"Script\" Template=\"No\" Version=\"1\">\n");
    if !doc.title_lines.is_empty() {
        out.push_str("<TitlePage><Content>\n");
        for line in &doc.title_lines {
            out.push_str("<Paragraph>");
            text_run(&mut out, line, None);
            out.push_str("</Paragraph>\n");
        }
        out.push_str("</Content></TitlePage>\n");
    }
    out.push_str("<Content>\n");
    doc.preamble.iter().for_each(|e| paragraph(&mut out, e));
    for scene in &doc.scenes {
        out.push_str("<Paragraph Type=\"Scene Heading\"");
        if let Some(number) = &scene.number {
            let _ = write!(out, " Number=\"{}\"", escape(number));
        }
        out.push('>');
        text_run(&mut out, &scene.heading, None);
        out.push_str("</Paragraph>\n");
        scene.elements.iter().for_each(|e| paragraph(&mut out, e));
    }
    out.push_str("</Content>\n</FinalDraft>\n");
    check_source(&out)?;
    let mut losses = Losses::default();
    let (reread, _) = import(&out, doc.profile, true)?;
    compare_content(doc, &reread, &mut losses);
    crate::development::report_loss(doc, &mut losses);
    crate::edit::report_card_loss(doc, &mut losses);
    let receipt = losses.finish("FDX export", SourceFormat::Fdx, doc.digest()?, allow_loss)?;
    Ok((out, receipt))
}

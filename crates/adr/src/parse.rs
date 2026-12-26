//! ADR Markdown front matter szétválasztása és YAML parse.

use crate::model::Adr;
use std::fs;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("fájl olvasási hiba: {0}")]
    Io(#[from] std::io::Error),
    #[error("nincs YAML front matter (hiányzik a nyitó '---')")]
    NoFrontMatter,
    #[error("YAML parse hiba: {0}")]
    Yaml(String),
}

/// Egy ADR fájl beolvasása és parse-olása.
pub fn parse_adr(path: &Path) -> Result<Adr, ParseError> {
    let content = fs::read_to_string(path)?;
    parse_adr_str(path.to_string_lossy().as_ref(), &content)
}

pub fn parse_adr_str(path: &str, content: &str) -> Result<Adr, ParseError> {
    let trimmed = content.trim_start_matches('\u{feff}');
    // find opening ---
    let mut lines = trimmed.lines();
    let first = lines.next();
    if first.map(|l| l.trim()) != Some("---") {
        return Err(ParseError::NoFrontMatter);
    }
    // collect until closing ---
    let mut yaml = String::new();
    let mut found_close = false;
    let mut body_start_idx = 0;
    let all_lines: Vec<&str> = trimmed.lines().collect();
    // skip first line
    let mut i = 1;
    while i < all_lines.len() {
        if all_lines[i].trim() == "---" {
            found_close = true;
            body_start_idx = i + 1;
            break;
        }
        yaml.push_str(all_lines[i]);
        yaml.push('\n');
        i += 1;
    }
    if !found_close {
        return Err(ParseError::NoFrontMatter);
    }
    let front: crate::model::AdrFrontMatter = yaml_serde::from_str(&yaml).map_err(|e| ParseError::Yaml(e.to_string()))?;
    let body = all_lines[body_start_idx..].join("\n");
    Ok(Adr { path: path.to_string(), front, body })
}

/// Egy könyvtárban (rekurzívan) az összes *.md fájl.
pub fn collect_md_files(root: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if root.is_file() {
        if root.extension().map(|e| e == "md").unwrap_or(false) {
            out.push(root.to_path_buf());
        }
        return out;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(collect_md_files(&p));
            } else if p.extension().map(|e| e == "md").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    out
}

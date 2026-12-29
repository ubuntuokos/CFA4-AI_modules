//! `load(skill_id)` (CFA4-SKILLS-PLAN-001 13.7/1, SM-D): the `SKILL.md` text of an approved skill, for CFA4's
//! own agents. Read-only, fail-closed, and nothing but `SKILL.md` ever leaves the registry.
//!
//! A skill is loaded only when [`skill_state`] says `ACCEPTED`, a stored report names it, and the registry copy
//! still hashes to the approved `input_sha256`. The hash is computed over the very bytes that are returned.
//! The consumer keeps the rules of 13.7/3: the skill's `allowed-tools` never widens its own tool list.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::envelope::SkillsError;
use crate::state::{SkillState, skill_state};

/// The only file whose text is returned.
const SKILL_FILE: &str = "SKILL.md";
/// Largest `SKILL.md` that becomes an agent instruction.
pub const MAX_SKILL_MD: usize = 64 * 1024;
/// The intake limits of `skillqa` (`IntakeLimits`): files, bytes in total, directory depth.
const MAX_FILES: usize = 200;
const MAX_TOTAL: u64 = 5 * 1024 * 1024;
const MAX_DEPTH: usize = 8;

/// An approved skill: the text and the two identifiers a run records (SK-O4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSkill {
    pub input_sha256: String,
    pub report_id: String,
    /// `SKILL.md` without control characters (other than newline and tab) and bidirectional overrides.
    pub text: String,
}

fn refuse(code: &str, detail: &str) -> SkillsError {
    SkillsError::Reported { code: code.into(), detail: detail.into() }
}

fn changed(detail: &str) -> SkillsError {
    refuse("SKILL_CONTENT_CHANGED", detail)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the walk of `source/` collects: `(relative path, content hash)` and the bytes of `SKILL.md`.
#[derive(Default)]
struct Source {
    files: Vec<(String, String)>,
    total: u64,
    skill_md: Option<Vec<u8>>,
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Source) -> Result<(), SkillsError> {
    if depth > MAX_DEPTH {
        return Err(changed("the registry copy is nested too deeply"));
    }
    let entries = std::fs::read_dir(dir).map_err(|_| changed("the registry copy cannot be listed"))?;
    for entry in entries {
        let entry = entry.map_err(|_| changed("the registry copy cannot be listed"))?;
        let name = entry.file_name().into_string().map_err(|_| changed("a file name is not UTF-8"))?;
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        // `DirEntry::file_type` does not follow links, so a link is neither a file nor a directory here.
        let kind = entry.file_type().map_err(|_| changed("a file cannot be inspected"))?;
        if kind.is_dir() {
            walk(&entry.path(), &rel, depth + 1, out)?;
        } else if kind.is_file() {
            if out.files.len() >= MAX_FILES {
                return Err(changed("the registry copy has too many files"));
            }
            let mut data = Vec::new();
            let file = std::fs::File::open(entry.path()).map_err(|_| changed("a file cannot be opened"))?;
            file.take(MAX_TOTAL.saturating_sub(out.total).saturating_add(1)).read_to_end(&mut data).map_err(|_| changed("a file cannot be read"))?;
            out.total = out.total.saturating_add(data.len() as u64);
            if out.total > MAX_TOTAL {
                return Err(changed("the registry copy is too large"));
            }
            out.files.push((rel.clone(), hex(&Sha256::digest(&data))));
            if rel == SKILL_FILE {
                out.skill_md = Some(data);
            }
        } else {
            return Err(changed("the registry copy holds a link or a special file"));
        }
    }
    Ok(())
}

/// Recomputes `input_sha256` as `skillqa/intake.py` does and returns the bytes of `SKILL.md`.
fn verified_skill_md(dir: &Path, skill_id: &str) -> Result<Vec<u8>, SkillsError> {
    let source = dir.join("source");
    if !source.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(changed("the registry copy is missing"));
    }
    let mut out = Source::default();
    walk(&source, "", 0, &mut out)?;
    out.files.sort();
    let mut manifest = Sha256::new();
    for (path, hash) in &out.files {
        manifest.update(format!("{path}\0{hash}\n").as_bytes());
    }
    if hex(&manifest.finalize()) != skill_id {
        return Err(changed("the registry copy no longer matches the approved hash"));
    }
    out.skill_md.ok_or_else(|| changed("SKILL.md is missing"))
}

/// Loads an approved skill. `skill_id` is the full `input_sha256` the consumer pinned.
pub fn load(root: &Path, skill_id: &str) -> Result<LoadedSkill, SkillsError> {
    // A bad id stops here, before anything is read from a path made of it.
    let before = skill_state(root, skill_id)?;
    if before.problem == Some("SKILL_NOT_FOUND") {
        return Err(SkillsError::NotFound(skill_id.into()));
    }
    let data = verified_skill_md(&root.join(skill_id), skill_id);
    // The state is read again after the content: a quarantine that arrived meanwhile wins.
    let view = skill_state(root, skill_id)?;
    if view.problem == Some("SKILL_REPORT_MISSING") {
        return Err(refuse("SKILL_REPORT_MISSING", "no stored report; run skill.report first"));
    }
    if view.state != SkillState::Accepted {
        return Err(refuse("SKILL_NOT_ACCEPTED", view.problem.unwrap_or(view.state.as_str())));
    }
    let report_id = view.report_id.ok_or_else(|| refuse("SKILL_REPORT_MISSING", "no stored report; run skill.report first"))?;
    let data = data?;
    if data.len() > MAX_SKILL_MD {
        return Err(refuse("SKILL_TOO_LARGE", "SKILL.md is over the instruction size limit"));
    }
    let text = String::from_utf8(data).map_err(|_| refuse("SKILL_CONTENT_INVALID", "SKILL.md is not UTF-8"))?;
    let text =
        text.chars().filter(|c| matches!(c, '\n' | '\t') || (!c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))).collect();
    Ok(LoadedSkill { input_sha256: view.input_sha256, report_id, text })
}

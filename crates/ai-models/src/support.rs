//! The files beside the weights (CFA4-MODEL-MANAGER-001 15.3/D): which of them belong to a model,
//! and what a configuration asks a runtime to do. Nothing from a model folder is ever executed.

use std::fmt;
use std::io::Read;

use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::format::ModelFormat;
use crate::gguf::Verdict;
use crate::import::Finding;
use crate::manifest::{FileKind, FileRole, MAX_DATA_BYTES, MAX_INDEX_BYTES, is_safe_path};

/// What happens to one file of a model folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    /// It goes into the model; `scan` of its content still decides whether it is accepted.
    Include(FileKind, FileRole),
    LeftOut(LeftOut),
}

/// Why a file stays out of the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// Python, a shared object or a notebook.
    Code,
    Archive,
    /// Weights that run code on load: they must be converted first.
    PickleWeights,
    /// A hidden file, an unsafe path or a type CFA4 does not know.
    Unknown,
}

/// Decides about one file by its relative path. The content is checked separately.
pub fn classify(path: &str) -> Disposition {
    if !is_safe_path(path) {
        return Disposition::LeftOut(LeftOut::Unknown);
    }
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let kind = match extension.as_str() {
        "safetensors" => FileKind::Weights(ModelFormat::Safetensors),
        "gguf" => FileKind::Weights(ModelFormat::Gguf),
        "onnx" => FileKind::Weights(ModelFormat::Onnx),
        "basalt" => FileKind::Weights(ModelFormat::Basalt),
        "json" | "txt" | "model" | "jinja" | "md" | "spm" => FileKind::Data,
        "py" | "pyc" | "so" | "ipynb" => return Disposition::LeftOut(LeftOut::Code),
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" => return Disposition::LeftOut(LeftOut::Archive),
        "bin" | "pt" | "pth" | "ckpt" | "pkl" | "pickle" => return Disposition::LeftOut(LeftOut::PickleWeights),
        _ => return Disposition::LeftOut(LeftOut::Unknown),
    };
    Disposition::Include(kind, FileRole::of(path, kind))
}

/// Whether the only weights of this folder are pickle weights, so it needs conversion.
pub fn needs_conversion<'a>(paths: impl IntoIterator<Item = &'a str>) -> bool {
    let mut pickle = false;
    for path in paths {
        match classify(path) {
            Disposition::Include(FileKind::Weights(_), _) => return false,
            Disposition::LeftOut(LeftOut::PickleWeights) => pickle = true,
            _ => {}
        }
    }
    pickle
}

/// The verdict on one data file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportReport {
    pub verdict: Verdict,
    /// A warning keeps the verdict `clean`.
    pub findings: Vec<Finding>,
}

impl SupportReport {
    pub(crate) fn flag(&mut self, verdict: Verdict, id: &str, description: &str) {
        self.verdict = self.verdict.max(verdict);
        if !self.findings.iter().any(|f| f.id == id) {
            self.findings.push(Finding { id: id.to_owned(), severity: verdict.severity(), description: description.to_owned() });
        }
    }

    pub(crate) fn warn(&mut self, id: &str, description: &str) {
        if !self.findings.iter().any(|f| f.id == id) {
            self.findings.push(Finding { id: id.to_owned(), severity: crate::import::Severity::Medium, description: description.to_owned() });
        }
    }
}

/// Reads one data file and reports on it. A file that cannot be read, is too large or is not what
/// its extension says is an `error`.
pub fn inspect(path: &str, role: FileRole, reader: impl Read) -> SupportReport {
    let mut report = SupportReport { verdict: Verdict::Clean, findings: Vec::new() };
    let limit = if role == FileRole::Index { MAX_INDEX_BYTES } else { MAX_DATA_BYTES };
    let mut bytes = Vec::new();
    if reader.take(limit.saturating_add(1)).read_to_end(&mut bytes).is_err() {
        report.flag(Verdict::Error, "support-unreadable", "the file cannot be read");
        return report;
    }
    if bytes.len() as u64 > limit {
        report.flag(Verdict::Error, "support-too-large", "the data file is larger than the bound");
        return report;
    }
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".jinja") {
        template(&mut report, &bytes);
    } else if lower.ends_with(".json") && !parse(&mut report, role, &bytes) {
        report.flag(Verdict::Error, "support-json", "the file is not valid JSON");
    }
    report
}

/// Checks JSON without building it in memory. Only a configuration is searched: a vocabulary holds
/// any text, code included.
fn parse(report: &mut SupportReport, role: FileRole, bytes: &[u8]) -> bool {
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let read = if matches!(role, FileRole::Config | FileRole::Adapter) {
        Walk { report, template: false }.deserialize(&mut json)
    } else {
        IgnoredAny::deserialize(&mut json).map(|_| ())
    };
    read.and_then(|()| json.end()).is_ok()
}

fn template(report: &mut SupportReport, text: &[u8]) {
    for (verdict, id, description) in crate::template::check(text) {
        report.flag(verdict, &format!("support-{id}"), description);
    }
}

/// Marks of Python source in a configuration value: several libraries have run code they found
/// there (CVE-2025-23304, CVE-2026-22584).
const CODE_MARKERS: [&str; 6] = ["__import__", "eval(", "exec(", "os.system(", "subprocess.", "pickle.load"];

pub(crate) fn looks_like_python(text: &str) -> bool {
    CODE_MARKERS.iter().any(|m| text.contains(m))
        || text.lines().any(|line| {
            let line = line.trim();
            let module = |m: &str| !m.is_empty() && m.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'));
            line.strip_prefix("import ").is_some_and(module)
                || line.strip_prefix("from ").and_then(|r| r.split_once(" import ")).is_some_and(|(m, _)| module(m))
        })
}

/// One pass over a configuration; `template` is set below a `chat_template` key. The recursion is
/// bounded by serde_json's own depth limit.
struct Walk<'a> {
    report: &'a mut SupportReport,
    template: bool,
}

impl<'de> DeserializeSeed<'de> for Walk<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Walk<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, text: &str) -> Result<(), E> {
        if self.template {
            template(self.report, text.as_bytes());
        } else if looks_like_python(text) {
            self.report.flag(Verdict::Suspicious, "support-python-source", "the configuration holds Python source");
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(Walk { report: &mut *self.report, template: self.template })?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "_target_" => self.report.flag(Verdict::Suspicious, "support-target", "the configuration names code to run (_target_)"),
                "auto_map" | "trust_remote_code" => {
                    self.report.warn("support-remote-code", "the model asks for its own code, which CFA4 does not run");
                }
                _ => {}
            }
            let template = self.template || key == "chat_template";
            map.next_value_seed(Walk { report: &mut *self.report, template })?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "support_tests.rs"]
mod tests;

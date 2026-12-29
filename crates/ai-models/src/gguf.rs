//! GGUF inspection (CFA4-AGENTIC-INTELLIGENCE-001 §7.1, phase E3): reads the header, the metadata
//! and the tensor table of a model file and says whether it may be activated. It never loads the
//! model, never reads tensor data and never runs the chat template.
//!
//! Every number in the file is hostile: counts, lengths and offsets are bounded and checked, a
//! value the inspection cannot accept becomes a finding, never a panic or a large allocation.
//! A [`Verdict::Clean`] result means "no finding", not "harmless".

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ModelError;
use crate::import::{Finding, Severity};

/// Bounds of the inspection. A file beyond them is [`Verdict::Suspicious`], not parsed further.
pub const MAX_METADATA_ENTRIES: u64 = 65_536;
pub const MAX_TENSORS: u64 = 131_072;
pub const MAX_ARRAY_LEN: u64 = 16 * 1024 * 1024;
pub const MAX_STRING_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_CHAT_TEMPLATE_BYTES: u64 = 256 * 1024;
/// Largest header (metadata and tensor table) read from a file.
pub const MAX_HEADER_BYTES: u64 = 512 * 1024 * 1024;
const MAX_NAME_BYTES: u64 = 65_535;
const MAX_DIMS: u32 = 4;
const MAX_ALIGNMENT: u64 = 1024 * 1024;
const DEFAULT_ALIGNMENT: u64 = 32;

/// The result of an inspection, ordered from the best to the worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// No finding.
    Clean,
    /// Unusual content: quarantine, the user may approve this one file hash.
    Suspicious,
    /// Something is missing or cannot be verified: quarantine.
    Incomplete,
    /// The file cannot be read as GGUF: quarantine.
    Error,
    /// Content made to attack the reader: never loaded, no override.
    Malicious,
}

impl Verdict {
    fn severity(self) -> Severity {
        match self {
            Self::Clean => Severity::Low,
            Self::Incomplete => Severity::Medium,
            Self::Suspicious | Self::Error => Severity::High,
            Self::Malicious => Severity::Critical,
        }
    }
}

/// What the inspection read, for the record and for the model inspector view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GgufReport {
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
    pub version: u32,
    pub tensor_count: u64,
    pub metadata_count: u64,
    pub architecture: Option<String>,
    pub name: Option<String>,
    pub file_type: Option<u64>,
    pub context_length: Option<u64>,
    /// Shape of the model, for the memory estimate of the compatibility report.
    #[serde(default)]
    pub block_count: Option<u64>,
    #[serde(default)]
    pub embedding_length: Option<u64>,
    #[serde(default)]
    pub head_count: Option<u64>,
    #[serde(default)]
    pub head_count_kv: Option<u64>,
    pub parameter_count: u64,
    /// Tensors per element type, by the type's GGML name.
    pub tensor_types: BTreeMap<String, u64>,
    pub chat_template_bytes: Option<u64>,
    /// Shard number (from 0) and shard count of a split model.
    pub split: Option<(u64, u64)>,
}

/// llama.cpp's `llama_ftype` values (`general.file_type`): the float types are a precision, the
/// rest a quantization scheme. A value not listed here is unknown.
fn file_type_labels(file_type: u64) -> (Option<&'static str>, Option<&'static str>) {
    let precision = match file_type {
        0 => Some("f32"),
        1 => Some("f16"),
        32 => Some("bf16"),
        _ => None,
    };
    let quantization = match file_type {
        2 => "q4_0",
        3 => "q4_1",
        7 => "q8_0",
        8 => "q5_0",
        9 => "q5_1",
        10 => "q2_k",
        11 => "q3_k_s",
        12 => "q3_k_m",
        13 => "q3_k_l",
        14 => "q4_k_s",
        15 => "q4_k_m",
        16 => "q5_k_s",
        17 => "q5_k_m",
        18 => "q6_k",
        19 => "iq2_xxs",
        20 => "iq2_xs",
        21 => "q2_k_s",
        22 => "iq3_xs",
        23 => "iq3_xxs",
        24 => "iq1_s",
        25 => "iq4_nl",
        26 => "iq3_s",
        27 => "iq3_m",
        28 => "iq2_s",
        29 => "iq2_m",
        30 => "iq4_xs",
        31 => "iq1_m",
        36 => "tq1_0",
        37 => "tq2_0",
        38 => "mxfp4_moe",
        39 => "nvfp4",
        40 => "q1_0",
        41 => "q2_0",
        42 => "f8_e4m3",
        143 => "ptq1_0",
        _ => return (precision, None),
    };
    (precision, Some(quantization))
}

impl GgufReport {
    /// What the file says about itself, as `(precision, quantization)` for a model record
    /// (CFA4-NVIDIA-ADAPTIVE-INFERENCE-001 NAI-1, G2). Unknown stays `None`, never guessed, and a
    /// file the inspection could not read or calls malicious says nothing.
    pub fn declared_labels(&self) -> (Option<&'static str>, Option<&'static str>) {
        match (self.verdict, self.file_type) {
            (Verdict::Error | Verdict::Malicious, _) | (_, None) => (None, None),
            (_, Some(file_type)) => file_type_labels(file_type),
        }
    }

    fn empty() -> Self {
        Self {
            verdict: Verdict::Clean,
            findings: Vec::new(),
            version: 0,
            tensor_count: 0,
            metadata_count: 0,
            architecture: None,
            name: None,
            file_type: None,
            context_length: None,
            block_count: None,
            embedding_length: None,
            head_count: None,
            head_count_kv: None,
            parameter_count: 0,
            tensor_types: BTreeMap::new(),
            chat_template_bytes: None,
            split: None,
        }
    }

    /// Records a finding once per id and raises the verdict.
    fn flag(&mut self, verdict: Verdict, id: &str, description: impl Into<String>) {
        self.verdict = self.verdict.max(verdict);
        if !self.findings.iter().any(|f| f.id == id) {
            self.findings.push(Finding { id: id.to_owned(), severity: verdict.severity(), description: description.into() });
        }
    }
}

/// Why parsing stopped early.
struct Stop {
    verdict: Verdict,
    id: &'static str,
    description: &'static str,
}

const fn stop(verdict: Verdict, id: &'static str, description: &'static str) -> Stop {
    Stop { verdict, id, description }
}

const TRUNCATED: Stop = stop(Verdict::Incomplete, "gguf-truncated", "the file ends inside its header");
const BAD_VALUE: Stop = stop(Verdict::Error, "gguf-bad-value", "the header has a value GGUF does not define");

enum Fail {
    Stop(Stop),
    Io(io::Error),
}

impl From<Stop> for Fail {
    fn from(s: Stop) -> Self {
        Self::Stop(s)
    }
}

/// A reader that counts its position and refuses to pass the header bound.
struct Cursor<R> {
    inner: R,
    pos: u64,
}

impl<R: Read> Cursor<R> {
    fn account(&mut self, n: u64) -> Result<(), Fail> {
        let next = self.pos.checked_add(n).filter(|&p| p <= MAX_HEADER_BYTES);
        self.pos = next.ok_or(stop(Verdict::Suspicious, "gguf-header-too-large", "the header is larger than the inspection bound"))?;
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Fail> {
        self.account(N as u64)?;
        let mut buf = [0u8; N];
        self.inner.read_exact(&mut buf).map_err(read_error)?;
        Ok(buf)
    }

    fn u32(&mut self) -> Result<u32, Fail> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, Fail> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn skip(&mut self, n: u64) -> Result<(), Fail> {
        self.account(n)?;
        let read = io::copy(&mut self.inner.by_ref().take(n), &mut io::sink()).map_err(read_error)?;
        if read == n { Ok(()) } else { Err(TRUNCATED.into()) }
    }

    /// A length-prefixed string of at most `max` bytes. The buffer grows with what is really
    /// there, never with the declared length.
    fn bytes(&mut self, max: u64) -> Result<Vec<u8>, Fail> {
        let len = self.u64()?;
        if len > max {
            return Err(stop(Verdict::Suspicious, "gguf-string-too-long", "a string is longer than the inspection bound").into());
        }
        self.account(len)?;
        let mut buf = Vec::new();
        self.inner.by_ref().take(len).read_to_end(&mut buf).map_err(read_error)?;
        if buf.len() as u64 == len { Ok(buf) } else { Err(TRUNCATED.into()) }
    }
}

fn read_error(e: io::Error) -> Fail {
    if e.kind() == io::ErrorKind::UnexpectedEof { TRUNCATED.into() } else { Fail::Io(e) }
}

/// A metadata value; only what the inspection uses is kept.
enum Value {
    Unsigned(u64),
    Text(Vec<u8>),
    Other,
}

const T_STRING: u32 = 8;
const T_ARRAY: u32 = 9;

/// Size of a fixed-width value type.
fn width(kind: u32) -> Option<u64> {
    match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

fn value<R: Read>(c: &mut Cursor<R>, kind: u32) -> Result<Value, Fail> {
    Ok(match kind {
        0 => Value::Unsigned(u64::from(u8::from_le_bytes(c.array()?))),
        2 => Value::Unsigned(u64::from(u16::from_le_bytes(c.array()?))),
        4 => Value::Unsigned(u64::from(c.u32()?)),
        10 => Value::Unsigned(c.u64()?),
        T_STRING => Value::Text(c.bytes(MAX_STRING_BYTES)?),
        T_ARRAY => {
            let element = c.u32()?;
            let len = c.u64()?;
            if len > MAX_ARRAY_LEN {
                return Err(stop(Verdict::Suspicious, "gguf-array-too-long", "an array is longer than the inspection bound").into());
            }
            if element == T_STRING {
                for _ in 0..len {
                    let n = c.u64()?;
                    if n > MAX_STRING_BYTES {
                        return Err(stop(Verdict::Suspicious, "gguf-string-too-long", "a string is longer than the inspection bound").into());
                    }
                    c.skip(n)?;
                }
            } else {
                // Nested arrays are not used by any model format: no recursion.
                let each = width(element).ok_or(BAD_VALUE)?;
                c.skip(len.saturating_mul(each))?;
            }
            Value::Other
        }
        other => {
            c.skip(width(other).ok_or(BAD_VALUE)?)?;
            Value::Other
        }
    })
}

/// Elements per block and bytes per block of a GGML tensor type (facts as in ggml's type table).
fn tensor_type(id: u32) -> Option<(&'static str, u64, u64)> {
    Some(match id {
        0 => ("F32", 1, 4),
        1 => ("F16", 1, 2),
        2 => ("Q4_0", 32, 18),
        3 => ("Q4_1", 32, 20),
        6 => ("Q5_0", 32, 22),
        7 => ("Q5_1", 32, 24),
        8 => ("Q8_0", 32, 34),
        9 => ("Q8_1", 32, 40),
        10 => ("Q2_K", 256, 84),
        11 => ("Q3_K", 256, 110),
        12 => ("Q4_K", 256, 144),
        13 => ("Q5_K", 256, 176),
        14 => ("Q6_K", 256, 210),
        15 => ("Q8_K", 256, 292),
        16 => ("IQ2_XXS", 256, 66),
        17 => ("IQ2_XS", 256, 74),
        18 => ("IQ3_XXS", 256, 98),
        19 => ("IQ1_S", 256, 50),
        20 => ("IQ4_NL", 32, 18),
        21 => ("IQ3_S", 256, 110),
        22 => ("IQ2_S", 256, 82),
        23 => ("IQ4_XS", 256, 136),
        24 => ("I8", 1, 1),
        25 => ("I16", 1, 2),
        26 => ("I32", 1, 4),
        27 => ("I64", 1, 8),
        28 => ("F64", 1, 8),
        29 => ("IQ1_M", 256, 56),
        30 => ("BF16", 1, 2),
        34 => ("TQ1_0", 256, 54),
        35 => ("TQ2_0", 256, 66),
        39 => ("MXFP4", 32, 17),
        40 => ("NVFP4", 64, 36),
        41 => ("Q1_0", 128, 18),
        _ => return None,
    })
}

/// The numeric metadata kept for the report, after the architecture's name.
const SHAPE_KEYS: [&str; 5] = [".context_length", ".block_count", ".embedding_length", ".attention.head_count", ".attention.head_count_kv"];

/// Template text that reaches into the interpreter (server-side template injection).
const ESCAPE_MARKERS: [&str; 6] = ["__subclasses__", "__globals__", "__builtins__", "__import__", "__mro__", "__base__"];

fn check_template(report: &mut GgufReport, template: &[u8]) {
    report.chat_template_bytes = Some(template.len() as u64);
    if template.len() as u64 > MAX_CHAT_TEMPLATE_BYTES {
        report.flag(Verdict::Suspicious, "gguf-template-too-long", "the chat template is longer than the inspection bound");
    }
    let Ok(text) = std::str::from_utf8(template) else {
        report.flag(Verdict::Suspicious, "gguf-template-not-utf8", "the chat template is not valid UTF-8");
        return;
    };
    if ESCAPE_MARKERS.iter().any(|m| text.contains(m)) {
        report.flag(Verdict::Malicious, "gguf-template-escape", "the chat template reaches into the template interpreter");
    } else if text.contains("__") {
        report.flag(Verdict::Suspicious, "gguf-template-dunder", "the chat template uses internal (double underscore) names");
    }
}

struct Tensor {
    offset: u64,
    bytes: Option<u64>,
}

fn parse<R: Read>(c: &mut Cursor<R>, file_len: u64, r: &mut GgufReport) -> Result<(), Fail> {
    if &c.array::<4>()? != b"GGUF" {
        return Err(stop(Verdict::Error, "gguf-magic", "not a GGUF file").into());
    }
    r.version = c.u32()?;
    match r.version {
        2 | 3 => {}
        1 => return Err(stop(Verdict::Incomplete, "gguf-v1", "GGUF version 1 is obsolete and is not inspected").into()),
        _ => return Err(stop(Verdict::Error, "gguf-version", "unknown GGUF version or byte order").into()),
    }
    r.tensor_count = c.u64()?;
    r.metadata_count = c.u64()?;
    if r.tensor_count > MAX_TENSORS || r.metadata_count > MAX_METADATA_ENTRIES {
        return Err(stop(Verdict::Suspicious, "gguf-counts", "more tensors or metadata entries than the inspection bound").into());
    }

    let mut keys = BTreeSet::new();
    let mut alignment = DEFAULT_ALIGNMENT;
    let (mut split_no, mut split_count) = (None, None);
    let mut shape = BTreeMap::new();
    for _ in 0..r.metadata_count {
        let key = c.bytes(MAX_NAME_BYTES)?;
        let kind = c.u32()?;
        let v = value(c, kind)?;
        let Ok(key) = String::from_utf8(key) else {
            r.flag(Verdict::Suspicious, "gguf-key-not-utf8", "a metadata key is not valid UTF-8");
            continue;
        };
        match (key.as_str(), v) {
            ("general.architecture", Value::Text(t)) => r.architecture = String::from_utf8(t).ok(),
            ("general.name", Value::Text(t)) => r.name = String::from_utf8(t).ok(),
            ("general.file_type", Value::Unsigned(n)) => r.file_type = Some(n),
            ("general.alignment", Value::Unsigned(n)) => alignment = n,
            ("split.no", Value::Unsigned(n)) => split_no = Some(n),
            ("split.count", Value::Unsigned(n)) => split_count = Some(n),
            (k, Value::Text(t)) if k == "tokenizer.chat_template" || k.starts_with("tokenizer.chat_template.") => check_template(r, &t),
            (k, Value::Unsigned(n)) if SHAPE_KEYS.iter().any(|s| k.ends_with(s)) => {
                shape.insert(k.to_owned(), n);
            }
            _ => {}
        }
        if !keys.insert(key) {
            r.flag(Verdict::Suspicious, "gguf-duplicate-key", "a metadata key occurs twice");
        }
    }
    if let Some(a) = &r.architecture {
        let [context, blocks, embedding, heads, kv_heads] = SHAPE_KEYS.map(|s| shape.get(&format!("{a}{s}")).copied().filter(|n| *n > 0));
        (r.context_length, r.block_count, r.embedding_length, r.head_count, r.head_count_kv) = (context, blocks, embedding, heads, kv_heads);
    }
    if r.architecture.is_none() {
        r.flag(Verdict::Incomplete, "gguf-no-architecture", "general.architecture is missing");
    }
    if let Some(count) = split_count {
        let no = split_no.unwrap_or(0);
        r.split = Some((no, count));
        if count == 0 || no >= count {
            r.flag(Verdict::Suspicious, "gguf-split", "the shard number does not fit the shard count");
        }
    }
    if !alignment.is_power_of_two() || alignment > MAX_ALIGNMENT {
        r.flag(Verdict::Suspicious, "gguf-alignment", "general.alignment is not a small power of two");
        alignment = DEFAULT_ALIGNMENT;
    }

    let mut names = BTreeSet::new();
    let mut tensors = Vec::new();
    for _ in 0..r.tensor_count {
        let name = c.bytes(MAX_NAME_BYTES)?;
        let n_dims = c.u32()?;
        if n_dims > MAX_DIMS {
            return Err(stop(Verdict::Error, "gguf-dimensions", "a tensor has more than four dimensions").into());
        }
        let mut elements: Option<u64> = Some(1);
        let mut row = 1u64;
        for i in 0..n_dims {
            let d = c.u64()?;
            if i == 0 {
                row = d;
            }
            elements = elements.and_then(|e| e.checked_mul(d));
        }
        let kind = c.u32()?;
        let offset = c.u64()?;
        if !names.insert(name) {
            r.flag(Verdict::Suspicious, "gguf-duplicate-tensor", "a tensor name occurs twice");
        }
        let Some(elements) = elements else {
            r.flag(Verdict::Malicious, "gguf-size-overflow", "a tensor's size overflows");
            continue;
        };
        r.parameter_count = r.parameter_count.saturating_add(elements);
        let bytes = match tensor_type(kind) {
            Some((type_name, block, size)) => {
                *r.tensor_types.entry(type_name.to_owned()).or_default() += 1;
                if !row.is_multiple_of(block) {
                    r.flag(Verdict::Suspicious, "gguf-block", "a tensor row is not a whole number of blocks");
                }
                let bytes = (elements / block).checked_mul(size);
                if bytes.is_none() {
                    r.flag(Verdict::Malicious, "gguf-size-overflow", "a tensor's size overflows");
                }
                bytes
            }
            None => {
                r.flag(Verdict::Incomplete, "gguf-tensor-type", "a tensor type is unknown, its size cannot be verified");
                None
            }
        };
        if !offset.is_multiple_of(alignment) {
            r.flag(Verdict::Suspicious, "gguf-offset-alignment", "a tensor offset is not aligned");
        }
        tensors.push(Tensor { offset, bytes });
    }

    // Tensor offsets are relative to the first aligned byte after the header.
    let data_start = c.pos.checked_next_multiple_of(alignment).unwrap_or(u64::MAX);
    tensors.sort_by_key(|t| t.offset);
    let mut previous_end = 0u64;
    for t in &tensors {
        let Some(end) = t.offset.checked_add(t.bytes.unwrap_or(0)) else {
            r.flag(Verdict::Malicious, "gguf-offset-overflow", "a tensor offset overflows");
            continue;
        };
        if t.offset < previous_end {
            r.flag(Verdict::Suspicious, "gguf-overlap", "two tensors share file bytes");
        }
        previous_end = previous_end.max(end);
        if data_start.checked_add(end).is_none_or(|e| e > file_len) {
            r.flag(Verdict::Incomplete, "gguf-tensor-outside-file", "a tensor reaches past the end of the file");
        }
    }
    Ok(())
}

/// Inspects a GGUF stream of `file_len` bytes. Only read errors of the stream are `Err`;
/// everything wrong with the content is in the report.
pub fn inspect_reader(reader: impl Read, file_len: u64) -> Result<GgufReport, ModelError> {
    let mut report = GgufReport::empty();
    let mut cursor = Cursor { inner: reader, pos: 0 };
    match parse(&mut cursor, file_len, &mut report) {
        Ok(()) => {}
        Err(Fail::Stop(s)) => report.flag(s.verdict, s.id, s.description),
        Err(Fail::Io(e)) => return Err(ModelError::Io(e.to_string())),
    }
    Ok(report)
}

/// Inspects a GGUF file.
pub fn inspect(path: &Path) -> Result<GgufReport, ModelError> {
    // checked before the open: opening a pipe would wait for its writer
    if !std::fs::metadata(path).map_err(|e| ModelError::Io(e.to_string()))?.is_file() {
        return Err(ModelError::Io("not a regular file".into()));
    }
    let file = File::open(path).map_err(|e| ModelError::Io(e.to_string()))?;
    let len = file.metadata().map_err(|e| ModelError::Io(e.to_string()))?.len();
    inspect_reader(BufReader::new(file), len)
}

#[cfg(test)]
#[path = "gguf_tests.rs"]
mod tests;

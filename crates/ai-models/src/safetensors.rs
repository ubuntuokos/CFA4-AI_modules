//! SafeTensors inspection (CFA4-MODEL-MANAGER-001 §15.3/A, work package ST-1): reads the header and
//! says whether the file may be activated. Tensor data is never read and nothing is mapped.
//!
//! The format is read by the official `safetensors` crate ([`Metadata`]); this module first walks
//! the header itself for the rules the crate does not enforce (duplicate keys, bounded counts,
//! names and ranks, a bounded product of the non-zero dimensions) and to name what is wrong.
//! Every number in the file is hostile. [`Verdict::Clean`] means "no finding", not "harmless".

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use safetensors::Dtype;
use safetensors::tensor::Metadata;
use serde::de::{self, DeserializeSeed, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::error::ModelError;
use crate::format::SAFETENSORS_MAX_HEADER;
use crate::gguf::Verdict;
use crate::import::{Finding, Severity};

/// Most tensors one file may hold (the same bound as for GGUF).
pub const MAX_TENSORS: usize = 131_072;
/// Longest tensor name or metadata key, in bytes.
pub const MAX_NAME_BYTES: usize = 1024;
/// Highest tensor rank.
pub const MAX_DIMS: usize = 16;
/// `__metadata__` entries kept in a report, and the characters kept of each value.
const MAX_REPORT_KEYS: usize = 128;
const MAX_REPORT_VALUE_CHARS: usize = 256;
const METADATA_KEY: &str = "__metadata__";

/// The bounds of one inspection. A caller may only need narrower ones than the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_header_bytes: u64,
    pub max_tensors: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_header_bytes: SAFETENSORS_MAX_HEADER, max_tensors: MAX_TENSORS }
    }
}

/// Tensors of one element type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtypeStat {
    pub tensors: u64,
    pub bytes: u64,
}

/// What the inspection read, for the record and for the model inspector view. The counts are
/// only meaningful when the verdict is [`Verdict::Clean`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetensorsReport {
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
    pub header_bytes: u64,
    pub data_bytes: u64,
    pub tensor_count: u64,
    pub parameter_count: u64,
    pub largest_tensor_bytes: u64,
    /// By the element type's safetensors name.
    pub dtypes: BTreeMap<String, DtypeStat>,
    /// `__metadata__`, bounded and with long values cut.
    pub metadata: BTreeMap<String, String>,
}

impl SafetensorsReport {
    fn new() -> Self {
        Self {
            verdict: Verdict::Clean,
            findings: Vec::new(),
            header_bytes: 0,
            data_bytes: 0,
            tensor_count: 0,
            parameter_count: 0,
            largest_tensor_bytes: 0,
            dtypes: BTreeMap::new(),
            metadata: BTreeMap::new(),
        }
    }

    fn flag(&mut self, stop: Stop) {
        let severity = match stop.verdict {
            Verdict::Clean => Severity::Low,
            Verdict::Incomplete => Severity::Medium,
            Verdict::Suspicious | Verdict::Error => Severity::High,
            Verdict::Malicious => Severity::Critical,
        };
        self.verdict = self.verdict.max(stop.verdict);
        self.findings.push(Finding { id: stop.id.to_owned(), severity, description: stop.description });
    }
}

/// The first rule a file broke.
struct Stop {
    verdict: Verdict,
    id: &'static str,
    description: String,
}

fn stop(verdict: Verdict, id: &'static str, description: impl Into<String>) -> Stop {
    Stop { verdict, id, description: description.into() }
}

/// A tensor name as shown in a finding: hostile names are cut and their control characters escaped.
fn shown(name: &str) -> String {
    name.chars().take(80).flat_map(char::escape_debug).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    dtype: Dtype,
    shape: Vec<u64>,
    data_offsets: [u64; 2],
}

/// The header as this module reads it. `stop` holds a broken rule found while reading.
#[derive(Default)]
struct Walk {
    tensors: Vec<(String, Entry)>,
    metadata: BTreeMap<String, String>,
    /// A `__metadata__` entry holds something a library could run.
    code: bool,
    stop: Option<Stop>,
    max_tensors: usize,
}

struct Header<'a>(&'a mut Walk);

impl<'de> DeserializeSeed<'de> for Header<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Header<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a safetensors header object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let walk = self.0;
        let mut seen = BTreeSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if name.len() > MAX_NAME_BYTES {
                return halt(walk, stop(Verdict::Error, "st.name", "a tensor name is too long"));
            }
            if !seen.insert(name.clone()) {
                return halt(walk, stop(Verdict::Error, "st.duplicate_key", format!("duplicate key `{}`", shown(&name))));
            }
            if name == METADATA_KEY {
                map.next_value_seed(Strings(walk))?;
                continue;
            }
            if walk.tensors.len() >= walk.max_tensors {
                return halt(walk, stop(Verdict::Error, "st.too_many_tensors", "too many tensors"));
            }
            let entry: Entry = map.next_value()?;
            if entry.shape.len() > MAX_DIMS {
                return halt(walk, stop(Verdict::Error, "st.rank", format!("`{}` has too many dimensions", shown(&name))));
            }
            walk.tensors.push((name, entry));
        }
        Ok(())
    }
}

/// `__metadata__`: a map from string to string, with unique keys.
struct Strings<'a>(&'a mut Walk);

impl<'de> DeserializeSeed<'de> for Strings<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Strings<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map of strings in __metadata__")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let walk = self.0;
        let mut seen = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if key.len() > MAX_NAME_BYTES {
                return halt(walk, stop(Verdict::Error, "st.name", "a metadata key is too long"));
            }
            if !seen.insert(key.clone()) {
                return halt(walk, stop(Verdict::Error, "st.duplicate_key", format!("duplicate key `{}`", shown(&key))));
            }
            let value: String = map.next_value()?;
            walk.code |= key == "_target_" || value.contains("\"_target_\"") || crate::support::looks_like_python(&value);
            if walk.metadata.len() < MAX_REPORT_KEYS {
                walk.metadata.insert(key, value.chars().take(MAX_REPORT_VALUE_CHARS).collect());
            }
        }
        Ok(())
    }
}

/// Ends the walk: the reason is kept in the walk, the error only unwinds serde.
fn halt<E: de::Error>(walk: &mut Walk, reason: Stop) -> Result<(), E> {
    walk.stop = Some(reason);
    Err(E::custom("stopped"))
}

fn parse(header: &[u8], limits: Limits) -> Result<Walk, Stop> {
    if header.first() != Some(&b'{') {
        return Err(stop(Verdict::Error, "st.header", "the header does not start with `{`"));
    }
    let mut walk = Walk { max_tensors: limits.max_tensors, ..Walk::default() };
    let mut de = serde_json::Deserializer::from_slice(header);
    let result = Header(&mut walk).deserialize(&mut de).and_then(|()| de.end());
    if let Some(reason) = walk.stop.take() {
        return Err(reason);
    }
    result.map_err(|e| stop(Verdict::Error, "st.header", format!("the header is not a valid safetensors header: {e}")))?;
    Ok(walk)
}

/// Sizes and offsets: every tensor has exactly the bytes its shape needs, and together they cover
/// the data area with no hole, overlap or leftover.
fn layout(walk: &Walk, data_len: u64, report: &mut SafetensorsReport) -> Result<(), Stop> {
    let mut spans: Vec<(u64, u64, &str)> = Vec::with_capacity(walk.tensors.len());
    for (name, t) in &walk.tensors {
        let [begin, end] = t.data_offsets;
        let outside = || stop(Verdict::Malicious, "st.offsets", format!("`{}` points outside the file", shown(name)));
        if begin > end || end > data_len {
            return Err(outside());
        }
        let overflow = || stop(Verdict::Malicious, "st.overflow", format!("the size of `{}` overflows", shown(name)));
        // The non-zero dimensions are bounded even in an empty tensor: readers derive strides.
        let nonzero = t.shape.iter().filter(|d| **d != 0).try_fold(1u64, |a, d| a.checked_mul(*d)).ok_or_else(overflow)?;
        let elements = if t.shape.contains(&0) { 0 } else { nonzero };
        let bits = nonzero.checked_mul(t.dtype.bitsize() as u64).ok_or_else(overflow)?;
        let bits = if elements == 0 { 0 } else { bits };
        if bits % 8 != 0 || bits / 8 != end - begin {
            return Err(stop(Verdict::Error, "st.size", format!("`{}`: shape and type do not give its byte count", shown(name))));
        }
        spans.push((begin, end, name));
        report.parameter_count = report.parameter_count.saturating_add(elements);
        report.largest_tensor_bytes = report.largest_tensor_bytes.max(end - begin);
        let stat = report.dtypes.entry(format!("{:?}", t.dtype)).or_default();
        stat.tensors = stat.tensors.saturating_add(1);
        stat.bytes = stat.bytes.saturating_add(end - begin);
    }
    spans.sort_unstable();
    let mut cursor = 0u64;
    for (begin, end, name) in spans {
        if begin < cursor {
            return Err(stop(Verdict::Malicious, "st.overlap", format!("`{}` overlaps another tensor", shown(name))));
        }
        if begin > cursor {
            return Err(stop(Verdict::Error, "st.hole", format!("unused bytes before `{}`", shown(name))));
        }
        cursor = end;
    }
    if cursor != data_len {
        return Err(stop(Verdict::Error, "st.trailing", "unused bytes after the last tensor"));
    }
    Ok(())
}

fn run(mut reader: impl Read, file_len: u64, limits: Limits, report: &mut SafetensorsReport, names: &mut Vec<TensorInfo>) -> io::Result<Option<Stop>> {
    let mut len = [0u8; 8];
    if file_len < 8 {
        return Ok(Some(stop(Verdict::Incomplete, "st.truncated", "shorter than the 8-byte header length")));
    }
    reader.read_exact(&mut len)?;
    let header_len = u64::from_le_bytes(len);
    if header_len == 0 || header_len > limits.max_header_bytes {
        return Ok(Some(stop(Verdict::Error, "st.header_size", "the header length is zero or too large")));
    }
    let Some(data_len) = (file_len - 8).checked_sub(header_len) else {
        return Ok(Some(stop(Verdict::Incomplete, "st.truncated", "the file ends inside the header")));
    };
    report.header_bytes = header_len;
    report.data_bytes = data_len;
    // Bounded by the file and the limit; grows with what is really there.
    let mut header = Vec::new();
    reader.take(header_len).read_to_end(&mut header)?;
    if header.len() as u64 != header_len {
        return Ok(Some(stop(Verdict::Incomplete, "st.truncated", "the file ends inside the header")));
    }
    let walk = match parse(&header, limits) {
        Ok(w) => w,
        Err(s) => return Ok(Some(s)),
    };
    report.tensor_count = walk.tensors.len() as u64;
    if let Err(s) = layout(&walk, data_len, report) {
        return Ok(Some(s));
    }
    report.metadata = walk.metadata;
    // The official reader has the last word on what the format is.
    match serde_json::from_slice::<Metadata>(&header) {
        Ok(m) if m.data_len() as u64 == data_len => {
            *names = walk.tensors.into_iter().map(|(name, t)| TensorInfo { name, dtype: format!("{:?}", t.dtype), shape: t.shape }).collect();
            Ok(walk.code.then(|| stop(Verdict::Suspicious, "st.metadata_code", "`__metadata__` names code to run or holds Python source")))
        }
        Ok(_) => Ok(Some(stop(Verdict::Error, "st.trailing", "the tensors do not cover the data area"))),
        Err(e) => Ok(Some(stop(Verdict::Error, "st.rejected", format!("the safetensors reader refused the header: {e}")))),
    }
}

/// Inspects `file_len` bytes of `reader`; only the header is consumed.
pub fn inspect_reader(reader: impl Read, file_len: u64, limits: Limits) -> Result<SafetensorsReport, ModelError> {
    inspect_tensors(reader, file_len, limits).map(|(report, _)| report)
}

/// [`inspect_reader`] that also gives the tensor names, for the check against a shard index. The
/// list is empty when the header broke a structural rule.
pub fn inspect_tensors(reader: impl Read, file_len: u64, limits: Limits) -> Result<(SafetensorsReport, Vec<String>), ModelError> {
    let (report, tensors) = inspect_shapes(reader, file_len, limits)?;
    Ok((report, tensors.into_iter().map(|(name, _)| name).collect()))
}

/// The name and the shape of each tensor of a header.
pub type TensorShapes = Vec<(String, Vec<u64>)>;

/// [`inspect_tensors`] with the shapes, for the check of an adapter against its base model.
pub fn inspect_shapes(reader: impl Read, file_len: u64, limits: Limits) -> Result<(SafetensorsReport, TensorShapes), ModelError> {
    let (report, tensors) = inspect_listing(reader, file_len, limits)?;
    Ok((report, tensors.into_iter().map(|t| (t.name, t.shape)).collect()))
}

/// One tensor of a header, as the tensor list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TensorInfo {
    pub name: String,
    /// The element type's safetensors name.
    pub dtype: String,
    pub shape: Vec<u64>,
}

/// [`inspect_reader`] with every tensor of the header. The list is empty when the header broke a
/// structural rule.
pub fn inspect_listing(reader: impl Read, file_len: u64, limits: Limits) -> Result<(SafetensorsReport, Vec<TensorInfo>), ModelError> {
    let mut report = SafetensorsReport::new();
    let mut names = Vec::new();
    match run(reader, file_len, limits, &mut report, &mut names) {
        Ok(None) => {}
        Ok(Some(s)) => report.flag(s),
        Err(e) => return Err(ModelError::Io(e.to_string())),
    }
    Ok((report, names))
}

/// Inspects the file at `path` with the default limits.
pub fn inspect(path: &Path) -> Result<SafetensorsReport, ModelError> {
    inspect_with(path, Limits::default())
}

/// Inspects the file at `path`.
pub fn inspect_with(path: &Path, limits: Limits) -> Result<SafetensorsReport, ModelError> {
    let io = |e: io::Error| ModelError::Io(e.to_string());
    let file = File::open(path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    inspect_reader(file, len, limits)
}

#[cfg(test)]
#[path = "safetensors_tests.rs"]
mod tests;

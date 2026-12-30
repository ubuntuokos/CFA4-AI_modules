//! A sharded model (CFA4-MODEL-MANAGER-001 15.3/C): the `weight_map` of a `*.safetensors.index.json`
//! against the headers of the shards. The index is a claim; only the headers say what is there.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;
use serde::de::{self, MapAccess, Visitor};

use crate::gguf::Verdict;
use crate::manifest::MAX_INDEX_BYTES;
use crate::support::SupportReport;

/// What one shard really holds, from [`crate::safetensors::inspect_tensors`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shard {
    pub tensors: BTreeSet<String>,
    pub data_bytes: u64,
}

#[derive(Deserialize)]
struct Index {
    #[serde(default)]
    metadata: Option<IndexMetadata>,
    weight_map: WeightMap,
}

#[derive(Deserialize)]
struct IndexMetadata {
    #[serde(default)]
    total_size: Option<serde_json::Value>,
}

/// Tensor name to shard file name, refusing a name listed twice.
struct WeightMap(BTreeMap<String, String>);

impl<'de> Deserialize<'de> for WeightMap {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Unique;
        impl<'de> Visitor<'de> for Unique {
            type Value = WeightMap;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map from tensor name to shard file")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<WeightMap, A::Error> {
                let mut out = BTreeMap::new();
                while let Some((tensor, shard)) = map.next_entry::<String, String>()? {
                    if out.insert(tensor, shard).is_some() {
                        return Err(de::Error::custom("a tensor is listed twice"));
                    }
                }
                Ok(WeightMap(out))
            }
        }
        d.deserialize_map(Unique)
    }
}

/// Checks the index at `index_path` (relative to the model folder) against `shards`, keyed by their
/// relative paths. A shard is looked for only in the index's own folder. A missing shard is
/// `incomplete`, every other disagreement an `error`; a wrong `total_size` only warns, as loading
/// does not depend on it.
pub fn check_index(index_path: &str, index: &[u8], shards: &BTreeMap<String, Shard>) -> SupportReport {
    let mut report = SupportReport { verdict: Verdict::Clean, findings: Vec::new() };
    let index = match serde_json::from_slice::<Index>(index) {
        Ok(i) if index.len() as u64 <= MAX_INDEX_BYTES && !i.weight_map.0.is_empty() => i,
        _ => {
            report.flag(Verdict::Error, "shard-index", "not a shard index");
            return report;
        }
    };
    let folder = index_path.rsplit_once('/').map(|(f, _)| f);
    let path = |name: &str| folder.map_or_else(|| name.to_owned(), |f| format!("{f}/{name}"));

    let mut listed: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (tensor, shard) in &index.weight_map.0 {
        if shard.contains(['/', '\\']) || shard.starts_with('.') || !shard.ends_with(".safetensors") {
            report.flag(Verdict::Error, "shard-name", "the index names a file outside its own folder or not a safetensors file");
            return report;
        }
        listed.entry(shard).or_default().insert(tensor);
    }

    let mut total = 0u64;
    let mut all_present = true;
    for (name, expected) in listed {
        let Some(shard) = shards.get(&path(name)) else {
            report.flag(Verdict::Incomplete, "shard-missing", "a shard the index names is missing");
            all_present = false;
            continue;
        };
        total = total.saturating_add(shard.data_bytes);
        if !expected.iter().all(|t| shard.tensors.contains(*t)) {
            report.flag(Verdict::Error, "shard-tensor-missing", "a shard does not hold a tensor the index places in it");
        }
        if !shard.tensors.iter().all(|t| expected.contains(t.as_str())) {
            report.flag(Verdict::Error, "shard-tensor-extra", "a shard holds a tensor the index does not place in it");
        }
    }
    let claimed = index.metadata.and_then(|m| m.total_size);
    if all_present && claimed.is_some_and(|c| c.as_u64() != Some(total)) {
        report.warn("shard-total-size", "the total size in the index differs from the shards");
    }
    report
}

#[cfg(test)]
#[path = "shards_tests.rs"]
mod tests;

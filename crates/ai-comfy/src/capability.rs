//! The capability ids of ComfyUI's node classes (CU-F3/F4): the worker reports one per node and an
//! imported workflow is mapped to them.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// The implementation that runs a workflow.
pub const WORKFLOW_IMPL: &str = "comfy-workflow";
/// Most node capabilities reported.
const MAX_NODES: usize = 10_000;

/// The capability id of a node class: `comfy-` and the class in the protocol's id alphabet.
pub fn node_impl(class: &str) -> String {
    let mut out = String::from("comfy-");
    for c in class.chars() {
        if out.len() >= 64 {
            break;
        }
        match c {
            c if c.is_ascii_alphanumeric() => out.push(c.to_ascii_lowercase()),
            _ if out.ends_with('-') => {}
            _ => out.push('-'),
        }
    }
    out
}

/// Capability id to node class, for the classes of `/object_info`. Classes that map to the same id
/// get a number.
pub fn node_impls(object_info: &Value) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(classes) = object_info.as_object() else { return map };
    let sorted: BTreeSet<&String> = classes.keys().collect();
    for class in sorted.into_iter().take(MAX_NODES) {
        let base = node_impl(class);
        let mut id = base.clone();
        let mut n = 2u32;
        while id == WORKFLOW_IMPL || map.contains_key(&id) {
            let suffix = format!("-{n}");
            id = format!("{}{suffix}", base.get(..64usize.saturating_sub(suffix.len())).unwrap_or(&base));
            n = n.saturating_add(1);
        }
        map.insert(id, class.clone());
    }
    map
}

//! Import of a ComfyUI workflow in API format (CU-F4). The file is untrusted: it is bounded, and
//! checked against the running ComfyUI's `/object_info` before anything is queued. A missing model
//! becomes a suggestion for the user; nothing is ever downloaded here.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::capability::node_impls;

/// Largest workflow file.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Most nodes of one workflow.
pub const MAX_NODES: usize = 2_000;
/// Most inputs of one node.
const MAX_INPUTS: usize = 256;
/// Most problems collected.
const MAX_PROBLEMS: usize = 100;
/// File name endings of model weights.
const MODEL_ENDINGS: &[&str] = &[".safetensors", ".sft", ".ckpt", ".pt", ".pth", ".bin", ".gguf", ".onnx"];

/// Why a file is not a workflow at all.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WorkflowError {
    #[error("the workflow is larger than {MAX_BYTES} bytes")]
    TooLarge,
    #[error("the workflow has more than {MAX_NODES} nodes")]
    TooManyNodes,
    #[error("not a workflow in API format: {0}")]
    Format(String),
}

#[derive(Debug, Clone)]
struct Node {
    class: String,
    inputs: Map<String, Value>,
}

/// A parsed workflow: node id to class and inputs.
#[derive(Debug, Clone)]
pub struct Workflow {
    nodes: BTreeMap<String, Node>,
}

/// A problem that makes the workflow unusable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Problem {
    UnknownNode { node: String, class: String },
    BrokenLink { node: String, input: String },
    Cycle { node: String },
    UnsafeModelPath { node: String, input: String },
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownNode { node, class } => write!(f, "node {node}: unknown node type `{class}`"),
            Self::BrokenLink { node, input } => write!(f, "node {node}: input `{input}` is not a link to an output"),
            Self::Cycle { node } => write!(f, "node {node} is part of a cycle"),
            Self::UnsafeModelPath { node, input } => write!(f, "node {node}: input `{input}` names a path outside the model store"),
        }
    }
}

/// The suggestion card of a model the workflow needs and ComfyUI does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingModel {
    pub node: String,
    pub class: String,
    pub input: String,
    pub file: String,
    /// The folder of the model store it belongs to, when the input tells.
    pub folder: Option<&'static str>,
}

/// What the check found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub problems: Vec<Problem>,
    pub missing_models: Vec<MissingModel>,
    /// The node capabilities the workflow uses.
    pub capabilities: BTreeSet<String>,
}

impl Report {
    pub fn runnable(&self) -> bool {
        self.problems.is_empty() && self.missing_models.is_empty()
    }
}

fn format(message: impl Into<String>) -> WorkflowError {
    WorkflowError::Format(message.into())
}

/// A short form of a name from the file, for messages.
fn short(s: &str) -> String {
    s.chars().take(128).collect()
}

fn folder_of(input: &str) -> Option<&'static str> {
    match input {
        "ckpt_name" => Some("checkpoints"),
        "lora_name" => Some("loras"),
        "vae_name" => Some("vae"),
        "unet_name" => Some("diffusion_models"),
        "clip_name" | "clip_name1" | "clip_name2" | "clip_name3" => Some("text_encoders"),
        "control_net_name" => Some("controlnet"),
        _ => None,
    }
}

/// The choices of a combo input, in either form ComfyUI uses.
fn choices(spec: &Value) -> Option<&Vec<Value>> {
    match spec.get(0)? {
        Value::Array(list) => Some(list),
        Value::String(kind) if kind == "COMBO" => spec.get(1)?.get("options")?.as_array(),
        _ => None,
    }
}

impl Workflow {
    /// Reads a workflow file.
    pub fn parse(bytes: &[u8]) -> Result<Self, WorkflowError> {
        if bytes.len() > MAX_BYTES {
            return Err(WorkflowError::TooLarge);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format(e.to_string()))?;
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, WorkflowError> {
        let object = value.as_object().filter(|o| !o.is_empty()).ok_or_else(|| format("a non-empty object of nodes is needed"))?;
        if object.get("nodes").is_some_and(Value::is_array) {
            return Err(format("this is the editor's format; export it as `API format`"));
        }
        if object.len() > MAX_NODES {
            return Err(WorkflowError::TooManyNodes);
        }
        let mut nodes = BTreeMap::new();
        for (id, node) in object {
            let bad = || format(format!("node {} needs `class_type` and `inputs`", short(id)));
            let class = node.get("class_type").and_then(Value::as_str).ok_or_else(bad)?;
            let inputs = node.get("inputs").and_then(Value::as_object).ok_or_else(bad)?;
            if inputs.len() > MAX_INPUTS || id.len() > 128 || class.len() > 256 {
                return Err(bad());
            }
            nodes.insert(id.clone(), Node { class: class.to_owned(), inputs: inputs.clone() });
        }
        Ok(Self { nodes })
    }

    /// Checks the workflow against `/object_info` of the ComfyUI that would run it.
    pub fn check(&self, object_info: &Value) -> Report {
        let mut report = Report::default();
        let ids: BTreeMap<String, String> = node_impls(object_info).into_iter().map(|(id, class)| (class, id)).collect();
        for (id, node) in &self.nodes {
            if report.problems.len() >= MAX_PROBLEMS || report.missing_models.len() >= MAX_PROBLEMS {
                break;
            }
            let Some(known) = object_info.get(&node.class) else {
                report.problems.push(Problem::UnknownNode { node: id.clone(), class: short(&node.class) });
                continue;
            };
            report.capabilities.extend(ids.get(&node.class).cloned());
            for (name, value) in &node.inputs {
                self.check_input(id, node, known, name, value, object_info, &mut report);
            }
        }
        if let Some(node) = self.cycle() {
            report.problems.push(Problem::Cycle { node });
        }
        report
    }

    #[allow(clippy::too_many_arguments)] // one input with its surroundings
    fn check_input(&self, id: &str, node: &Node, known: &Value, name: &str, value: &Value, object_info: &Value, report: &mut Report) {
        // ComfyUI reads every list as a link: `[node id, output index]`.
        if let Value::Array(link) = value {
            let target = match link.as_slice() {
                [Value::String(from), index] => self.nodes.get(from).zip(index.as_u64()),
                _ => None,
            };
            let exists = target.is_some_and(|(from, index)| match object_info.get(&from.class).and_then(|c| c.get("output")?.as_array()) {
                Some(outputs) => usize::try_from(index).is_ok_and(|i| i < outputs.len()),
                // An unknown class is reported on its own node.
                None => true,
            });
            if !exists {
                report.problems.push(Problem::BrokenLink { node: id.to_owned(), input: short(name) });
            }
            return;
        }
        let Some(file) = value.as_str() else { return };
        let lower = file.to_ascii_lowercase();
        if !MODEL_ENDINGS.iter().any(|e| lower.ends_with(e)) {
            return;
        }
        let spec = ["required", "optional"].iter().find_map(|k| known.get("input")?.get(k)?.get(name));
        let Some(choices) = spec.and_then(choices) else { return };
        if file.starts_with('/') || file.split(['/', '\\']).any(|part| part == "..") {
            report.problems.push(Problem::UnsafeModelPath { node: id.to_owned(), input: short(name) });
        } else if !choices.iter().any(|c| c.as_str() == Some(file)) {
            report.missing_models.push(MissingModel {
                node: id.to_owned(),
                class: short(&node.class),
                input: short(name),
                file: short(file),
                folder: folder_of(name),
            });
        }
    }

    fn links<'a>(&'a self, node: &'a Node) -> impl Iterator<Item = &'a str> {
        node.inputs.values().filter_map(|v| v.get(0)?.as_str()).filter(|from| self.nodes.contains_key(*from))
    }

    /// A node on a cycle, if there is one. No recursion: the file decides the depth.
    fn cycle(&self) -> Option<String> {
        let mut done: BTreeSet<&str> = BTreeSet::new();
        for start in self.nodes.keys() {
            if done.contains(start.as_str()) {
                continue;
            }
            let mut path: BTreeSet<&str> = BTreeSet::new();
            let mut stack: Vec<(&str, bool)> = vec![(start, false)];
            while let Some((id, leaving)) = stack.pop() {
                if leaving {
                    path.remove(id);
                    done.insert(id);
                    continue;
                }
                if done.contains(id) {
                    continue;
                }
                if !path.insert(id) {
                    return Some(id.to_owned());
                }
                stack.push((id, true));
                let Some(node) = self.nodes.get(id) else { continue };
                for from in self.links(node) {
                    if path.contains(from) {
                        return Some(from.to_owned());
                    }
                    stack.push((from, false));
                }
            }
        }
        None
    }
}

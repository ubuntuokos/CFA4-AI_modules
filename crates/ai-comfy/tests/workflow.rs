//! CU-F4: the sample workflows, the size limits and the custom node list.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use cfa4_ai_comfy::install::Layout;
use cfa4_ai_comfy::nodes::{NodeList, tree_sha256};
use cfa4_ai_comfy::workflow::{MAX_BYTES, MAX_NODES, Problem, Report, Workflow, WorkflowError};
use serde_json::{Value, json};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/comfy")
}

fn object_info() -> Value {
    serde_json::from_slice(&fs::read(dir().join("object_info.json")).unwrap()).unwrap()
}

fn check(name: &str) -> Result<Report, WorkflowError> {
    Ok(Workflow::parse(&fs::read(dir().join(name)).unwrap())?.check(&object_info()))
}

#[test]
fn every_valid_sample_passes_and_every_invalid_one_is_rejected() {
    for (folder, valid) in [("valid", true), ("invalid", false)] {
        let mut seen = 0;
        for entry in fs::read_dir(dir().join(folder)).unwrap() {
            let name = format!("{folder}/{}", entry.unwrap().file_name().to_string_lossy());
            let accepted = check(&name).is_ok_and(|r| r.runnable());
            assert_eq!(accepted, valid, "{name}: {:?}", check(&name));
            seen += 1;
        }
        assert!(seen >= 2);
    }
}

#[test]
fn problems_are_named() {
    let first = |name: &str| check(name).unwrap().problems.remove(0);
    assert!(matches!(first("invalid/unknown_node.json"), Problem::UnknownNode { class, .. } if class == "NoSuchNode"));
    assert!(matches!(first("invalid/cycle.json"), Problem::Cycle { .. }));
    assert!(matches!(first("invalid/self_link.json"), Problem::Cycle { .. }));
    assert!(matches!(first("invalid/broken_link.json"), Problem::BrokenLink { .. }));
    assert!(matches!(first("invalid/output_index.json"), Problem::BrokenLink { .. }));
    assert!(matches!(first("invalid/unsafe_model_path.json"), Problem::UnsafeModelPath { .. }));
    assert!(matches!(check("invalid/editor_format.json"), Err(WorkflowError::Format(m)) if m.contains("API format")));
}

#[test]
fn a_missing_model_gives_a_suggestion_and_nodes_map_to_capabilities() {
    let report = check("invalid/missing_model.json").unwrap();
    assert!(report.problems.is_empty());
    let card = &report.missing_models[0];
    assert_eq!((card.file.as_str(), card.folder), ("other.safetensors", Some("checkpoints")));
    assert_eq!(report.capabilities.iter().collect::<Vec<_>>(), ["comfy-checkpointloadersimple"]);
}

#[test]
fn size_limits_hold_and_a_long_chain_does_not_recurse() {
    assert_eq!(Workflow::parse(&vec![b' '; MAX_BYTES + 1]).unwrap_err(), WorkflowError::TooLarge);
    let chain = |n: usize| -> Value {
        (0..n)
            .map(|i| {
                let inputs = if i == 0 { json!({}) } else { json!({"model": [(i - 1).to_string(), 0]}) };
                (i.to_string(), json!({"class_type": "LoraLoader", "inputs": inputs}))
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    assert_eq!(Workflow::from_value(&chain(MAX_NODES + 1)).unwrap_err(), WorkflowError::TooManyNodes);
    assert!(Workflow::from_value(&chain(MAX_NODES)).unwrap().check(&object_info()).runnable());
}

#[test]
fn only_an_unchanged_listed_custom_node_is_verified() {
    let root = tempfile::tempdir().unwrap();
    let layout = Layout::new(root.path());
    let node = layout.custom_nodes().join("good");
    fs::create_dir_all(&node).unwrap();
    fs::write(node.join("__init__.py"), "x = 1\n").unwrap();
    let sha = tree_sha256(&node).unwrap();
    let entry = |name: &str, sha: &str| {
        format!(
            "[[node]]\nname = \"{name}\"\nsource_url = \"https://example.invalid/n\"\ncommit = \"{}\"\nsha256 = \"{sha}\"\nlicence = \"MIT\"\n",
            "a".repeat(40)
        )
    };
    let list = NodeList::parse(&entry("good", &sha)).unwrap();
    assert_eq!(list.verified(&layout).len(), 1);
    fs::write(node.join("extra.py"), "y = 2\n").unwrap();
    assert!(list.verified(&layout).is_empty());
    fs::remove_file(node.join("extra.py")).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", node.join("link")).unwrap();
    assert!(list.verified(&layout).is_empty());
    for bad in [entry("../x", &sha), entry("cfa4_token", &sha), entry("good", "123"), entry("good", &sha).repeat(2)] {
        assert!(NodeList::parse(&bad).is_err());
    }
    assert!(NodeList::shipped().unwrap().nodes.is_empty());
}

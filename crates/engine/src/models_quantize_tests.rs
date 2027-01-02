//! The parameters of `models.quantize`; the run itself is tested in `cfa4-llm-worker`.

use serde_json::json;

use super::*;

fn paths() -> (PathBuf, PathBuf) {
    (PathBuf::from("/usr/bin/llama-quantize"), PathBuf::from("/usr/lib/cfa4/ai/cfa4-llm-worker"))
}

/// A folder of this test run.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-quantize-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn good_parameters_make_a_request() {
    let dir = scratch("good");
    let input = dir.join("in.gguf");
    std::fs::write(&input, b"x").unwrap();
    let (tool, launcher) = paths();
    let r = request(&json!({"path": input, "output": dir.join("out.gguf"), "target": "Q4_K_M"}), tool, launcher).unwrap();
    assert_eq!(r.recipe.target, "Q4_K_M");
    assert!(r.recipe.threads >= 1 && r.recipe.imatrix.is_none() && r.launcher.is_some());
}

#[test]
fn bad_parameters_are_refused() {
    let dir = scratch("bad");
    let input = dir.join("in.gguf");
    std::fs::write(&input, b"x").unwrap();
    let out = dir.join("out.gguf");
    for p in [
        json!({"output": out, "target": "Q4_K_M"}),
        json!({"path": "in.gguf", "output": out, "target": "Q4_K_M"}),
        json!({"path": input, "output": input, "target": "Q4_K_M"}),
        json!({"path": input, "output": dir.join("out.bin"), "target": "Q4_K_M"}),
        json!({"path": input, "output": dir.join("no/out.gguf"), "target": "Q4_K_M"}),
        json!({"path": input, "output": out, "target": "--help"}),
        json!({"path": input, "output": out, "target": "Q4_K_M", "threads": 0}),
        json!({"path": input, "output": out, "target": "Q4_K_M", "imatrix": "m.dat"}),
    ] {
        let (tool, launcher) = paths();
        assert!(request(&p, tool, launcher).is_err(), "{p}");
    }
}

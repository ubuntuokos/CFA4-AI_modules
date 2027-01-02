//! Quantization runs (CFA4-AGENTIC-INTELLIGENCE-001 E11) with a script in place of
//! `llama-quantize`, and the confinement of the real launcher with `cp`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cfa4_llm_worker::quantize::{CONFINE_QUANTIZE_ARG, QuantizeError, Recipe, Request, quantize};

/// A small well-formed GGUF v3 model: its architecture and one Q8_0 tensor.
fn gguf() -> Vec<u8> {
    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u64).to_le_bytes());
        out.extend(s.as_bytes());
    }
    let mut b = b"GGUF".to_vec();
    b.extend(3u32.to_le_bytes());
    b.extend(1u64.to_le_bytes());
    b.extend(1u64.to_le_bytes());
    string(&mut b, "general.architecture");
    b.extend(8u32.to_le_bytes());
    string(&mut b, "llama");
    string(&mut b, "t");
    b.extend(2u32.to_le_bytes());
    b.extend(32u64.to_le_bytes());
    b.extend(2u64.to_le_bytes());
    b.extend(8u32.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b.resize(b.len().next_multiple_of(32) + 68, 0);
    b
}

/// A request whose tool is a shell script; its `$1` is the input and `$2` the output.
fn request(dir: &Path, script: &str) -> Request {
    let tool = dir.join("llama-quantize");
    fs::write(&tool, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let input = dir.join("in.gguf");
    fs::write(&input, gguf()).unwrap();
    Request {
        tool,
        launcher: None,
        input,
        output: dir.join("out.gguf"),
        recipe: Recipe { target: "Q4_K_M".to_owned(), threads: 2, imatrix: None },
        timeout: Duration::from_secs(20),
    }
}

#[test]
fn two_runs_of_the_same_recipe_give_the_same_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut r = request(dir.path(), "cp \"$1\" \"$2\"");
    let first = quantize(&r, &|| false).unwrap();
    r.output = dir.path().join("again.gguf");
    assert_eq!(quantize(&r, &|| false).unwrap(), first);
    assert_eq!(first["recipe"]["target"], "Q4_K_M");
    assert_eq!(first["inputSha256"], first["outputSha256"]);
    assert_eq!(fs::read(&r.input).unwrap(), gguf(), "the input is not changed");
}

#[test]
fn bad_requests_are_refused_before_the_tool_runs() {
    let dir = tempfile::tempdir().unwrap();
    let base = request(dir.path(), "cp \"$1\" \"$2\"");
    let mut unknown = base.clone();
    unknown.recipe.target = "--help".to_owned();
    let mut relative = base.clone();
    relative.output = PathBuf::from("out.gguf");
    let mut over_input = base.clone();
    over_input.output = base.input.clone();
    let mut no_threads = base.clone();
    no_threads.recipe.threads = 0;
    for r in [unknown, relative, over_input, no_threads] {
        assert!(matches!(quantize(&r, &|| false), Err(QuantizeError::Invalid(_))), "{r:?}");
    }
    fs::write(&base.input, b"not a model").unwrap();
    assert!(matches!(quantize(&base, &|| false), Err(QuantizeError::Refused(_))));
    assert!(!base.output.exists());
}

#[test]
fn a_failed_cancelled_or_late_run_leaves_no_output() {
    for (script, cancel, timeout) in [
        ("echo half > \"$2\"; echo broke >&2; exit 1", false, 20),
        ("echo half > \"$2\"; exec sleep 30", true, 20),
        ("echo half > \"$2\"; exec sleep 30", false, 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut r = request(dir.path(), script);
        r.timeout = Duration::from_secs(timeout);
        let out = r.output.clone();
        let err = quantize(&r, &|| cancel && out.exists()).unwrap_err();
        match err {
            QuantizeError::Tool(m) => assert!(m.contains("broke"), "{m}"),
            QuantizeError::Cancelled => assert!(cancel),
            QuantizeError::TimedOut => assert_eq!(timeout, 1),
            e => panic!("{e}"),
        }
        assert!(!r.output.exists());
    }
}

#[test]
fn a_result_that_is_not_a_model_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let r = request(dir.path(), "echo nonsense > \"$2\"");
    assert!(matches!(quantize(&r, &|| false), Err(QuantizeError::Refused(_))));
    assert!(!r.output.exists());
}

#[test]
fn the_confined_tool_writes_only_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.gguf");
    fs::write(&input, gguf()).unwrap();
    let cp = fs::canonicalize("/usr/bin/cp").unwrap();
    let run = |output: &Path, target: &Path| {
        Command::new(env!("CARGO_BIN_EXE_cfa4-llm-worker"))
            .arg(CONFINE_QUANTIZE_ARG)
            .arg(&cp)
            .args([&input, output])
            .args(["-", "--"])
            .args([&input, target])
            .output()
            .unwrap()
    };
    let allowed = dir.path().join("out.gguf");
    let first = run(&allowed, &allowed);
    if first.status.code() == Some(78) {
        eprintln!("skipped: this kernel cannot confine the tool");
        return;
    }
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert_eq!(fs::read(&allowed).unwrap(), gguf());
    let elsewhere = dir.path().join("elsewhere");
    assert!(!run(&dir.path().join("out2.gguf"), &elsewhere).status.success());
    assert!(!elsewhere.exists());
}

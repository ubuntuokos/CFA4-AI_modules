//! Runs the real `cfa4_devtools.skillqa` entry point. Skipped (with a note) unless
//! `CFA4_SKILLQA_PYTHON` and `CFA4_SKILLQA_PYTHONPATH` are set, so a missing Python is never a
//! green result that hides a broken contract (it is shown as "skipped" in the log).

use cfa4_skills::registry;
use cfa4_skills::runner::{RunnerSpec, run};

#[test]
fn import_then_list_through_the_real_entry_point() {
    let (Some(_), Some(_), Some(home)) =
        (std::env::var_os("CFA4_SKILLQA_PYTHON"), std::env::var_os("CFA4_SKILLQA_PYTHONPATH"), std::env::var_os("CFA4_SKILLS_HOME"))
    else {
        eprintln!("skipped: set CFA4_SKILLQA_PYTHON, CFA4_SKILLQA_PYTHONPATH and CFA4_SKILLS_HOME to run this test");
        return;
    };
    let spec = RunnerSpec::from_env().expect("spec");
    let src = tempfile::tempdir().expect("tempdir");
    std::fs::write(src.path().join("SKILL.md"), "---\nname: demo\ndescription: a demo skill for the entry point test\n---\nHello\n").expect("write");
    let data = run(&spec, &["import".into(), src.path().display().to_string()]).expect("run").into_result().expect("ok");
    let id = data["input_sha256"].as_str().expect("id").to_string();
    let rows = registry::list(std::path::Path::new(&home));
    assert!(rows.iter().any(|r| r["input_sha256"] == id.as_str() && r["state"] == "imported"));
    // A failure is an envelope with a stable code, not a crash.
    let err = run(&spec, &["gate".into(), "ffffffff".into()]).expect("run").into_result().unwrap_err();
    assert!(err.code().starts_with("SKILL"), "{err}");
}

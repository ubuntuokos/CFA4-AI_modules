//! AC-27: the network and sharing modules of llmfit-core are never referred to (offline-first).

use std::fs;

#[test]
fn forbidden_llmfit_modules_are_not_referenced() {
    let src = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs")).unwrap();
    // Only the code before the test module counts.
    let code = src.split("#[cfg(test)]").next().unwrap();
    for bad in ["bench", "providers", "update", "share", "Provider", "cluster", "claim"] {
        for line in code.lines().filter(|l| l.contains("llmfit_core")) {
            assert!(!line.contains(bad), "forbidden llmfit-core item `{bad}` in: {line}");
        }
    }
}

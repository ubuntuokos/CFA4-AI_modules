//! Shared hostile-input corpus (N11): every case must be refused by the AiPlan parser without a panic.

use cfa4_ai_jobs::AiPlan;
use serde_json::Value;

const CORPUS: &str = include_str!("../../../docs/ai/hostile-inputs/generic.json");

fn cases() -> Vec<(String, String)> {
    let doc: Value = serde_json::from_str(CORPUS).unwrap_or(Value::Null);
    doc.get("cases")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|case| Some((case.get("name")?.as_str()?.to_owned(), case.get("input")?.as_str()?.to_owned()))).collect())
        .unwrap_or_default()
}

#[test]
fn the_corpus_is_loaded_and_not_trivially_small() {
    assert!(cases().len() >= 20, "the shared corpus must load and keep its coverage");
}

#[test]
fn the_ai_plan_parser_refuses_every_shared_hostile_input() {
    for (name, input) in cases() {
        assert!(AiPlan::from_json(&input).is_err(), "AiPlan accepted hostile case {name}");
    }
}

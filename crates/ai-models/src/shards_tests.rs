use super::*;

fn shard(tensors: &[&str]) -> Shard {
    Shard { tensors: tensors.iter().map(|t| (*t).to_owned()).collect(), data_bytes: 10 }
}

fn two() -> BTreeMap<String, Shard> {
    [("unet/a.safetensors", shard(&["x", "y"])), ("unet/b.safetensors", shard(&["z"]))].map(|(k, v)| (k.to_owned(), v)).into()
}

fn check(index: &str, shards: &BTreeMap<String, Shard>) -> (Verdict, Vec<String>) {
    let r = check_index("unet/model.safetensors.index.json", index.as_bytes(), shards);
    (r.verdict, r.findings.into_iter().map(|f| f.id).collect())
}

const GOOD: &str = r#"{"metadata":{"total_size":20},"weight_map":{"x":"a.safetensors","y":"a.safetensors","z":"b.safetensors"}}"#;

#[test]
fn a_matching_index_is_clean_and_a_wrong_total_only_warns() {
    assert_eq!(check(GOOD, &two()), (Verdict::Clean, vec![]));
    let wrong = GOOD.replace("20", "21");
    assert_eq!(check(&wrong, &two()), (Verdict::Clean, vec!["shard-total-size".to_owned()]));
}

#[test]
fn a_missing_shard_is_incomplete_also_when_it_is_in_another_folder() {
    let mut shards = two();
    let b = shards.remove("unet/b.safetensors").unwrap();
    assert_eq!(check(GOOD, &shards).0, Verdict::Incomplete);
    shards.insert("b.safetensors".to_owned(), b);
    assert_eq!(check(GOOD, &shards).0, Verdict::Incomplete);
}

#[test]
fn disagreements_and_hostile_indexes_are_errors() {
    for index in [
        // Missing from the shard, extra in the shard, moved between shards.
        r#"{"weight_map":{"x":"a.safetensors","y":"a.safetensors","z":"b.safetensors","w":"b.safetensors"}}"#,
        r#"{"weight_map":{"x":"a.safetensors","z":"b.safetensors"}}"#,
        r#"{"weight_map":{"x":"a.safetensors","y":"b.safetensors","z":"b.safetensors"}}"#,
        // Outside the folder, not safetensors, listed twice, empty, not an index.
        r#"{"weight_map":{"x":"../a.safetensors"}}"#,
        r#"{"weight_map":{"x":"sub/a.safetensors"}}"#,
        r#"{"weight_map":{"x":"a.bin"}}"#,
        r#"{"weight_map":{"x":"a.safetensors","x":"b.safetensors"}}"#,
        r#"{"weight_map":{}}"#,
        "[]",
    ] {
        assert_eq!(check(index, &two()).0, Verdict::Error, "{index}");
    }
    let mut twice = two();
    twice.insert("unet/b.safetensors".to_owned(), shard(&["z", "x"]));
    assert_eq!(check(GOOD, &twice).0, Verdict::Error, "one tensor in two shards");
}

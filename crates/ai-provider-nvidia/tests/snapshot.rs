//! F1 evidence: the parser on a valid sample, on every kind of hostile input, and the "no network"
//! guarantees (AC-03/AC-21 level: opening or importing a catalogue starts no connection).

use std::path::PathBuf;

use cfa4_ai_provider_nvidia::{CatalogError, MAX_SNAPSHOT_BYTES, Snapshot, SnapshotOrigin};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/valid-snapshot.json")
}

fn base(entries: &str) -> String {
    format!(r#"{{"format":"cfa4-catalog-snapshot","version":1,"provider":"nvidia_build","generated_at":"2026-12-01T08:00:00Z","entries":[{entries}]}}"#)
}

fn parse(s: &str) -> Result<Snapshot, CatalogError> {
    Snapshot::parse(s.as_bytes(), 1_800_000_000)
}

#[test]
fn valid_sample_parses_with_provenance() {
    let snap = Snapshot::import_file(&fixture(), 1_800_000_000).unwrap();
    assert_eq!(snap.entries.len(), 3);
    assert_eq!(snap.provenance.origin, SnapshotOrigin::UserImport);
    assert_eq!(snap.provenance.sha256.as_str().len(), 64);
    assert_eq!(snap.provenance.generated_at_unix, 1_796_112_000);
    let e = &snap.entries[0];
    assert_eq!(e.model_key().unwrap().as_str(), "nvidia-build/example-org/sample-asr");
    assert_eq!(e.source_sha256, snap.provenance.sha256);
    // the entry's own check time (with an offset) wins; the others take the snapshot time
    assert_eq!(e.checked_at_unix, 1_796_194_800);
    assert_eq!(snap.entries[1].checked_at_unix, snap.provenance.generated_at_unix);
    // unknown stays unknown
    assert!(snap.entries[1].license.is_none() && snap.entries[1].languages.is_none() && snap.entries[2].context_tokens.is_none());
}

#[test]
fn same_bytes_same_hash_other_bytes_other_hash() {
    let a = parse(&base("")).unwrap();
    let b = parse(&base("")).unwrap();
    let c = parse(&base("").replace("08:00", "09:00")).unwrap();
    assert_eq!(a.provenance.sha256, b.provenance.sha256);
    assert_ne!(a.provenance.sha256, c.provenance.sha256);
}

#[test]
fn stale_entries_are_marked_not_dropped() {
    let snap = Snapshot::import_file(&fixture(), 0).unwrap();
    let day = 86_400u64;
    let now = snap.provenance.generated_at_unix + 40 * day as i64;
    let stale = snap.stale_entries(now, 30 * day);
    // entry 0 was checked a day after the snapshot (about 39 days old); entries 1 and 2 are 40 days old
    assert_eq!(stale.len(), 3);
    assert_eq!(snap.entries.len(), 3);
    assert!(snap.stale_entries(now, 60 * day).is_empty());
    // a check time in the future is fresh, an overflowing difference does not panic
    assert!(snap.stale_entries(i64::MIN, 1).is_empty());
    assert!(snap.stale_entries(i64::MAX, 1).len() == 3);
}

#[test]
fn wrong_format_version_provider_are_refused() {
    let ok = base("");
    assert!(matches!(parse(&ok.replace("cfa4-catalog-snapshot", "other")), Err(CatalogError::Unsupported { .. })));
    assert!(matches!(parse(&ok.replace("\"version\":1", "\"version\":2")), Err(CatalogError::Unsupported { .. })));
    assert!(matches!(parse(&ok.replace("nvidia_build", "someone_else")), Err(CatalogError::WrongProvider(_))));
}

#[test]
fn no_download_url_hash_or_endpoint_can_be_carried() {
    for field in [r#""download_url":"https://example.org/m.onnx""#, r#""sha256":"aa""#, r#""endpoint":"https://example.org/v1""#, r#""api_key":"x""#] {
        let e = format!(r#"{{"upstream_id":"a/b","display_name":"B",{field}}}"#);
        assert!(matches!(parse(&base(&e)), Err(CatalogError::Parse(_))), "{field}");
    }
    // unknown top-level field too
    assert!(matches!(parse(&base("").replace("\"entries\"", "\"auto_update\":true,\"entries\"")), Err(CatalogError::Parse(_))));
}

#[test]
fn hostile_entries_are_refused() {
    let bad = |e: &str| parse(&base(e));
    let too_long = format!(r#"{{"upstream_id":"a/b","display_name":"{}"}}"#, "x".repeat(129));
    for e in [
        r#"{"upstream_id":"","display_name":"B"}"#,
        r#"{"upstream_id":"../x","display_name":"B"}"#,
        r#"{"upstream_id":"A/B","display_name":"B"}"#,
        r#"{"upstream_id":"a/b","display_name":"   "}"#,
        r#"{"upstream_id":"a/b","display_name":"line\nbreak"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","version":"latest"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","version":"1 0"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","doc_url":"http://example.org/x"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","doc_url":"https://user:pw@example.org/x"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","doc_url":"file:///etc/passwd"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","languages":[]}"#,
        r#"{"upstream_id":"a/b","display_name":"B","tasks":["bad token"]}"#,
        r#"{"upstream_id":"a/b","display_name":"B","license":{"id":""}}"#,
        r#"{"upstream_id":"a/b","display_name":"B","license":{"id":"X","terms_url":"http://example.org"}}"#,
        r#"{"upstream_id":"a/b","display_name":"B","asserted":{"Bad Key":"1"}}"#,
        r#"{"upstream_id":"a/b","display_name":"B","checked_at":"yesterday"}"#,
        r#"{"upstream_id":"a/b","display_name":"B","context_tokens":-1}"#,
        r#"{"upstream_id":"a/b","display_name":"B","context_tokens":18446744073709551616}"#,
        too_long.as_str(),
    ] {
        assert!(bad(e).is_err(), "should be refused: {e}");
    }
    let many_tasks = format!(r#"{{"upstream_id":"a/b","display_name":"B","tasks":[{}]}}"#, vec!["\"t\""; 33].join(","));
    assert!(bad(&many_tasks).is_err());
}

#[test]
fn duplicate_entries_and_too_many_entries_are_refused() {
    let e = r#"{"upstream_id":"a/b","display_name":"B","version":"1"}"#;
    assert!(matches!(parse(&base(&format!("{e},{e}"))), Err(CatalogError::Duplicate(_))));
    // same id, other version is a second revision, not a duplicate
    let e2 = e.replace("\"1\"", "\"2\"");
    assert_eq!(parse(&base(&format!("{e},{e2}"))).unwrap().entries.len(), 2);
    let many = vec![r#"{"upstream_id":"a/b","display_name":"B"}"#; 20_001].join(",");
    assert!(matches!(parse(&base(&many)), Err(CatalogError::Invalid { field: "entries", .. })));
}

#[test]
fn any_bad_entry_refuses_the_whole_snapshot() {
    let good = r#"{"upstream_id":"a/b","display_name":"B"}"#;
    let bad = r#"{"upstream_id":"a/c","display_name":""}"#;
    let err = parse(&base(&format!("{good},{bad}"))).unwrap_err();
    assert!(matches!(err, CatalogError::Invalid { entry: Some(1), .. }), "{err:?}");
}

#[test]
fn hostile_bytes_never_panic() {
    let valid = std::fs::read(fixture()).unwrap();
    let mut cases: Vec<Vec<u8>> = vec![
        vec![],
        b"null".to_vec(),
        b"[]".to_vec(),
        b"{".to_vec(),
        vec![0xff, 0xfe, 0x00],
        b"{\"format\":".to_vec(),
        format!("{}{}", "[".repeat(5000), "]".repeat(5000)).into_bytes(),
        format!("{{\"a\":{}1{}}}", "{\"a\":".repeat(5000), "}".repeat(5000)).into_bytes(),
    ];
    // every truncation and a single-byte corruption at every position of the valid sample
    for n in 0..valid.len() {
        cases.push(valid[..n].to_vec());
        let mut c = valid.clone();
        c[n] ^= 0x55;
        cases.push(c);
    }
    for c in &cases {
        let r = std::panic::catch_unwind(|| Snapshot::parse(c, 0));
        assert!(r.is_ok(), "panic on a hostile input");
    }
    // the intact sample is still accepted
    assert!(Snapshot::parse(&valid, 0).is_ok());
}

#[test]
fn oversized_snapshot_is_refused_before_parsing() {
    let big = vec![b' '; MAX_SNAPSHOT_BYTES as usize + 1];
    assert!(matches!(Snapshot::parse(&big, 0), Err(CatalogError::TooLarge { .. })));
    let dir = std::env::temp_dir().join(format!("cfa4-nv-snap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("big.json");
    std::fs::write(&p, &big).unwrap();
    assert!(matches!(Snapshot::import_file(&p, 0), Err(CatalogError::TooLarge { .. })));
    assert!(matches!(Snapshot::import_file(&dir.join("missing.json"), 0), Err(CatalogError::Io(_))));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_crate_has_no_network_dependency_and_no_network_code() {
    // AC-03/21 level: importing or reading the catalogue cannot open a connection, because the crate
    // links no network library and its sources name none.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    for banned in [
        "reqwest",
        "ureq",
        "hyper",
        "curl",
        "isahc",
        "surf",
        "attohttpc",
        "fetch",
        "tokio",
        "async-std",
        "rustls",
        "native-tls",
        "openssl",
        "socket2",
        "tungstenite",
    ] {
        assert!(!manifest.contains(banned), "Cargo.toml names `{banned}`");
    }
    for f in ["lib.rs", "entry.rs", "snapshot.rs", "error.rs"] {
        let src = std::fs::read_to_string(root.join("src").join(f)).unwrap();
        for banned in ["std::net", "TcpStream", "UdpSocket", "http://", "std::process", "Command::new"] {
            // the words may appear in the doc comments and in the refusal text only
            let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
            assert!(!code.contains(banned), "{f} names `{banned}` in code");
        }
    }
}

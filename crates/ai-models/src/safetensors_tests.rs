use super::*;

fn bytes(header: &str, data: usize) -> Vec<u8> {
    let mut v = (header.len() as u64).to_le_bytes().to_vec();
    v.extend_from_slice(header.as_bytes());
    v.resize(v.len() + data, 0);
    v
}

fn report(header: &str, data: usize) -> SafetensorsReport {
    let b = bytes(header, data);
    inspect_reader(b.as_slice(), b.len() as u64, Limits::default()).unwrap()
}

fn one(dtype: &str, shape: &str, begin: u64, end: u64) -> String {
    format!(r#"{{"w":{{"dtype":"{dtype}","shape":{shape},"data_offsets":[{begin},{end}]}}}}"#)
}

#[test]
fn every_dtype_of_the_format_is_accepted() {
    // Eight elements, so the sub-byte types end on a byte boundary.
    for (name, bits) in [
        ("BOOL", 8u64),
        ("F4", 4),
        ("F6_E2M3", 6),
        ("F6_E3M2", 6),
        ("U8", 8),
        ("I8", 8),
        ("F8_E5M2", 8),
        ("F8_E4M3", 8),
        ("F8_E8M0", 8),
        ("F8_E4M3FNUZ", 8),
        ("F8_E5M2FNUZ", 8),
        ("I16", 16),
        ("U16", 16),
        ("F16", 16),
        ("BF16", 16),
        ("I32", 32),
        ("U32", 32),
        ("F32", 32),
        ("C64", 64),
        ("F64", 64),
        ("I64", 64),
        ("U64", 64),
    ] {
        let r = report(&one(name, "[2,4]", 0, bits), bits as usize);
        assert_eq!(r.verdict, Verdict::Clean, "{name}: {:?}", r.findings);
        assert_eq!((r.parameter_count, r.data_bytes), (8, bits));
        assert_eq!(r.dtypes.get(name), Some(&DtypeStat { tensors: 1, bytes: bits }), "{name}");
    }
}

#[test]
fn empty_and_scalar_tensors_metadata_and_padding_are_fine() {
    let header =
        r#"{"__metadata__":{"format":"pt"},"e":{"dtype":"F32","shape":[0,5],"data_offsets":[0,0]},"s":{"dtype":"F32","shape":[],"data_offsets":[0,4]}}   "#;
    let r = report(header, 4);
    assert_eq!(r.verdict, Verdict::Clean, "{:?}", r.findings);
    assert_eq!((r.tensor_count, r.parameter_count, r.largest_tensor_bytes), (2, 1, 4));
    assert_eq!(r.metadata.get("format").map(String::as_str), Some("pt"));
    assert_eq!(report("{}", 0).verdict, Verdict::Clean);
}

#[test]
fn a_long_metadata_value_is_cut() {
    let r = report(&format!(r#"{{"__metadata__":{{"k":"{}"}}}}"#, "x".repeat(10_000)), 0);
    assert_eq!(r.metadata.get("k").map(String::len), Some(MAX_REPORT_VALUE_CHARS));
}

#[test]
fn broken_files_get_the_right_verdict() {
    let two = r#"{"a":{"dtype":"U8","shape":[4],"data_offsets":[0,4]},"b":{"dtype":"U8","shape":[4],"data_offsets":[B,E]}}"#;
    let dup = r#"{"w":{"dtype":"U8","shape":[1],"data_offsets":[0,1]},"w":{"dtype":"U8","shape":[1],"data_offsets":[0,1]}}"#;
    let huge = "18446744073709551615";
    let rank = format!("[{}]", ["1"; MAX_DIMS + 1].join(","));
    let long = "n".repeat(MAX_NAME_BYTES + 1);
    let cases: Vec<(&str, String, usize, Verdict, &str)> = vec![
        ("overlap", two.replace('B', "2").replace('E', "6"), 6, Verdict::Malicious, "st.overlap"),
        ("hole", two.replace('B', "6").replace('E', "10"), 10, Verdict::Error, "st.hole"),
        ("trailing", one("U8", "[4]", 0, 4), 5, Verdict::Error, "st.trailing"),
        ("outside", one("U8", "[4]", 0, 4), 2, Verdict::Malicious, "st.offsets"),
        ("reversed", one("U8", "[4]", 4, 0), 4, Verdict::Malicious, "st.offsets"),
        ("overflow", one("U8", &format!("[{huge},2]"), 0, 0), 0, Verdict::Malicious, "st.overflow"),
        ("overflow behind a zero", one("U8", &format!("[0,{huge},2]"), 0, 0), 0, Verdict::Malicious, "st.overflow"),
        ("shape and bytes", one("F32", "[2]", 0, 4), 4, Verdict::Error, "st.size"),
        ("half a byte", one("F4", "[1]", 0, 1), 1, Verdict::Error, "st.size"),
        ("dtype", one("PICKLE", "[1]", 0, 1), 1, Verdict::Error, "st.header"),
        ("duplicate tensor", dup.to_owned(), 1, Verdict::Error, "st.duplicate_key"),
        ("duplicate metadata key", r#"{"__metadata__":{"a":"1","a":"2"}}"#.to_owned(), 0, Verdict::Error, "st.duplicate_key"),
        ("metadata type", r#"{"__metadata__":{"a":1}}"#.to_owned(), 0, Verdict::Error, "st.header"),
        ("unknown field", r#"{"w":{"dtype":"U8","shape":[0],"data_offsets":[0,0],"x":1}}"#.to_owned(), 0, Verdict::Error, "st.header"),
        ("not json", "{nope".to_owned(), 0, Verdict::Error, "st.header"),
        ("not an object", " {}".to_owned(), 0, Verdict::Error, "st.header"),
        ("text after", "{}x".to_owned(), 0, Verdict::Error, "st.header"),
        ("rank", one("U8", &rank, 0, 1), 1, Verdict::Error, "st.rank"),
        ("name", format!(r#"{{"{long}":{{"dtype":"U8","shape":[0],"data_offsets":[0,0]}}}}"#), 0, Verdict::Error, "st.name"),
    ];
    for (what, header, data, verdict, id) in cases {
        let r = report(&header, data);
        assert_eq!(r.verdict, verdict, "{what}: {:?}", r.findings);
        assert_eq!(r.findings.first().map(|f| f.id.as_str()), Some(id), "{what}");
    }
}

#[test]
fn truncation_and_header_size() {
    let check = |b: &[u8], verdict: Verdict| {
        let r = inspect_reader(b, b.len() as u64, Limits::default()).unwrap();
        assert_eq!(r.verdict, verdict, "{b:?}: {:?}", r.findings);
    };
    check(b"abc", Verdict::Incomplete);
    check(&1000u64.to_le_bytes(), Verdict::Incomplete);
    check(&0u64.to_le_bytes(), Verdict::Error);
    check(&u64::MAX.to_le_bytes(), Verdict::Error);
    // The declared length is honest but the reader ends early.
    let b = bytes("{}", 0);
    assert_eq!(inspect_reader(&b[..9], b.len() as u64, Limits::default()).unwrap().verdict, Verdict::Incomplete);
}

#[test]
fn narrower_limits_apply() {
    let b = bytes(&one("U8", "[1]", 0, 1), 1);
    for limits in [Limits { max_tensors: 0, ..Limits::default() }, Limits { max_header_bytes: 4, ..Limits::default() }] {
        assert_eq!(inspect_reader(b.as_slice(), b.len() as u64, limits).unwrap().verdict, Verdict::Error);
    }
}

/// AC-50: only the header is read. A sparse file of 100 GiB is judged at once.
#[test]
fn a_huge_sparse_file_is_judged_from_its_header() {
    const DATA: u64 = 100 << 30;
    let path = std::env::temp_dir().join(format!("cfa4-st-sparse-{}", std::process::id()));
    std::fs::write(&path, bytes(&one("U8", &format!("[{DATA}]"), 0, DATA), 0)).unwrap();
    let header = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(header + DATA).unwrap();
    let started = std::time::Instant::now();
    let r = inspect(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!((r.verdict, r.data_bytes, r.parameter_count), (Verdict::Clean, DATA, DATA), "{:?}", r.findings);
    eprintln!("100 GiB sparse file inspected in {:?}", started.elapsed());
}

#[test]
fn code_in_metadata_is_suspicious_even_behind_the_report_bounds() {
    for metadata in [r#""_target_":"os.system""#, r#""config":"{\"_target_\":\"x\"}""#, r#""a":"import os""#] {
        let header = format!(r#"{{"__metadata__":{{{metadata}}}}}"#);
        let r = report(&header, 0);
        assert_eq!(r.verdict, Verdict::Suspicious, "{header} {:?}", r.findings);
    }
    let long = format!(r#"{{"__metadata__":{{"a":"{} eval(x)"}}}}"#, "x".repeat(1000));
    assert_eq!(report(&long, 0).verdict, Verdict::Suspicious);
}

#[test]
fn tensor_names_come_only_from_a_sound_header() {
    let header = one("F32", "[1]", 0, 4);
    let file = bytes(&header, 4);
    let (r, names) = inspect_tensors(file.as_slice(), file.len() as u64, Limits::default()).unwrap();
    assert_eq!((r.verdict, names.len()), (Verdict::Clean, 1));
    let file = bytes(&header, 8);
    let (r, names) = inspect_tensors(file.as_slice(), file.len() as u64, Limits::default()).unwrap();
    assert_eq!((r.verdict, names.len()), (Verdict::Error, 0));
}

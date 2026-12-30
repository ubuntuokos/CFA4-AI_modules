//! Tests of the GGUF inspection on small files built here.

use super::*;

const MAGIC: &[u8] = b"GGUF";

fn string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u64).to_le_bytes());
    out.extend_from_slice(s);
}

#[derive(Default)]
struct Builder {
    kv: Vec<Vec<u8>>,
    tensors: Vec<Vec<u8>>,
    data: usize,
}

impl Builder {
    fn model() -> Self {
        Self::default().text("general.architecture", "llama").tensor("t", &[32, 2], 8, 0).data(68)
    }

    fn text(mut self, key: &str, value: &str) -> Self {
        let mut e = Vec::new();
        string(&mut e, key.as_bytes());
        e.extend_from_slice(&T_STRING.to_le_bytes());
        string(&mut e, value.as_bytes());
        self.kv.push(e);
        self
    }

    fn number(mut self, key: &str, value: u32) -> Self {
        let mut e = Vec::new();
        string(&mut e, key.as_bytes());
        e.extend_from_slice(&4u32.to_le_bytes());
        e.extend_from_slice(&value.to_le_bytes());
        self.kv.push(e);
        self
    }

    fn tensor(mut self, name: &str, dims: &[u64], kind: u32, offset: u64) -> Self {
        let mut t = Vec::new();
        string(&mut t, name.as_bytes());
        t.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for d in dims {
            t.extend_from_slice(&d.to_le_bytes());
        }
        t.extend_from_slice(&kind.to_le_bytes());
        t.extend_from_slice(&offset.to_le_bytes());
        self.tensors.push(t);
        self
    }

    fn data(mut self, bytes: usize) -> Self {
        self.data = bytes;
        self
    }

    fn build(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(self.tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&(self.kv.len() as u64).to_le_bytes());
        for e in self.kv.iter().chain(&self.tensors) {
            out.extend_from_slice(e);
        }
        out.resize(out.len().next_multiple_of(32) + self.data, 0);
        out
    }
}

fn run(bytes: &[u8]) -> GgufReport {
    inspect_reader(bytes, bytes.len() as u64).unwrap()
}

fn ids(r: &GgufReport) -> Vec<&str> {
    r.findings.iter().map(|f| f.id.as_str()).collect()
}

#[test]
fn a_well_formed_model_is_clean_and_described() {
    let file = Builder::model().text("general.name", "tiny").number("llama.context_length", 4096).text("tokenizer.chat_template", "{{ x }}").build();
    let r = run(&file);
    assert_eq!((r.verdict, ids(&r)), (Verdict::Clean, vec![]));
    assert_eq!((r.architecture.as_deref(), r.name.as_deref(), r.context_length), (Some("llama"), Some("tiny"), Some(4096)));
    assert_eq!((r.parameter_count, r.tensor_types.get("Q8_0"), r.chat_template_bytes), (64, Some(&1), Some(7)));
}

#[test]
fn arrays_are_skipped() {
    let mut b = Builder::model();
    let mut e = Vec::new();
    string(&mut e, b"tokenizer.ggml.tokens");
    e.extend_from_slice(&T_ARRAY.to_le_bytes());
    e.extend_from_slice(&T_STRING.to_le_bytes());
    e.extend_from_slice(&2u64.to_le_bytes());
    string(&mut e, b"a");
    string(&mut e, b"bb");
    b.kv.push(e);
    assert_eq!(run(&b.build()).verdict, Verdict::Clean);
}

#[test]
fn template_that_reaches_into_the_interpreter_is_malicious() {
    let r = run(&Builder::model().text("tokenizer.chat_template", "{{ ().__class__.__subclasses__() }}").build());
    assert_eq!(r.verdict, Verdict::Malicious);
    let r = run(&Builder::model().text("tokenizer.chat_template.tool_use", "{{ x.__class__ }}").build());
    assert_eq!((r.verdict, ids(&r)), (Verdict::Suspicious, vec!["gguf-template-dunder"]));
}

#[test]
fn truncated_and_out_of_range_files_are_incomplete() {
    let file = Builder::model().build();
    for cut in 4..file.len() {
        assert_eq!(run(&file[..cut]).verdict, Verdict::Incomplete, "cut at {cut}");
    }
    let r = run(&Builder::model().tensor("far", &[32], 8, 1 << 40).build());
    assert_eq!((r.verdict, ids(&r)), (Verdict::Incomplete, vec!["gguf-tensor-outside-file"]));
    let r = run(&Builder::default().build());
    assert_eq!(ids(&r), vec!["gguf-no-architecture"]);
}

#[test]
fn overflowing_sizes_are_malicious() {
    for (dims, offset) in [(&[u64::MAX, 2][..], 0), (&[1u64 << 62][..], 0), (&[32][..], u64::MAX - 31)] {
        let r = run(&Builder::default().text("general.architecture", "llama").tensor("t", dims, 0, offset).build());
        assert_eq!(r.verdict, Verdict::Malicious, "{dims:?} {offset}: {:?}", r.findings);
    }
}

#[test]
fn unusual_layouts_are_suspicious() {
    let overlap = Builder::model().tensor("u", &[32, 2], 8, 0).build();
    assert_eq!(ids(&run(&overlap)), vec!["gguf-overlap"]);
    let duplicate = Builder::model().text("general.architecture", "llama").build();
    assert_eq!(ids(&run(&duplicate)), vec!["gguf-duplicate-key"]);
    let alignment = Builder::model().number("general.alignment", 3).build();
    assert_eq!(ids(&run(&alignment)), vec!["gguf-alignment"]);
}

#[test]
fn hostile_counts_and_lengths_do_not_allocate_or_panic() {
    let header = |tensors: u64, kv: u64| {
        let mut v = MAGIC.to_vec();
        v.extend_from_slice(&3u32.to_le_bytes());
        v.extend_from_slice(&tensors.to_le_bytes());
        v.extend_from_slice(&kv.to_le_bytes());
        v
    };
    assert_eq!(run(&header(u64::MAX, u64::MAX)).verdict, Verdict::Suspicious);
    let mut long_key = header(0, 1);
    long_key.extend_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(run(&long_key).verdict, Verdict::Suspicious);
    for element in [T_ARRAY, 99] {
        let mut nested = header(0, 1);
        string(&mut nested, b"k");
        nested.extend_from_slice(&T_ARRAY.to_le_bytes());
        nested.extend_from_slice(&element.to_le_bytes());
        nested.extend_from_slice(&1u64.to_le_bytes());
        assert_eq!(run(&nested).verdict, Verdict::Error);
    }
    assert_eq!(run(b"nope, not a model").verdict, Verdict::Error);
    let mut swapped = MAGIC.to_vec();
    swapped.extend_from_slice(&3u32.to_be_bytes());
    assert_eq!(run(&swapped).verdict, Verdict::Error);
}

#[test]
fn damaged_bytes_never_panic() {
    let file = Builder::model().text("tokenizer.chat_template", "x").build();
    for i in 0..file.len() {
        for byte in [0x00, 0x01, 0x7f, 0xff] {
            let mut damaged = file.clone();
            damaged[i] = byte;
            run(&damaged);
        }
    }
}

#[test]
fn file_type_becomes_precision_or_quantization_and_unknown_stays_none() {
    let labels = |file_type, verdict| {
        let mut r = run(&Builder::model().build());
        r.file_type = file_type;
        r.verdict = verdict;
        r.declared_labels()
    };
    assert_eq!(labels(Some(15), Verdict::Clean), (None, Some("q4_k_m")));
    assert_eq!(labels(Some(1), Verdict::Suspicious), (Some("f16"), None));
    assert_eq!(labels(Some(4), Verdict::Clean), (None, None));
    assert_eq!(labels(Some(u64::MAX), Verdict::Clean), (None, None));
    assert_eq!(labels(None, Verdict::Clean), (None, None));
    assert_eq!(labels(Some(15), Verdict::Malicious), (None, None));
    assert_eq!(labels(Some(15), Verdict::Error), (None, None));
}

#[test]
fn a_directory_is_an_error_not_a_hang() {
    assert!(inspect(&std::env::temp_dir()).is_err());
}

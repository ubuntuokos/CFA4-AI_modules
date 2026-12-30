use super::*;

fn config(text: &str) -> SupportReport {
    inspect("config.json", FileRole::Config, text.as_bytes())
}

fn ids(report: &SupportReport) -> Vec<&str> {
    report.findings.iter().map(|f| f.id.as_str()).collect()
}

#[test]
fn code_archives_and_pickle_stay_out() {
    for (path, why) in [
        ("modeling.py", LeftOut::Code),
        ("lib/kernel.so", LeftOut::Code),
        ("demo.ipynb", LeftOut::Code),
        ("weights.tar.gz", LeftOut::Archive),
        ("pytorch_model.bin", LeftOut::PickleWeights),
        ("unet/model.CKPT", LeftOut::PickleWeights),
        (".gitattributes", LeftOut::Unknown),
        ("../config.json", LeftOut::Unknown),
        ("image.png", LeftOut::Unknown),
    ] {
        assert_eq!(classify(path), Disposition::LeftOut(why), "{path}");
    }
    assert_eq!(classify("unet/model.safetensors"), Disposition::Include(FileKind::Weights(ModelFormat::Safetensors), FileRole::Weights));
    assert_eq!(classify("tokenizer.model"), Disposition::Include(FileKind::Data, FileRole::Tokenizer));
    assert!(needs_conversion(["config.json", "pytorch_model.bin"]));
    assert!(!needs_conversion(["pytorch_model.bin", "model.safetensors"]));
    assert!(!needs_conversion(["config.json"]));
}

#[test]
fn remote_code_warns_and_code_in_values_is_suspicious() {
    let r = config(r#"{"auto_map":{"AutoModel":"modeling.X"},"model_type":"x"}"#);
    assert_eq!((r.verdict, ids(&r)), (Verdict::Clean, vec!["support-remote-code"]));
    for text in [r#"{"a":[{"_target_":"os.system"}]}"#, r#"{"a":{"b":"__import__('os')"}}"#, r#"{"a":"x\nimport os\ny"}"#, r#"{"a":"from os import system"}"#] {
        assert_eq!(config(text).verdict, Verdict::Suspicious, "{text}");
    }
    let r = config(r#"{"description":"weights imported from the original release","id2label":{"0":"evaluation"}}"#);
    assert_eq!((r.verdict, r.findings.len()), (Verdict::Clean, 0));
    let vocabulary = inspect("tokenizer.json", FileRole::Tokenizer, &br#"{"vocab":{"eval(":1,"x":"import os"}}"#[..]);
    assert_eq!(vocabulary.verdict, Verdict::Clean);
}

#[test]
fn chat_templates_follow_the_gguf_rules() {
    let listed = config(r#"{"chat_template":[{"name":"d","template":"{{ ''.__class__.__mro__ }}"}]}"#);
    assert_eq!((listed.verdict, ids(&listed)), (Verdict::Malicious, vec!["support-template-escape"]));
    let file = inspect("chat.jinja", FileRole::Config, &b"{{ messages.__len__() }}"[..]);
    assert_eq!(file.verdict, Verdict::Suspicious);
    assert_eq!(config(r#"{"chat_template":"{% for m in messages %}{{ m.content }}{% endfor %}"}"#).verdict, Verdict::Clean);
}

#[test]
fn broken_and_hostile_json_is_an_error() {
    let deep = "[".repeat(100_000);
    for text in ["", "{", "{}{}", "not json", deep.as_str()] {
        assert_eq!(config(text).verdict, Verdict::Error);
        assert_eq!(inspect("tokenizer.json", FileRole::Tokenizer, text.as_bytes()).verdict, Verdict::Error);
    }
    assert_eq!(inspect("notes.md", FileRole::OtherData, &b"not json"[..]).verdict, Verdict::Clean);
    let endless = inspect("model.safetensors.index.json", FileRole::Index, std::io::repeat(b' '));
    assert_eq!(ids(&endless), ["support-too-large"]);
}

#[test]
fn sentencepiece_spm_is_data() {
    assert!(matches!(classify("source.spm"), Disposition::Include(FileKind::Data, _)));
}

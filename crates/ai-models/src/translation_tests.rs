use super::*;
use crate::license::LicensePart;

#[test]
fn record_is_valid_and_pinned() {
    let rec = opus_mt_hu_en_record().unwrap();
    assert_eq!(rec.revision.as_str().len(), 40);
    assert!(rec.source.url.contains(rec.revision.as_str()));
    assert!(rec.source.url.starts_with("https://huggingface.co/Helsinki-NLP/opus-mt-hu-en/resolve/"));
    assert_eq!(rec.state, ModelState::Discovered);
}

#[test]
fn weights_are_pickle_and_never_trusted_directly() {
    let rec = opus_mt_hu_en_record().unwrap();
    let weights: Vec<_> = rec.artifacts.iter().filter(|a| a.format != ModelFormat::Unknown).collect();
    assert_eq!(weights.len(), 1);
    assert_eq!(weights[0].format, ModelFormat::Pickle);
    assert!(weights[0].format.scan_required());
    assert!(!weights[0].format.structural_check());
    assert!(rec.artifacts.iter().all(|a| a.format != ModelFormat::Safetensors), "no safetensors on main: it comes from the ST-6 conversion");
}

#[test]
fn dataset_warns_weights_do_not() {
    let rec = opus_mt_hu_en_record().unwrap();
    assert_eq!(rec.license.warnings(), vec![LicensePart::Dataset]);
    assert!(rec.license.blockers().is_empty());
}

#[test]
fn catalogue_has_one_translation_model() {
    let cat = translation_catalog().unwrap();
    assert_eq!(cat.len(), 1);
    let id = ModelId::new(OPUS_MT_HU_EN_ID).unwrap();
    let rec = cat.get(&id).unwrap();
    assert!(rec.capabilities.iter().any(|c| c == "translation.hu-en"));
}

#[test]
fn file_urls_only_for_pinned_files() {
    assert!(opus_mt_hu_en_file_url("pytorch_model.bin").unwrap().ends_with(&format!("/{OPUS_MT_HU_EN_REVISION}/pytorch_model.bin")));
    assert!(opus_mt_hu_en_file_url("tf_model.h5").is_none());
    assert!(opus_mt_hu_en_file_url("../x").is_none());
}

#[test]
fn floating_revision_is_refused() {
    assert!(Revision::new("main").is_err());
}

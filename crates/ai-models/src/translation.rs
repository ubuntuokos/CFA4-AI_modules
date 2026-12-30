//! OPUS-MT hu→en descriptor (HTE-001 P1, `translation` capability). Catalogue load never
//! downloads (R4.7): the weights are not in the repository, the package or the release; the user
//! downloads them after seeing size and terms, and every file is checked against the SHA-256
//! pinned here.
//!
//! Source: the `main` branch of `Helsinki-NLP/opus-mt-hu-en`, pinned to one commit. The weights
//! there are a pickle (`pytorch_model.bin`); no safetensors file exists on `main`, and CFA4 does
//! not take weights from an unmerged pull-request revision. The pickle is therefore never loaded
//! by the application: it goes through the ST-6 converter ([`crate::convert`]) only, which runs in
//! the sandbox of `cfa4-convert-launch` (no network, no program start, source read-only) and whose
//! output is compared tensor by tensor with what was read. The converted file gets its own SHA-256
//! in the registry, with the SHA-256 of the pickle as its origin.

use crate::catalog::Catalog;
use crate::error::ModelError;
use crate::format::ModelFormat;
use crate::hash::Sha256Hex;
use crate::license::{LicenseInfo, LicenseText};
use crate::record::{Artifact, ModelId, ModelRecord, Revision, Source};
use crate::state::{ModelState, SourceStatus, SourceTrust};

/// Registry id of the model.
pub const OPUS_MT_HU_EN_ID: &str = "helsinki-nlp/opus-mt-hu-en";
/// The pinned commit of `main` (a model-card change after the 2023 weights; the weights are the
/// ones measured in the HTE P0-2 report, same SHA-256).
pub const OPUS_MT_HU_EN_REVISION: &str = "5100503fae5f3edaae9a1f6b57f27ae46ddd23d5";
/// Language pair the model translates.
pub const OPUS_MT_HU_EN_PAIR: (&str, &str) = ("hu", "en");

fn url(file: &str) -> String {
    format!("https://huggingface.co/Helsinki-NLP/opus-mt-hu-en/resolve/{OPUS_MT_HU_EN_REVISION}/{file}")
}

fn artifact(file_name: &str, format: ModelFormat, sha256: &str, size_bytes: u64) -> Result<Artifact, ModelError> {
    Ok(Artifact { file_name: file_name.into(), format, sha256: Sha256Hex::parse(sha256)?, size_bytes, precision: None, quantization: None })
}

/// The download URL of one file of the pinned revision; only the pinned names are answered.
pub fn opus_mt_hu_en_file_url(file_name: &str) -> Option<String> {
    opus_mt_hu_en_record().ok()?.artifacts.iter().any(|a| a.file_name == file_name).then(|| url(file_name))
}

/// The record. Weights are Apache-2.0 (model card, `license: apache-2.0`); the training data is
/// "opus" without a licence statement, so it is `NOASSERTION`: it warns and needs the user's
/// one-time acceptance, it never blocks (ADR 0008 §2, D1).
pub fn opus_mt_hu_en_record() -> Result<ModelRecord, ModelError> {
    let rec = ModelRecord {
        id: ModelId::new(OPUS_MT_HU_EN_ID)?,
        family: "OPUS-MT".into(),
        revision: Revision::new(OPUS_MT_HU_EN_REVISION)?,
        source: Source { url: url("pytorch_model.bin"), trust: SourceTrust::Canonical, status: SourceStatus::Ok },
        license: LicenseInfo {
            weights: LicenseText::new("Apache-2.0")?,
            dataset: LicenseText::new("NOASSERTION")?,
            code: LicenseText::new("Apache-2.0")?,
            dependencies: LicenseText::new("MIT, Apache-2.0")?,
        },
        artifacts: vec![
            // pickle: converted by ST-6, never loaded directly
            artifact("pytorch_model.bin", ModelFormat::Pickle, "4bab7fefab6114362456b0e217131b9de7f463173ea4564b71626ae0f30d7d46", 307_000_101)?,
            artifact("config.json", ModelFormat::Unknown, "e86094e8d8ff7ffe31b01465c6f4b37ea342046858be7521bc0ceb390045d6ac", 1_381)?,
            artifact("generation_config.json", ModelFormat::Unknown, "a9ab0a192be61e682d327fd85e8df6268237a88ed5997c9db9473c58b03c5f16", 191)?,
            artifact("source.spm", ModelFormat::Unknown, "e53f2bee88be1541f17929195532b2c77e5bbd6dfb69aeb0589d8fe457a2b6b0", 849_914)?,
            artifact("target.spm", ModelFormat::Unknown, "13cc9fb7021c19589da645e49efe801ac51e9563db22da262156903ddb98cea6", 792_289)?,
            artifact("tokenizer_config.json", ModelFormat::Unknown, "b50ef303af9650e4b9a7bc7aa49e7c56d0daeae78a0e9fb05b30d9b8f0c52660", 42)?,
            artifact("vocab.json", ModelFormat::Unknown, "b781384d9efa8501f919909e6bf9d23138b874503ca9e795b30ec567767e4b92", 1_565_798)?,
        ],
        capabilities: vec!["translation".into(), "translation.hu-en".into()],
        state: ModelState::Discovered,
        vram_mib: None,
        // measured, CTranslate2 int8 on CPU (HTE P0-2): about 150 MiB peak
        ram_mib: Some(150),
        behaviour: None,
    };
    rec.validate()?;
    Ok(rec)
}

/// In-memory translation catalogue. Opening it never touches the network and never downloads.
pub fn translation_catalog() -> Result<Catalog, ModelError> {
    let mut cat = Catalog::new();
    cat.insert(opus_mt_hu_en_record()?)?;
    Ok(cat)
}

#[cfg(test)]
#[path = "translation_tests.rs"]
mod tests;

//! The three Stem Fission model packages (audio master plan 18.6, S3): the pinned source files,
//! and the install of their converted (SafeTensors) copies as one package.
//!
//! Nothing here downloads or converts. The user puts the `.pt` files on the machine; each one is
//! converted by `models.convert` (scanned, confined). A package is installed only from conversions
//! whose source hashes are exactly the pinned ones, so another file cannot take a model's place.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use cfa4_ai_models::convert::Converted;
use cfa4_ai_models::{
    Artifact, LicenseInfo, LicenseText, ModelError, ModelFormat, ModelId, ModelRecord, ModelState, Revision, Sha256Hex, Source, SourceStatus, SourceTrust,
    sha256_file,
};
use serde::{Deserialize, Serialize};

use crate::stems::{StemError, StemModel, StemModelFile, StemModelPackage, StemOperation, StemResult, StemSeparatorFile, WEIGHTS_REVISION};

/// Terms of the released weights (`LICENSE` of the weight repository).
pub const WEIGHTS_LICENSE: &str = "MIT";
const RECORD: &str = "package.json";
const MAX_RECORD: u64 = 64 * 1024;
const FOLDER: &str = "stem-fission";

/// One pinned `.pt` file of the weight repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StemSourceFile {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl StemSourceFile {
    /// Address of the file at the pinned revision, for the user; CFA4 does not fetch it here.
    pub fn url(&self) -> String {
        format!("https://huggingface.co/facebook/stem-fission/resolve/{WEIGHTS_REVISION}/{}", self.name)
    }
}

const fn file(name: &'static str, size: u64, sha256: &'static str) -> StemSourceFile {
    StemSourceFile { name, size, sha256 }
}

const LARGE: &[StemSourceFile] = &[
    file("stem-fission-v1-Large-encoder-8045edcd.pt", 3_358_700_595, "8045edcdb23bb2c459b9a8ffc6d4654a3938d0bc255d7e64f1b551ba56318269"),
    file("stem-fission-v1-Large-vocals-9b7b98a7.pt", 259_305_076, "9b7b98a72ad7f755ece33f4487fbeaedb1675a5706ea5548097a0d4332ce6331"),
    file("stem-fission-v1-Large-drums-d6cba0a7.pt", 259_293_975, "d6cba0a7d0a549e09a0ade99a0e9678b76b4d3e05b6840b868324fe23a35fac2"),
    file("stem-fission-v1-Large-bass-ebeedc44.pt", 259_293_690, "ebeedc44bbda1b64a4640c20b218326ae4bb34ce2ac99e070b604f1d72b54f5d"),
];
const SMALL: &[StemSourceFile] = &[
    file("stem-fission-v1-Small-encoder-da2aaa09.pt", 1_612_655_987, "da2aaa09c546e89a4cb7329797e0dc8c7430befb42652e62fe184f6b71b3ceee"),
    file("stem-fission-v1-Small-separator-967e9642.pt", 161_745_483, "967e9642af28005e741453542be00846cccb0dbd58bff67c0164514f60ebcef3"),
];
const DEREVERB: &[StemSourceFile] = &[
    file("stem-fission-dereverb-v1-Large-encoder-1b0c2502.pt", 3_358_700_595, "1b0c2502a00881cf2d9448030fd36070159c257a52eabc74890b93ddbfa0e8eb"),
    file("stem-fission-dereverb-v1-Large-separator-c089cc9b.pt", 275_979_659, "c089cc9b9369fda43719edb570abfd07ae90e8e97d4683e08dae66e0d6cf6528"),
];

impl StemModel {
    /// The package's source files: the encoder first, then the separators in `separator_stems` order.
    pub fn source_files(self) -> &'static [StemSourceFile] {
        match self {
            Self::V1Large => LARGE,
            Self::V1Small => SMALL,
            Self::DereverbV1Large => DEREVERB,
        }
    }
}

impl StemModel {
    /// The run-approval module of the model.
    pub fn module(self) -> &'static str {
        match self.operation() {
            StemOperation::Separate => "audio.separate",
            StemOperation::Dereverb => "audio.dereverb",
        }
    }

    /// The model-manager record of the package: the licence acceptance and the run approval are
    /// tied to it. Its files are the pinned source files.
    pub fn record(self) -> Result<ModelRecord, ModelError> {
        let artifacts = self
            .source_files()
            .iter()
            .map(|f| {
                Ok(Artifact {
                    file_name: f.name.to_owned(),
                    format: ModelFormat::Pickle,
                    sha256: Sha256Hex::parse(f.sha256)?,
                    size_bytes: f.size,
                    precision: None,
                    quantization: None,
                })
            })
            .collect::<Result<Vec<_>, ModelError>>()?;
        let text = LicenseText::new;
        let record = ModelRecord {
            id: ModelId::new(&format!("facebook/{}", self.id()))?,
            family: "Stem Fission".into(),
            revision: Revision::new(WEIGHTS_REVISION)?,
            source: Source { url: "https://huggingface.co/facebook/stem-fission".into(), trust: SourceTrust::Canonical, status: SourceStatus::Ok },
            // the training songs are private and their licences are not published (audit 18.17.6)
            license: LicenseInfo {
                weights: text(WEIGHTS_LICENSE)?,
                dataset: text("unknown")?,
                code: text("MIT")?,
                dependencies: text("BSD-3-Clause AND BSD-2-Clause (PyTorch, torchaudio)")?,
            },
            artifacts,
            capabilities: vec![self.module().into()],
            state: ModelState::Discovered,
            vram_mib: None,
            behaviour: None,
            ram_mib: None,
        };
        record.validate()?;
        Ok(record)
    }
}

/// The installed name of the `i`-th file of a package.
fn installed_name(i: usize) -> String {
    if i == 0 { "encoder.safetensors".to_owned() } else { format!("separator-{}.safetensors", i - 1) }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecordFile {
    source_sha256: String,
    sha256: String,
    size_bytes: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    model: StemModel,
    revision: String,
    files: Vec<RecordFile>,
}

fn integrity(what: impl std::fmt::Display) -> StemError {
    StemError::ModelIntegrity(what.to_string())
}

fn folder(root: &Path, model: StemModel) -> PathBuf {
    root.join(FOLDER).join(model.id())
}

fn package(model: StemModel, dir: &Path, hashes: &[RecordFile]) -> StemResult<StemModelPackage> {
    let mut files = Vec::with_capacity(hashes.len());
    for (i, f) in hashes.iter().enumerate() {
        let path = dir.join(installed_name(i));
        let path = path.to_str().ok_or(StemError::Invalid("the model folder is not valid UTF-8"))?.to_owned();
        files.push(StemModelFile { path, sha256: f.sha256.clone() });
    }
    let mut files = files.into_iter();
    let encoder = files.next().ok_or_else(|| integrity("the package is empty"))?;
    let separators = files.zip(model.separator_stems()).map(|(f, stems)| StemSeparatorFile { path: f.path, sha256: f.sha256, stems: stems.to_vec() }).collect();
    Ok(StemModelPackage { model, encoder, separators })
}

/// Installs the package of `model` under `root` from the checked conversions of its source files,
/// given in any order. The user's decision: the caller runs this only on the user's own command.
/// Nothing is replaced, and nothing is left behind on an error.
pub fn install_stem_package(root: &Path, model: StemModel, conversions: &[Converted]) -> StemResult<StemModelPackage> {
    let sources = model.source_files();
    if conversions.len() != sources.len() {
        return Err(StemError::Invalid("the package needs exactly its own files"));
    }
    let dir = folder(root, model);
    if dir.exists() {
        return Err(StemError::Invalid("the package is already installed"));
    }
    let mut ordered = Vec::with_capacity(sources.len());
    for source in sources {
        let found = conversions.iter().find(|c| c.source_sha256.as_str() == source.sha256);
        ordered.push(found.ok_or_else(|| StemError::ModelMissing(source.name.to_owned()))?);
    }
    let parent = root.join(FOLDER);
    fs::create_dir_all(&parent).map_err(integrity)?;
    // a private folder that becomes the package only when it is complete
    let staging = parent.join(format!(".{}-{}", model.id(), std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir(&staging).map_err(integrity)?;
    let done = fill(&staging, model, &ordered).and_then(|record| {
        fs::rename(&staging, &dir).map_err(integrity)?;
        package(model, &dir, &record.files)
    });
    if done.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    done
}

fn fill(staging: &Path, model: StemModel, ordered: &[&Converted]) -> StemResult<Record> {
    let mut files = Vec::with_capacity(ordered.len());
    for (i, (converted, source)) in ordered.iter().zip(model.source_files()).enumerate() {
        let to = staging.join(installed_name(i));
        if !fs::symlink_metadata(&converted.output).is_ok_and(|m| m.is_file()) {
            return Err(integrity(source.name));
        }
        fs::hard_link(&converted.output, &to).or_else(|_| fs::copy(&converted.output, &to).map(|_| ())).map_err(integrity)?;
        let (sha256, size_bytes) = sha256_file(&to).map_err(integrity)?;
        if sha256 != converted.sha256 {
            return Err(integrity(source.name));
        }
        files.push(RecordFile { source_sha256: source.sha256.to_owned(), sha256: sha256.as_str().to_owned(), size_bytes });
    }
    let record = Record { model, revision: WEIGHTS_REVISION.to_owned(), files };
    let text = serde_json::to_vec_pretty(&record).map_err(integrity)?;
    fs::write(staging.join(RECORD), text).map_err(integrity)?;
    Ok(record)
}

/// The installed package of `model`. Sizes are checked here; the worker checks every hash while
/// it loads.
pub fn load_stem_package(root: &Path, model: StemModel) -> StemResult<StemModelPackage> {
    let dir = folder(root, model);
    let missing = || StemError::ModelMissing(model.id().to_owned());
    let mut text = String::new();
    File::open(dir.join(RECORD)).map_err(|_| missing())?.take(MAX_RECORD).read_to_string(&mut text).map_err(integrity)?;
    let record: Record = serde_json::from_str(&text).map_err(integrity)?;
    let sources = model.source_files();
    let pinned = record.model == model
        && record.revision == WEIGHTS_REVISION
        && record.files.len() == sources.len()
        && record.files.iter().zip(sources).all(|(f, s)| f.source_sha256 == s.sha256);
    if !pinned {
        return Err(integrity("the record does not match the pinned files"));
    }
    for (i, f) in record.files.iter().enumerate() {
        let meta = fs::symlink_metadata(dir.join(installed_name(i))).map_err(|_| missing())?;
        if !meta.is_file() || meta.len() != f.size_bytes {
            return Err(integrity(installed_name(i)));
        }
    }
    package(model, &dir, &record.files)
}

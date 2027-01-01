//! Stem separation and vocal dereverb contract (Stem Fission, AUDIO-LAYER master plan 18, S1).
//!
//! The request and result are the JSON a worker reads and writes. Audio never travels in the
//! JSON line: input and stems are 32-bit float PCM files directly in the job folder, named here by
//! plain file names. Nothing here runs a model, touches the network or writes a project file.
//! The source is never overwritten; a result is accepted only if it is complete.

use cfa4_ai_jobs::{AudioJobProvenance, FailureKind};
use cfa4_audiocpp_adapter::{HardwareSnapshot, admit_ai};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::hash::sha256_hex;
use crate::separation::AudioStemKind;

/// SDK `capability.id` of four-stem separation (row 18 of `hang-besorolas.csv`).
pub const CAPABILITY_SEPARATE: &str = "AU-018";
/// SDK `capability.id` of vocal dereverb (row 26).
pub const CAPABILITY_DEREVERB: &str = "AU-026";
/// Revision of `huggingface.co/facebook/stem-fission` the model packages are made from (SA-1).
pub const WEIGHTS_REVISION: &str = "42d524af9997186360cc6a5dcc227c6100ac178a";
/// Commit of `facebookresearch/stem-fission` the adapter code is vendored from (SA-1).
pub const CODE_COMMIT: &str = "5f4ab8b5a12427bba01634497e80f1692f2d6693";

/// Chunk the worker processes between two looks at `cancel`, in seconds of audio.
pub const CHUNK_SECONDS: u32 = 8;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 384_000;
const BYTES_PER_SAMPLE: u64 = 4;
/// Sample rate the separators work at.
const MODEL_SAMPLE_RATE: u32 = 44_100;
const MAX_NAME: usize = 128;

/// Why a stem job was refused or failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StemError {
    #[error("model is not installed: {0}")]
    ModelMissing(String),
    #[error("model file does not match its SHA-256: {0}")]
    ModelIntegrity(String),
    #[error("the model's terms are not accepted")]
    LicenseMissing,
    #[error("not enough memory: {0}")]
    OutOfMemory(String),
    #[error("not enough free disk space: need {need} bytes, have {free}")]
    DiskSpace { need: u64, free: u64 },
    #[error("only mono and stereo input is supported, got {0} channels")]
    UnsupportedChannels(u16),
    #[error("input is too large")]
    InputTooLarge,
    #[error("invalid request: {0}")]
    Invalid(&'static str),
    #[error("the worker crashed")]
    WorkerCrash,
    #[error("the job ran out of time")]
    Timeout,
    #[error("the job was cancelled")]
    Cancelled,
    #[error("the result is incomplete or wrong: {0}")]
    BadResult(&'static str),
}

impl StemError {
    /// The Job Manager's failure kind; `None` for a cancel, which is not a failure.
    pub fn failure_kind(&self) -> Option<FailureKind> {
        Some(match self {
            Self::ModelMissing(_) | Self::ModelIntegrity(_) => FailureKind::ModelIntegrity,
            Self::LicenseMissing => FailureKind::LicenseMissing,
            Self::OutOfMemory(_) => FailureKind::OutOfMemory,
            Self::DiskSpace { .. } | Self::UnsupportedChannels(_) | Self::InputTooLarge | Self::Invalid(_) => FailureKind::InvalidRequest,
            Self::WorkerCrash | Self::BadResult(_) => FailureKind::WorkerCrash,
            Self::Timeout => FailureKind::Timeout,
            Self::Cancelled => return None,
        })
    }
}

/// Result of a stem contract call.
pub type StemResult<T> = std::result::Result<T, StemError>;

/// The two user operations. Dereverb is its own operation, meant for a vocal track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StemOperation {
    Separate,
    Dereverb,
}

impl StemOperation {
    pub fn capability(self) -> &'static str {
        match self {
            Self::Separate => CAPABILITY_SEPARATE,
            Self::Dereverb => CAPABILITY_DEREVERB,
        }
    }

    /// Stems this operation can produce. For dereverb, `Vocals` is the dry voice.
    pub fn stems(self) -> &'static [AudioStemKind] {
        match self {
            Self::Separate => &[AudioStemKind::Vocals, AudioStemKind::Drums, AudioStemKind::Bass, AudioStemKind::Other],
            Self::Dereverb => &[AudioStemKind::Vocals, AudioStemKind::Reverb],
        }
    }
}

/// The three model packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StemModel {
    #[serde(rename = "stem-fission-v1-large")]
    V1Large,
    #[serde(rename = "stem-fission-v1-small")]
    V1Small,
    #[serde(rename = "stem-fission-dereverb-v1-large")]
    DereverbV1Large,
}

impl StemModel {
    pub fn id(self) -> &'static str {
        match self {
            Self::V1Large => "stem-fission-v1-large",
            Self::V1Small => "stem-fission-v1-small",
            Self::DereverbV1Large => "stem-fission-dereverb-v1-large",
        }
    }

    pub fn operation(self) -> StemOperation {
        match self {
            Self::V1Large | Self::V1Small => StemOperation::Separate,
            Self::DereverbV1Large => StemOperation::Dereverb,
        }
    }

    /// The stem computed as input minus the others, not by the network. `V1Small` has none.
    pub fn residual(self) -> Option<AudioStemKind> {
        match self {
            Self::V1Large => Some(AudioStemKind::Other),
            Self::V1Small => None,
            Self::DereverbV1Large => Some(AudioStemKind::Reverb),
        }
    }

    /// The stems of each separator of the released model (donor `separator_weights`).
    pub fn separator_stems(self) -> &'static [&'static [AudioStemKind]] {
        use AudioStemKind::{Bass, Drums, Other, Vocals};
        match self {
            Self::V1Large => &[&[Vocals], &[Drums], &[Bass]],
            Self::V1Small => &[&[Drums, Bass, Other, Vocals]],
            Self::DereverbV1Large => &[&[Vocals]],
        }
    }
}

/// Donor quality levels (refinement passes, chunk overlap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StemQuality {
    Medium,
    High,
    Highest,
}

impl StemQuality {
    /// Relative run time (donor figures for v1-Large, not a CFA4 measurement).
    fn cost(self) -> u64 {
        match self {
            Self::Medium => 1,
            Self::High => 3,
            Self::Highest => 6,
        }
    }
}

/// Named presets of the user interface. The user may override model and quality.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StemProfile {
    Quality,
    #[default]
    Balanced,
    Fast,
    Dereverb,
}

impl StemProfile {
    pub fn defaults(self) -> (StemModel, StemQuality) {
        match self {
            Self::Quality => (StemModel::V1Large, StemQuality::Highest),
            Self::Balanced => (StemModel::V1Large, StemQuality::High),
            Self::Fast => (StemModel::V1Small, StemQuality::Medium),
            Self::Dereverb => (StemModel::DereverbV1Large, StemQuality::Highest),
        }
    }
}

/// Where the model runs. Always named; there is no automatic choice and no silent fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum StemDevice {
    Cpu,
    Cuda(u8),
}

impl From<StemDevice> for String {
    fn from(d: StemDevice) -> Self {
        match d {
            StemDevice::Cpu => "cpu".to_owned(),
            StemDevice::Cuda(n) => format!("cuda:{n}"),
        }
    }
}

impl TryFrom<String> for StemDevice {
    type Error = StemError;

    fn try_from(s: String) -> StemResult<Self> {
        if s == "cpu" {
            return Ok(Self::Cpu);
        }
        s.strip_prefix("cuda:")
            .filter(|n| !n.is_empty() && n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse().ok())
            .map(Self::Cuda)
            .ok_or(StemError::Invalid("device must be `cpu` or `cuda:N`"))
    }
}

/// Decoded source audio, written by CFA4 into the job folder (the worker decodes no media).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemInput {
    /// Plain file name in the job folder: interleaved little-endian f32 PCM.
    pub file: String,
    /// SHA-256 of that file.
    pub sha256: String,
    /// SHA-256 of the project asset the PCM was decoded from.
    pub source_sha256: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// Samples per channel. Every stem has exactly this many.
    pub frames: u64,
}

impl StemInput {
    fn validate(&self) -> StemResult<()> {
        if !matches!(self.channels, 1 | 2) {
            return Err(StemError::UnsupportedChannels(self.channels));
        }
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&self.sample_rate) {
            return Err(StemError::Invalid("sample rate is out of range"));
        }
        if self.frames == 0 {
            return Err(StemError::Invalid("input has no samples"));
        }
        check_name(&self.file)?;
        check_sha(&self.sha256)?;
        check_sha(&self.source_sha256)?;
        self.bytes().map(|_| ())
    }

    /// Size of one file of this length and channel count.
    fn bytes(&self) -> StemResult<u64> {
        self.frames.checked_mul(u64::from(self.channels)).and_then(|n| n.checked_mul(BYTES_PER_SAMPLE)).ok_or(StemError::InputTooLarge)
    }

    /// Length in whole seconds, rounded up.
    fn seconds(&self) -> u64 {
        self.frames.div_ceil(u64::from(self.sample_rate.max(1)))
    }
}

/// One converted (SafeTensors) model file, verified by the worker before loading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemModelFile {
    pub path: String,
    pub sha256: String,
}

/// One separator file and the stems it estimates, in the order of its outputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemSeparatorFile {
    pub path: String,
    pub sha256: String,
    pub stems: Vec<AudioStemKind>,
}

/// An installed model package: one encoder and its separators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemModelPackage {
    pub model: StemModel,
    pub encoder: StemModelFile,
    pub separators: Vec<StemSeparatorFile>,
}

/// What the worker is asked to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemRequest {
    pub job_id: String,
    pub operation: StemOperation,
    pub profile: StemProfile,
    pub quality: StemQuality,
    pub device: StemDevice,
    pub package: StemModelPackage,
    /// Only a stored acceptance sets this; no code path assumes it.
    pub license_accepted: bool,
    pub input: StemInput,
    /// The stems to write, each once.
    pub stems: Vec<AudioStemKind>,
}

impl StemRequest {
    /// Checks everything that needs no file system.
    pub fn validate(&self) -> StemResult<()> {
        check_name(&self.job_id)?;
        if !self.license_accepted {
            return Err(StemError::LicenseMissing);
        }
        if self.package.model.operation() != self.operation {
            return Err(StemError::Invalid("the model does not do this operation"));
        }
        let expected = self.package.model.separator_stems();
        if self.package.separators.len() != expected.len() || !self.package.separators.iter().zip(expected).all(|(f, s)| f.stems == *s) {
            return Err(StemError::Invalid("the separators do not match the model"));
        }
        let encoder = (&self.package.encoder.path, &self.package.encoder.sha256);
        for (path, sha256) in std::iter::once(encoder).chain(self.package.separators.iter().map(|f| (&f.path, &f.sha256))) {
            if path.is_empty() {
                return Err(StemError::ModelMissing(self.package.model.id().to_owned()));
            }
            check_sha(sha256)?;
        }
        if self.stems.is_empty() {
            return Err(StemError::Invalid("no stem selected"));
        }
        for (i, stem) in self.stems.iter().enumerate() {
            if !self.operation.stems().contains(stem) {
                return Err(StemError::Invalid("the operation does not produce this stem"));
            }
            if self.stems.iter().take(i).any(|s| s == stem) {
                return Err(StemError::Invalid("a stem is listed twice"));
            }
        }
        self.input.validate()
    }

    /// Disk the stems need: 32-bit float, the input's length and channel count.
    pub fn output_bytes(&self) -> StemResult<u64> {
        let stems = u64::try_from(self.stems.len()).map_err(|_| StemError::InputTooLarge)?;
        self.input.bytes()?.checked_mul(stems).ok_or(StemError::InputTooLarge)
    }

    /// Disk the worker needs while it runs, on top of the stems: the 44.1 kHz stereo mixture, one
    /// such file for every computed stem (also the unselected ones) and the chunk weights. The
    /// chunked processing keeps these on disk instead of in memory.
    pub fn scratch_bytes(&self) -> StemResult<u64> {
        let rate = u64::from(self.input.sample_rate.max(1));
        let frames = self.input.frames.checked_mul(u64::from(MODEL_SAMPLE_RATE)).ok_or(StemError::InputTooLarge)?.div_ceil(rate);
        // At most one chunk of reflected samples is added at each end.
        let frames = frames.checked_add(2 * u64::from(CHUNK_SECONDS * MODEL_SAMPLE_RATE)).ok_or(StemError::InputTooLarge)?;
        let computed: usize = self.package.model.separator_stems().iter().map(|s| s.len()).sum();
        let stereo_files = u64::try_from(computed).map_err(|_| StemError::InputTooLarge)?.saturating_add(1);
        let per_frame = stereo_files.saturating_mul(2 * BYTES_PER_SAMPLE).saturating_add(BYTES_PER_SAMPLE);
        frames.checked_mul(per_frame).ok_or(StemError::InputTooLarge)
    }

    /// Refuses the job before it starts: the AI hardware floor (12 GB VRAM / 16 GB RAM, also for
    /// a CPU run) and the free disk space of the job folder.
    pub fn admit(&self, hardware: HardwareSnapshot, free_disk_bytes: u64) -> StemResult<()> {
        self.validate()?;
        admit_ai(hardware).map_err(|e| StemError::OutOfMemory(e.to_string()))?;
        let need = self.output_bytes()?.checked_add(self.scratch_bytes()?).ok_or(StemError::InputTooLarge)?;
        if need > free_disk_bytes {
            return Err(StemError::DiskSpace { need, free: free_disk_bytes });
        }
        Ok(())
    }

    /// Run deadline for the supervisor, in seconds. A generous preliminary bound (the
    /// measurement is S4): model loading plus the audio length times the quality cost, ten times
    /// that on the CPU.
    pub fn timeout_seconds(&self) -> u64 {
        let device = match self.device {
            StemDevice::Cpu => 10,
            StemDevice::Cuda(_) => 1,
        };
        self.input.seconds().saturating_mul(self.quality.cost()).saturating_mul(device).saturating_add(600)
    }

    /// Time a `cancel` may take before the worker is killed: one chunk has to finish.
    pub fn cancel_grace_seconds(&self) -> u64 {
        match self.device {
            StemDevice::Cpu => 120,
            StemDevice::Cuda(_) => 15,
        }
    }
}

/// One written stem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemOutput {
    pub stem: AudioStemKind,
    /// Plain file name in the job folder.
    pub file: String,
    pub sha256: String,
    pub frames: u64,
    pub sample_rate: u32,
    pub channels: u16,
}

/// What the worker answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StemResponse {
    pub job_id: String,
    pub device: StemDevice,
    pub runtime_version: String,
    pub outputs: Vec<StemOutput>,
}

impl StemResponse {
    /// Accepts only a complete result for `request`: every selected stem once, the input's length,
    /// rate and channel count, on the requested device. A mono input gives mono stems.
    pub fn validate(&self, request: &StemRequest) -> StemResult<()> {
        if self.job_id != request.job_id {
            return Err(StemError::BadResult("another job"));
        }
        if self.device != request.device {
            return Err(StemError::BadResult("another device"));
        }
        if self.runtime_version.is_empty() {
            return Err(StemError::BadResult("no runtime version"));
        }
        if self.outputs.len() != request.stems.len() {
            return Err(StemError::BadResult("wrong number of stems"));
        }
        let input = &request.input;
        for (i, out) in self.outputs.iter().enumerate() {
            if !request.stems.contains(&out.stem) || self.outputs.iter().take(i).any(|o| o.stem == out.stem) {
                return Err(StemError::BadResult("unexpected or repeated stem"));
            }
            if out.frames != input.frames || out.sample_rate != input.sample_rate || out.channels != input.channels {
                return Err(StemError::BadResult("length or format differs from the input"));
            }
            check_name(&out.file).map_err(|_| StemError::BadResult("unsafe file name"))?;
            check_sha(&out.sha256).map_err(|_| StemError::BadResult("bad SHA-256"))?;
            if out.file == input.file || self.outputs.iter().take(i).any(|o| o.file == out.file) {
                return Err(StemError::BadResult("a file name is used twice"));
            }
        }
        Ok(())
    }

    /// Provenance row of the job (class `AI_TRANSFORMED`). The model gives no confidence, so none
    /// is recorded.
    pub fn provenance(&self, request: &StemRequest, created_at: DateTime<Utc>) -> StemResult<AudioJobProvenance> {
        self.validate(request)?;
        let mut all = String::new();
        let mut outputs = Vec::new();
        for out in &self.outputs {
            all.push_str(&out.sha256);
            outputs.push(json!({ "stem": out.stem.token(), "sha256": out.sha256 }));
        }
        let package = &request.package;
        let separators: Vec<&str> = package.separators.iter().map(|f| f.sha256.as_str()).collect();
        // 3+ channels never get here; a mono input is duplicated for the model and mixed back.
        let params_json = json!({
            "capability": request.operation.capability(),
            "class": "AI_TRANSFORMED",
            "state": "completed",
            "profile": request.profile,
            "quality": request.quality,
            "device": request.device,
            "code_commit": CODE_COMMIT,
            "encoder_sha256": package.encoder.sha256,
            "separator_sha256": separators,
            "mono_downmix": request.input.channels == 1,
            "outputs": outputs,
        });
        let provenance = AudioJobProvenance {
            job_id: request.job_id.clone(),
            source_sha256: request.input.source_sha256.clone(),
            output_sha256: sha256_hex(all.as_bytes()),
            model_id: package.model.id().to_owned(),
            model_version: WEIGHTS_REVISION.to_owned(),
            runtime_version: self.runtime_version.clone(),
            backend: "pytorch".to_owned(),
            params_json,
            sample_rate: request.input.sample_rate,
            channels: request.input.channels,
            created_at_unix: u64::try_from(created_at.timestamp()).unwrap_or(0),
            consent_id: None,
            audit_hash: None,
        };
        provenance.validate().map_err(|_| StemError::BadResult("provenance is incomplete"))?;
        Ok(provenance)
    }
}

/// A name that cannot leave the job folder.
fn check_name(name: &str) -> StemResult<()> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if ok { Ok(()) } else { Err(StemError::Invalid("not a plain file name")) }
}

fn check_sha(hex: &str) -> StemResult<()> {
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        Ok(())
    } else {
        Err(StemError::Invalid("need 64 lowercase hex characters"))
    }
}

//! Pipeline refusals. Every hostile input is an error value (R2.1).

/// Why a P0 audio pipeline call was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PipelineError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("model file is missing: {0}")]
    ModelMissing(String),
    #[error("automatic model or runtime download is refused")]
    AutoDownloadRefused,
    #[error("Kokoro-82M does not support Hungarian")]
    KokoroHungarianRefused,
    #[error("language `{0}` is not supported by the selected P0 engine")]
    LanguageUnsupported(String),
    #[error("AI hardware floor: {0}")]
    HardwareFloor(String),
    #[error("runtime: {0}")]
    Runtime(String),
    #[error("alignment: {0}")]
    Align(String),
    #[error("provenance: {0}")]
    Provenance(String),
    #[error("captions: {0}")]
    Captions(String),
    #[error("voice consent: {0}")]
    Consent(String),
    #[error("licence: {0}")]
    License(String),
    #[error("voice studio: {0}")]
    VoiceStudio(String),
    #[error("separation: {0}")]
    Separation(String),
    #[error("conlang: {0}")]
    Conlang(String),
    #[error(transparent)]
    Mcp(#[from] crate::mcp::McpGateError),
}

pub type Result<T> = std::result::Result<T, PipelineError>;

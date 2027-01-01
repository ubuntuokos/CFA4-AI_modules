//! Errors of the managed ComfyUI.

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ComfyError {
    #[error("bad pin: {0}")]
    BadPin(&'static str),
    #[error("the user has not approved this ComfyUI version")]
    NotApproved,
    #[error("download failed: {0}")]
    Source(String),
    #[error("the downloaded archive does not match the pinned SHA-256")]
    HashMismatch,
    #[error("the download is larger than the pinned size")]
    TooLarge,
    #[error("already installed at {0}")]
    AlreadyInstalled(String),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("bad archive: {0}")]
    BadArchive(&'static str),
    #[error("bad path: {0}")]
    BadPath(&'static str),
    #[error("{0}")]
    Process(String),
    #[error("bad record: {0}")]
    BadRecord(String),
}

pub(crate) fn io(e: impl std::fmt::Display) -> ComfyError {
    ComfyError::Io(e.to_string())
}

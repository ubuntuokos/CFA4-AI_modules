/// A rejection. `path` is a JSON Pointer into the offending message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    /// A described field carries a value the specification rejects.
    #[error("malformed value at {path}: {reason}")]
    Malformed { path: String, reason: String },
    /// The stream or surface order rules are broken.
    #[error("{0}")]
    Sequence(String),
    /// A limit of [`crate::Limits`] is exceeded.
    #[error("limit exceeded: {0}")]
    Limit(&'static str),
    /// Valid protocol that CFA4 refuses (for example `openUrl`).
    #[error("refused at {path}: {reason}")]
    Refused { path: String, reason: String },
}

impl ProtocolError {
    pub(crate) fn malformed(path: &str, reason: impl Into<String>) -> Self {
        Self::Malformed { path: if path.is_empty() { "/".into() } else { path.into() }, reason: reason.into() }
    }

    pub(crate) fn sequence(reason: impl Into<String>) -> Self {
        Self::Sequence(reason.into())
    }
}

/// Material that was dropped, stripped or replaced. Never silent: the host logs
/// it and the UI shows a compatibility notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning(pub String);

impl std::fmt::Display for Warning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

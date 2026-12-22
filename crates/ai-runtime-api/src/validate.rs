//! Request, manifest and path validation (plan §13.1, S4, S5, AC-03).
//!
//! Every number and path here is hostile input: nothing indexes, nothing
//! allocates by a caller-supplied size, nothing divides.

use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{InferenceInput, InferenceRequest, InferenceTask, ModelManifest, ResourcePolicy, RuntimeError};

/// Upper bounds applied before a request reaches any engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestLimits {
    pub max_prompt_bytes: usize,
    pub max_messages: usize,
    pub max_files: usize,
    pub max_stop_sequences: usize,
    pub max_stop_sequence_bytes: usize,
    pub max_output_tokens: u32,
    pub max_schema_bytes: usize,
    pub max_payload_bytes: usize,
    pub max_id_bytes: usize,
}

impl Default for RequestLimits {
    fn default() -> Self {
        Self {
            max_prompt_bytes: 4 * 1024 * 1024,
            max_messages: 1024,
            max_files: 256,
            max_stop_sequences: 16,
            max_stop_sequence_bytes: 256,
            max_output_tokens: 1 << 20,
            max_schema_bytes: 256 * 1024,
            max_payload_bytes: 4 * 1024 * 1024,
            max_id_bytes: 256,
        }
    }
}

fn invalid(msg: impl Into<String>) -> RuntimeError {
    RuntimeError::InvalidRequest(msg.into())
}

fn check_id(name: &str, value: &str, limits: &RequestLimits) -> Result<(), RuntimeError> {
    if value.is_empty() {
        return Err(invalid(format!("{name} is empty")));
    }
    if value.len() > limits.max_id_bytes {
        return Err(invalid(format!("{name} is too long")));
    }
    if value.chars().any(char::is_control) {
        return Err(invalid(format!("{name} contains a control character")));
    }
    Ok(())
}

/// Directories a request may read from. Empty means no local file input at all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathAllowlist {
    roots: Vec<PathBuf>,
}

impl PathAllowlist {
    /// Roots are canonicalised now, so a later symlink swap cannot widen them.
    pub fn new<I: IntoIterator<Item = PathBuf>>(roots: I) -> Result<Self, RuntimeError> {
        let mut out = Vec::new();
        for root in roots {
            let canon = std::fs::canonicalize(&root).map_err(|e| RuntimeError::SecurityRejected(format!("allowlist root {}: {e}", root.display())))?;
            out.push(canon);
        }
        Ok(Self { roots: out })
    }

    /// Resolves `path` (following symlinks) and accepts it only inside a root.
    /// A lexically absolute path with no `..` is required first, so traversal
    /// is refused even when the target does not exist.
    pub fn check(&self, path: &Path) -> Result<PathBuf, RuntimeError> {
        if !path.is_absolute() {
            return Err(RuntimeError::SecurityRejected("path must be absolute".into()));
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(RuntimeError::SecurityRejected("path contains '..'".into()));
        }
        let canon = std::fs::canonicalize(path).map_err(|e| RuntimeError::SecurityRejected(format!("path {}: {e}", path.display())))?;
        if self.roots.iter().any(|r| canon.starts_with(r)) {
            Ok(canon)
        } else {
            Err(RuntimeError::SecurityRejected(format!("path {} is outside the allowed directories", path.display())))
        }
    }
}

fn task_matches_input(task: &InferenceTask, input: &InferenceInput) -> bool {
    use InferenceInput as I;
    use InferenceTask as T;
    match task {
        T::TextGeneration => matches!(input, I::Text { .. } | I::Chat { .. }),
        T::ChatCompletion => matches!(input, I::Chat { .. }),
        T::Embedding => matches!(input, I::Text { .. } | I::Chat { .. } | I::LocalFiles { .. }),
        T::ImageUnderstanding | T::AudioTranscription | T::AudioGeneration | T::VideoUnderstanding => matches!(input, I::LocalFiles { .. } | I::Text { .. }),
        T::AudioTts | T::VoiceDesign | T::AudioSfxGen => matches!(input, I::Text { .. } | I::Structured { .. }),
        T::AudioVad | T::AudioAlign => matches!(input, I::LocalFiles { .. } | I::Structured { .. } | I::Text { .. }),
        T::StructuredExtraction => true,
        T::Custom { capability } => !capability.is_empty(),
    }
}

impl InferenceRequest {
    /// Validates the request against `limits` and, for file input, `allowlist`.
    /// Returns the canonical file paths (empty for non-file input).
    pub fn validate(&self, limits: &RequestLimits, allowlist: &PathAllowlist) -> Result<Vec<PathBuf>, RuntimeError> {
        check_id("job_id", &self.job_id, limits)?;
        check_id("model_id", &self.model_id, limits)?;
        check_id("trace_id", &self.trace_id, limits)?;
        if self.deadline_ms == Some(0) {
            return Err(invalid("deadline_ms must be greater than zero"));
        }
        if let ResourcePolicy::Strict { max_ram_bytes, .. } = &self.resource_policy
            && *max_ram_bytes == 0
        {
            return Err(invalid("strict policy needs a non-zero RAM bound"));
        }
        if !task_matches_input(&self.task, &self.input) {
            return Err(invalid("input kind does not fit the task"));
        }

        let o = &self.options;
        if let Some(n) = o.max_output_tokens
            && (n == 0 || n > limits.max_output_tokens)
        {
            return Err(invalid("max_output_tokens out of range"));
        }
        if let Some(t) = o.temperature
            && (!t.is_finite() || !(0.0..=2.0).contains(&t))
        {
            return Err(invalid("temperature must be in 0..=2"));
        }
        if let Some(p) = o.top_p
            && (!p.is_finite() || p <= 0.0 || p > 1.0)
        {
            return Err(invalid("top_p must be in (0, 1]"));
        }
        if o.stop_sequences.len() > limits.max_stop_sequences || o.stop_sequences.iter().any(|s| s.is_empty() || s.len() > limits.max_stop_sequence_bytes) {
            return Err(invalid("stop sequences out of range"));
        }
        if let Some(schema) = &o.structured_output_schema
            && schema.to_string().len() > limits.max_schema_bytes
        {
            return Err(invalid("structured output schema too large"));
        }

        match &self.input {
            InferenceInput::Text { prompt } => {
                if prompt.is_empty() || prompt.len() > limits.max_prompt_bytes {
                    return Err(invalid("prompt empty or too large"));
                }
                Ok(Vec::new())
            }
            InferenceInput::Chat { messages } => {
                if messages.is_empty() || messages.len() > limits.max_messages {
                    return Err(invalid("message count out of range"));
                }
                let mut total = 0usize;
                for m in messages {
                    if !matches!(m.role.as_str(), "system" | "user" | "assistant" | "tool") {
                        return Err(invalid("unknown chat role"));
                    }
                    total = total.saturating_add(m.content.len());
                }
                if total > limits.max_prompt_bytes {
                    return Err(invalid("chat too large"));
                }
                Ok(Vec::new())
            }
            InferenceInput::LocalFiles { paths, instruction } => {
                if paths.is_empty() || paths.len() > limits.max_files {
                    return Err(invalid("file count out of range"));
                }
                if instruction.len() > limits.max_prompt_bytes {
                    return Err(invalid("instruction too large"));
                }
                paths.iter().map(|p| allowlist.check(p)).collect()
            }
            InferenceInput::Structured { payload } => {
                if payload.to_string().len() > limits.max_payload_bytes {
                    return Err(invalid("payload too large"));
                }
                Ok(Vec::new())
            }
        }
    }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The registration gate (plan §4.2): an existing, user-supplied local file.
/// Never opens a URL; `source_uri` is not read.
pub fn validate_registration(manifest: &ModelManifest) -> Result<(), RuntimeError> {
    if manifest.id.is_empty() || manifest.display_name.is_empty() {
        return Err(invalid("model id and display name are required"));
    }
    if !manifest.user_installed {
        return Err(RuntimeError::SecurityRejected("only models the user installed can be registered".into()));
    }
    if !manifest.local_path.is_absolute() || manifest.local_path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(invalid("model path must be absolute and free of '..'"));
    }
    if let Some(h) = &manifest.sha256
        && !is_sha256_hex(h)
    {
        return Err(invalid("sha256 must be 64 hex digits"));
    }
    let meta = std::fs::metadata(&manifest.local_path).map_err(|e| RuntimeError::ModelIntegrity(format!("{}: {e}", manifest.local_path.display())))?;
    if !meta.is_file() {
        return Err(RuntimeError::ModelIntegrity("model path is not a regular file".into()));
    }
    Ok(())
}

/// SHA-256 of a file, read in bounded 1 MiB chunks.
pub fn sha256_file(path: &Path) -> Result<String, RuntimeError> {
    let mut f = File::open(path).map_err(|e| RuntimeError::ModelIntegrity(format!("{}: {e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| RuntimeError::ModelIntegrity(format!("{}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        match buf.get(..n) {
            Some(chunk) => hasher.update(chunk),
            None => return Err(RuntimeError::Internal("read returned more than the buffer".into())),
        }
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// The `Ready` precondition (AC-03): file present, size and hash match, licence
/// accepted. `LicenseRequired` is reported after integrity so a damaged file is
/// never hidden behind a pending licence.
pub fn check_ready_preconditions(manifest: &ModelManifest) -> Result<(), RuntimeError> {
    let meta = std::fs::metadata(&manifest.local_path).map_err(|e| RuntimeError::ModelIntegrity(format!("missing: {e}")))?;
    if meta.len() != manifest.file_size_bytes {
        return Err(RuntimeError::ModelIntegrity("file size differs from the manifest".into()));
    }
    if let Some(expected) = &manifest.sha256 {
        let actual = sha256_file(&manifest.local_path)?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(RuntimeError::ModelIntegrity("sha256 mismatch".into()));
        }
    }
    if manifest.model_license.as_deref().is_none_or(str::is_empty) || !manifest.accepted_license {
        return Err(RuntimeError::LicenseRequired(manifest.id.clone()));
    }
    Ok(())
}

//! Stream acceptance: a silent end is never success (plan §4.3, F4 STOP).

use crate::{FinishReason, InferenceChunk, InferenceOutput, InferenceResponse, InferenceStream, JobId, RuntimeError};

/// Reads `stream` to its end and returns the assembled response. Fails if the
/// stream ends without a `Final` event, has data after `Final`, or carries an
/// error. `max_text_bytes` bounds memory (hostile engine output).
pub async fn collect_stream(job_id: JobId, mut stream: InferenceStream, max_text_bytes: usize) -> Result<InferenceResponse, RuntimeError> {
    let mut text = String::new();
    let mut finished: Option<InferenceChunk> = None;
    while let Some(item) = stream.recv().await {
        let chunk = item?;
        if finished.is_some() {
            return Err(RuntimeError::Internal("stream continued after its final event".into()));
        }
        match chunk {
            InferenceChunk::Text { delta } => {
                if text.len().saturating_add(delta.len()) > max_text_bytes {
                    return Err(RuntimeError::ResourceRejected("stream output exceeds the limit".into()));
                }
                text.push_str(&delta);
            }
            InferenceChunk::Json { .. } => {}
            f @ InferenceChunk::Final { .. } => finished = Some(f),
        }
    }
    match finished {
        Some(InferenceChunk::Final { finish_reason, usage, device_used, warnings }) => {
            if finish_reason == FinishReason::RuntimeError {
                return Err(RuntimeError::EngineCrashed("stream finished with a runtime error".into()));
            }
            if finish_reason == FinishReason::Cancelled {
                return Err(RuntimeError::Cancelled);
            }
            Ok(InferenceResponse {
                job_id,
                output: InferenceOutput::Text { content: text },
                finish_reason,
                usage,
                device_used,
                device_requested: None,
                warnings,
            })
        }
        _ => Err(RuntimeError::Internal("stream ended without a final event".into())),
    }
}

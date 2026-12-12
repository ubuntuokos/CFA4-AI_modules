//! Request/response mapping for `POST /v1/chat/completions` (OpenAI-compatible shape of the
//! pinned service). Only text generation and chat are mapped; every other input is refused
//! instead of being guessed. Nothing here is verified against a real model yet (Blocked: no
//! local GGUF in the test environment); the tests use captured-shape fixtures and a fake service.

use cfa4_ai_runtime_api::*;
use serde_json::{Value, json};

pub(crate) const COMPLETIONS_PATH: &str = "/v1/chat/completions";

pub(crate) fn build_body(r: &InferenceRequest, stream: bool) -> Result<Vec<u8>, RuntimeError> {
    if r.model_id.is_empty() {
        return Err(RuntimeError::InvalidRequest("model id is required".into()));
    }
    if !matches!(r.task, InferenceTask::TextGeneration | InferenceTask::ChatCompletion) {
        return Err(RuntimeError::ModelIncompatible(format!("task {:?} is not served by this adapter", r.task)));
    }
    let messages: Vec<Value> = match &r.input {
        InferenceInput::Text { prompt } => vec![json!({"role": "user", "content": prompt})],
        InferenceInput::Chat { messages } => messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect(),
        InferenceInput::LocalFiles { .. } | InferenceInput::Structured { .. } => {
            return Err(RuntimeError::ModelIncompatible("only text and chat inputs are mapped".into()));
        }
    };
    if messages.is_empty() {
        return Err(RuntimeError::InvalidRequest("no messages".into()));
    }
    if r.options.structured_output_schema.is_some() {
        return Err(RuntimeError::ModelIncompatible("structured output is not mapped yet".into()));
    }
    let o = &r.options;
    let mut body = json!({"model": r.model_id, "messages": messages, "stream": stream});
    if let Some(map) = body.as_object_mut() {
        if let Some(v) = o.max_output_tokens {
            map.insert("max_tokens".into(), json!(v));
        }
        if let Some(v) = o.temperature {
            map.insert("temperature".into(), json!(v));
        }
        if let Some(v) = o.top_p {
            map.insert("top_p".into(), json!(v));
        }
        if let Some(v) = o.seed {
            map.insert("seed".into(), json!(v));
        }
        if !o.stop_sequences.is_empty() {
            map.insert("stop".into(), json!(o.stop_sequences));
        }
    }
    serde_json::to_vec(&body).map_err(|e| RuntimeError::Internal(e.to_string()))
}

pub(crate) fn map_status(status: u16, body: &[u8]) -> RuntimeError {
    let detail: String = String::from_utf8_lossy(body.get(..body.len().min(200)).unwrap_or_default()).into_owned();
    match status {
        401 | 403 => RuntimeError::SecurityRejected("the service refused the session token".into()),
        404 => RuntimeError::ModelIncompatible(format!("model not known to the service: {detail}")),
        400 | 422 => RuntimeError::InvalidRequest(detail),
        408 => RuntimeError::Timeout,
        429 | 503 => RuntimeError::ResourceRejected(format!("service busy or out of resources ({status})")),
        _ => RuntimeError::AdapterIncompatible(format!("service answered {status}: {detail}")),
    }
}

fn finish(reason: Option<&str>) -> FinishReason {
    match reason {
        Some("length") => FinishReason::LengthLimit,
        Some("stop") | None => FinishReason::Completed,
        Some("tool_calls") | Some("function_call") => FinishReason::ToolOrWorkflowBoundary,
        Some(_) => FinishReason::Completed,
    }
}

fn usage(v: &Value, elapsed_ms: u64) -> Option<InferenceUsage> {
    let u = v.get("usage")?;
    Some(InferenceUsage {
        input_tokens: u.get("prompt_tokens").and_then(Value::as_u64),
        output_tokens: u.get("completion_tokens").and_then(Value::as_u64),
        elapsed_ms,
        peak_ram_bytes: None,
        peak_vram_bytes: None,
    })
}

pub(crate) fn parse_completion(job_id: &JobId, body: &[u8], elapsed_ms: u64) -> Result<InferenceResponse, RuntimeError> {
    let v: Value = serde_json::from_slice(body).map_err(|e| RuntimeError::AdapterIncompatible(format!("completion body: {e}")))?;
    let choice = v.pointer("/choices/0").ok_or_else(|| RuntimeError::AdapterIncompatible("completion has no choices".into()))?;
    let content =
        choice.pointer("/message/content").and_then(Value::as_str).ok_or_else(|| RuntimeError::AdapterIncompatible("completion has no text".into()))?;
    Ok(InferenceResponse {
        job_id: job_id.clone(),
        output: InferenceOutput::Text { content: content.to_string() },
        finish_reason: finish(choice.get("finish_reason").and_then(Value::as_str)),
        usage: usage(&v, elapsed_ms),
        device_used: None,
        device_requested: None,
        warnings: Vec::new(),
    })
}

/// One decoded Server-Sent-Events data line.
pub(crate) enum Sse {
    Delta(String),
    Finish { reason: FinishReason, usage: Option<InferenceUsage> },
    Done,
    Ignore,
}

pub(crate) fn parse_sse_line(line: &str, elapsed_ms: u64) -> Result<Sse, RuntimeError> {
    let Some(data) = line.strip_prefix("data:") else { return Ok(Sse::Ignore) };
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(Sse::Done);
    }
    let v: Value = serde_json::from_str(data).map_err(|e| RuntimeError::AdapterIncompatible(format!("stream event: {e}")))?;
    let choice = v.pointer("/choices/0");
    if let Some(reason) = choice.and_then(|c| c.get("finish_reason")).and_then(Value::as_str) {
        return Ok(Sse::Finish { reason: finish(Some(reason)), usage: usage(&v, elapsed_ms) });
    }
    Ok(match choice.and_then(|c| c.pointer("/delta/content")).and_then(Value::as_str) {
        Some(t) if !t.is_empty() => Sse::Delta(t.to_string()),
        _ => Sse::Ignore,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(input: InferenceInput) -> InferenceRequest {
        InferenceRequest {
            job_id: "j1".into(),
            model_id: "m".into(),
            task: InferenceTask::ChatCompletion,
            input,
            options: InferenceOptions {
                max_output_tokens: Some(16),
                temperature: Some(0.0),
                top_p: None,
                seed: Some(7),
                stop_sequences: vec!["END".into()],
                stream: false,
                structured_output_schema: None,
            },
            device_preference: DevicePreference::Auto,
            resource_policy: ResourcePolicy::Interactive,
            deadline_ms: None,
            trace_id: "t".into(),
        }
    }

    #[test]
    fn body_carries_the_options_and_refuses_unmapped_inputs() {
        let b = build_body(&req(InferenceInput::Text { prompt: "hi".into() }), true).unwrap();
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(v["model"], "m");
        assert_eq!(v["stream"], true);
        assert_eq!(v["max_tokens"], 16);
        assert_eq!(v["seed"], 7);
        assert_eq!(v["stop"][0], "END");
        assert_eq!(v["messages"][0]["content"], "hi");
        assert!(matches!(
            build_body(&req(InferenceInput::LocalFiles { paths: vec![], instruction: String::new() }), false),
            Err(RuntimeError::ModelIncompatible(_))
        ));
        let mut r = req(InferenceInput::Chat { messages: vec![] });
        assert!(matches!(build_body(&r, false), Err(RuntimeError::InvalidRequest(_))));
        r.task = InferenceTask::Embedding;
        assert!(matches!(build_body(&r, false), Err(RuntimeError::ModelIncompatible(_))));
    }

    #[test]
    fn completion_and_status_mapping() {
        let body =
            br#"{"choices":[{"message":{"role":"assistant","content":"ok"},"finish_reason":"length"}],"usage":{"prompt_tokens":3,"completion_tokens":1}}"#;
        let r = parse_completion(&"j".into(), body, 5).unwrap();
        assert_eq!(r.finish_reason, FinishReason::LengthLimit);
        assert!(matches!(&r.output, InferenceOutput::Text { content } if content == "ok"));
        assert_eq!(r.usage.unwrap().output_tokens, Some(1));
        assert!(parse_completion(&"j".into(), b"{}", 0).is_err());
        assert!(matches!(map_status(401, b""), RuntimeError::SecurityRejected(_)));
        assert!(matches!(map_status(404, b"x"), RuntimeError::ModelIncompatible(_)));
        assert!(matches!(map_status(503, b""), RuntimeError::ResourceRejected(_)));
    }

    #[test]
    fn sse_lines() {
        assert!(matches!(parse_sse_line("data: [DONE]", 0).unwrap(), Sse::Done));
        assert!(matches!(parse_sse_line(": keepalive", 0).unwrap(), Sse::Ignore));
        assert!(matches!(parse_sse_line(r#"data: {"choices":[{"delta":{"content":"a"}}]}"#, 0).unwrap(), Sse::Delta(t) if t == "a"));
        assert!(matches!(
            parse_sse_line(r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#, 0).unwrap(),
            Sse::Finish { reason: FinishReason::Completed, .. }
        ));
        assert!(parse_sse_line("data: {oops", 0).is_err());
    }

    /// F7: hostile stream events and completion bodies never panic.
    #[test]
    fn sse_and_completion_survive_random_and_mutated_input() {
        let mut st = 0x0BAD_C0DE_1234_5678u64;
        let mut next = || {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            st
        };
        let valid = br#"data: {"choices":[{"delta":{"content":"a"},"finish_reason":null}],"usage":{"prompt_tokens":1}}"#.to_vec();
        for _ in 0..20_000 {
            let mut m = valid.clone();
            for _ in 0..=(next() % 4) {
                let i = (next() as usize) % m.len();
                m[i] = next().to_le_bytes()[0];
            }
            if next() % 3 == 0 {
                m.truncate((next() as usize) % valid.len());
            }
            let _ = parse_sse_line(&String::from_utf8_lossy(&m), 0);
            let _ = parse_completion(&"j".into(), &m, 0);
            let n = (next() % 120) as usize;
            let rnd: Vec<u8> = (0..n).map(|_| next().to_le_bytes()[0]).collect();
            let _ = parse_sse_line(&String::from_utf8_lossy(&rnd), 0);
            let _ = parse_completion(&"j".into(), &rnd, 0);
        }
    }
}

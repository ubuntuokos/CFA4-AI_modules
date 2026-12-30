//! Requests to a local OpenAI-compatible server. Every answer is hostile input: bounded sizes, no
//! redirect, no retry, and a stream that ends without saying so is a failure.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use cfa4_ai_runtime_api::{FinishReason, RuntimeError};
use cfa4_llm_worker::http::{self, MAX_ERROR_BODY, Next, Response};
use cfa4_provider::{Capabilities, Endpoint, LocalAddress, Loopback, MAX_MODEL_NAME, PolicyError, Sourced};
use serde_json::{Value, json};

use crate::wire::{ChatRequest, Event, Health, ModelInfo};

const READ_TICK: Duration = Duration::from_millis(100);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Time limit of a health or model list request.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_TIMEOUT_MS: u64 = 600_000;
const MAX_TIMEOUT_MS: u64 = 86_400_000;
const MAX_LIST_BODY: usize = 8 << 20;
const MAX_BODY: usize = 48 << 20;
const MAX_TEXT: usize = 32 << 20;
const MAX_MODELS: usize = 1000;
const MAX_MESSAGES: usize = 256;
const MAX_PROMPT: usize = 8 << 20;

fn crashed(what: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::EngineCrashed(format!("local server: {what}"))
}

pub(crate) fn refused(e: PolicyError) -> RuntimeError {
    match e {
        PolicyError::Gateway(_) | PolicyError::External(_) => RuntimeError::SecurityRejected(e.to_string()),
        _ => RuntimeError::InvalidRequest(e.to_string()),
    }
}

fn socket_address(a: LocalAddress) -> SocketAddr {
    let ip = match a.host {
        Loopback::V4 => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Loopback::V6 => IpAddr::V6(Ipv6Addr::LOCALHOST),
    };
    SocketAddr::new(ip, a.port)
}

/// Stops a request: the deadline passed, or the engine went away.
pub(crate) struct Watch<'a> {
    pub deadline: Instant,
    pub cancelled: &'a dyn Fn() -> bool,
}

impl Watch<'_> {
    fn check(&self) -> Result<(), RuntimeError> {
        if (self.cancelled)() {
            return Err(RuntimeError::Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(RuntimeError::Timeout);
        }
        Ok(())
    }
}

fn open(address: LocalAddress, method: &str, path: &str, body: Option<&[u8]>, watch: &Watch<'_>) -> Result<Response<TcpStream>, RuntimeError> {
    watch.check()?;
    let io = |e: std::io::Error| crashed(e);
    let mut stream = TcpStream::connect_timeout(&socket_address(address), CONNECT_TIMEOUT).map_err(|e| crashed(format!("cannot connect to {address}: {e}")))?;
    stream.set_read_timeout(Some(READ_TICK)).map_err(io)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).map_err(io)?;
    // Some servers (Ollama) refuse a request whose Host is not a local name.
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAccept: text/event-stream, application/json\r\n");
    if let Some(b) = body {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).map_err(io)?;
    if let Some(b) = body {
        stream.write_all(b).map_err(io)?;
    }
    let mut waiting = || watch.check().is_ok();
    http::read_head(stream, &mut waiting).map_err(|e| watch.check().err().unwrap_or_else(|| crashed(e)))
}

fn line(resp: &mut Response<TcpStream>, watch: &Watch<'_>) -> Result<Option<String>, RuntimeError> {
    loop {
        watch.check()?;
        match resp.next_line().map_err(crashed)? {
            Next::Line(l) => return Ok(Some(l)),
            Next::Tick => {}
            Next::End => return Ok(None),
        }
    }
}

fn body(resp: &mut Response<TcpStream>, max: usize, watch: &Watch<'_>) -> Result<String, RuntimeError> {
    let mut out = String::new();
    while let Some(l) = line(resp, watch)? {
        if out.len().saturating_add(l.len()) >= max {
            return Err(crashed("the answer is too large"));
        }
        out.push_str(&l);
        out.push('\n');
    }
    Ok(out)
}

fn json_body(resp: &mut Response<TcpStream>, watch: &Watch<'_>, max: usize) -> Result<Value, RuntimeError> {
    let text = body(resp, max, watch)?;
    serde_json::from_str(&text).map_err(|e| crashed(format!("the answer is not JSON: {e}")))
}

fn status_error(resp: &mut Response<TcpStream>, watch: &Watch<'_>) -> RuntimeError {
    let status = resp.status;
    let text = body(resp, MAX_ERROR_BODY, watch).unwrap_or_default();
    let message: String = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.pointer("/error/message").or_else(|| v.get("error")).and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect();
    let text = format!("the local server answered {status}: {message}");
    match status {
        400 | 404 | 422 => RuntimeError::InvalidRequest(text),
        401 | 403 => RuntimeError::SecurityRejected(format!("{text} (keys are not supported yet)")),
        429 => RuntimeError::ResourceRejected(text),
        _ => RuntimeError::EngineCrashed(text),
    }
}

/// The names Ollama marks as running on another host (`/api/tags`). Other servers do not have the
/// path. A server that fails to answer is not assumed to be local: the request fails.
fn remote_models(address: LocalAddress, watch: &Watch<'_>) -> Result<BTreeSet<String>, RuntimeError> {
    let mut resp = open(address, "GET", "/api/tags", None, watch)?;
    match resp.status {
        200 => {}
        401 | 403 | 404 | 405 => return Ok(BTreeSet::new()),
        _ => return Err(status_error(&mut resp, watch)),
    }
    let v = json_body(&mut resp, watch, MAX_LIST_BODY)?;
    let marked = |m: &Value| ["remote_host", "remote_model"].iter().any(|k| m.get(k).and_then(Value::as_str).is_some_and(|s| !s.is_empty()));
    Ok(v.get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| marked(m))
        .flat_map(|m| ["name", "model"].iter().filter_map(|k| m.get(k).and_then(Value::as_str)).map(str::to_owned).collect::<Vec<_>>())
        .collect())
}

fn is_remote(remote: &BTreeSet<String>, model: &str) -> bool {
    remote.contains(model) || (!model.contains(':') && remote.contains(&format!("{model}:latest")))
}

/// The model list of a server: each entry's id and what the server claims about it.
fn model_entries(address: LocalAddress, watch: &Watch<'_>) -> Result<Vec<(String, Capabilities)>, RuntimeError> {
    let mut resp = open(address, "GET", "/v1/models", None, watch)?;
    if resp.status != 200 {
        return Err(status_error(&mut resp, watch));
    }
    let v = json_body(&mut resp, watch, MAX_LIST_BODY)?;
    let data = v.get("data").and_then(Value::as_array).ok_or_else(|| crashed("the model list has no `data`"))?;
    Ok(data
        .iter()
        .take(MAX_MODELS)
        .filter_map(|m| {
            let id = m.get("id").and_then(Value::as_str)?;
            if id.is_empty() || id.len() > MAX_MODEL_NAME || id.chars().any(char::is_control) {
                return None;
            }
            let context_tokens = m.get("max_model_len").and_then(Value::as_u64).map(Sourced::claimed);
            Some((id.to_owned(), Capabilities { context_tokens, ..Capabilities::default() }))
        })
        .collect())
}

pub(crate) fn models(endpoint: &Endpoint, watch: &Watch<'_>) -> Result<Vec<ModelInfo>, RuntimeError> {
    let entries = model_entries(endpoint.address, watch)?;
    let remote = remote_models(endpoint.address, watch)?;
    Ok(entries.into_iter().map(|(id, capabilities)| ModelInfo { class: endpoint.class(&id, is_remote(&remote, &id)), id, capabilities }).collect())
}

/// Reachability and the number of models.
pub(crate) fn probe(address: LocalAddress, watch: &Watch<'_>) -> (Health, usize) {
    match model_entries(address, watch) {
        Ok(m) => (Health::Reachable, m.len()),
        Err(RuntimeError::SecurityRejected(_)) => (Health::NeedsKey, 0),
        Err(_) => (Health::Unreachable, 0),
    }
}

pub(crate) fn timeout_of(request: &ChatRequest) -> Duration {
    Duration::from_millis(request.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS).clamp(1, MAX_TIMEOUT_MS))
}

fn chat_body(r: &ChatRequest) -> Result<Vec<u8>, RuntimeError> {
    let invalid = |why: &str| Err(RuntimeError::InvalidRequest(why.to_owned()));
    if r.messages.is_empty() || r.messages.len() > MAX_MESSAGES {
        return invalid("1..=256 chat messages are needed");
    }
    let mut size = 0usize;
    for m in &r.messages {
        if !matches!(m.role.as_str(), "system" | "user" | "assistant") {
            return invalid("unsupported chat role");
        }
        size = size.saturating_add(m.content.len());
    }
    if size > MAX_PROMPT {
        return invalid("the prompt is too large");
    }
    let messages: Vec<Value> = r.messages.iter().map(|m| json!({ "role": m.role, "content": m.content })).collect();
    let mut body = json!({ "model": r.model, "messages": messages, "stream": r.stream });
    if r.stream {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if let Some(n) = r.max_tokens {
        body["max_tokens"] = json!(n);
    }
    if let Some(t) = r.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(p) = r.top_p {
        body["top_p"] = json!(p);
    }
    if let Some(s) = r.seed {
        body["seed"] = json!(s);
    }
    if !r.stop.is_empty() {
        body["stop"] = json!(r.stop);
    }
    serde_json::to_vec(&body).map_err(|e| RuntimeError::InvalidRequest(e.to_string()))
}

#[derive(Default)]
struct Totals {
    finish: Option<FinishReason>,
    input: Option<u64>,
    output: Option<u64>,
}

impl Totals {
    fn take(&mut self, v: &Value) {
        if let Some(reason) = v.pointer("/choices/0/finish_reason").and_then(Value::as_str) {
            self.finish = Some(match reason {
                "length" => FinishReason::LengthLimit,
                "tool_calls" => FinishReason::ToolOrWorkflowBoundary,
                _ => FinishReason::Completed,
            });
        }
        if let Some(u) = v.get("usage") {
            self.input = u.get("prompt_tokens").and_then(Value::as_u64).or(self.input);
            self.output = u.get("completion_tokens").and_then(Value::as_u64).or(self.output);
        }
    }
}

/// One chat request. `emit` gets the text pieces; the returned event is the final `Done`.
pub(crate) fn chat(
    endpoint: &Endpoint,
    request: &ChatRequest,
    watch: &Watch<'_>,
    emit: &mut dyn FnMut(String) -> Result<(), RuntimeError>,
) -> Result<Event, RuntimeError> {
    // Policy first: nothing of the request leaves before the destination is admitted.
    endpoint.admit(&request.model, false).map_err(refused)?;
    let body_bytes = chat_body(request)?;
    let started = Instant::now();
    let remote = remote_models(endpoint.address, watch)?;
    endpoint.admit(&request.model, is_remote(&remote, &request.model)).map_err(refused)?;
    let mut resp = open(endpoint.address, "POST", "/v1/chat/completions", Some(&body_bytes), watch)?;
    if resp.status != 200 {
        return Err(status_error(&mut resp, watch));
    }
    let mut totals = Totals::default();
    if request.stream {
        let mut size = 0usize;
        let mut ended = false;
        while let Some(l) = line(&mut resp, watch)? {
            let Some(data) = l.strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                ended = true;
                break;
            }
            let v: Value = serde_json::from_str(data).map_err(|e| crashed(format!("bad stream event: {e}")))?;
            if v.get("error").is_some() {
                return Err(crashed("the server reported an error in the stream"));
            }
            totals.take(&v);
            if let Some(piece) = v.pointer("/choices/0/delta/content").and_then(Value::as_str).filter(|p| !p.is_empty()) {
                size = size.saturating_add(piece.len());
                if size > MAX_TEXT {
                    return Err(crashed("the generated text is too large"));
                }
                emit(piece.to_owned())?;
            }
        }
        if !ended && totals.finish.is_none() {
            return Err(crashed("the stream ended early"));
        }
    } else {
        let v = json_body(&mut resp, watch, MAX_BODY)?;
        let text = v.pointer("/choices/0/message/content").and_then(Value::as_str).ok_or_else(|| crashed("the answer has no text"))?;
        if text.len() > MAX_TEXT {
            return Err(crashed("the generated text is too large"));
        }
        totals.take(&v);
        emit(text.to_owned())?;
    }
    Ok(Event::Done {
        finish: totals.finish.unwrap_or(FinishReason::Completed),
        input_tokens: totals.input,
        output_tokens: totals.output,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// A peer that closed early must not look like an error of ours.
pub(crate) fn peer_gone(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof)
}

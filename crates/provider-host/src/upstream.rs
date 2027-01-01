//! Requests to an OpenAI-compatible server, on this computer or over HTTPS. Every answer is hostile input: bounded sizes, no
//! redirect, no retry, and a stream that ends without saying so is a failure.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use cfa4_ai_runtime_api::{FinishReason, RuntimeError};
use cfa4_provider::{
    Address, Capabilities, ConsentSet, Declaration, Delivery, Endpoint, EndpointClass, LocalAddress, Loopback, MAX_MODEL_NAME, Outgoing, PolicyError, Sourced,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::http::{self, MAX_ERROR_BODY, Next, Response};
use crate::keys::{KeyError, KeySource, MAX_KEY};
use crate::tls::{Conn, Resolver, Roots};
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
    RuntimeError::EngineCrashed(format!("AI server: {what}"))
}

/// A failed chat and whether it may have run.
pub(crate) struct Failure {
    pub error: RuntimeError,
    pub delivery: Delivery,
}

/// What the requests of one host share.
pub(crate) struct Upstream<'a> {
    pub keys: &'a dyn KeySource,
    pub roots: &'a Roots,
    pub resolver: &'a Resolver,
    pub external: bool,
    pub consents: &'a ConsentSet,
}

/// Where one request goes: the socket, the `Host` header and the path prefix.
struct Target<'a> {
    address: &'a Address,
    key: Option<Zeroizing<Vec<u8>>>,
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

fn connect(target: &Target<'_>, via: &Upstream<'_>, watch: &Watch<'_>) -> Result<Conn, RuntimeError> {
    let shown = target.address;
    let cannot = |e: std::io::Error| crashed(format!("cannot connect to {shown}: {e}"));
    let addresses: Vec<SocketAddr> = match target.address {
        Address::Local(a) => vec![socket_address(*a)],
        Address::Https(a) => via.resolver.resolve(&a.https_host, a.port).map_err(cannot)?,
    };
    let mut last = std::io::Error::new(ErrorKind::NotFound, "the name has no address");
    let mut stream = None;
    for address in addresses {
        watch.check()?;
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = e,
        }
    }
    let Some(stream) = stream else { return Err(cannot(last)) };
    stream.set_read_timeout(Some(READ_TICK)).map_err(cannot)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).map_err(cannot)?;
    match target.address {
        Address::Local(_) => Ok(Conn::Plain(stream)),
        Address::Https(a) => {
            let mut waiting = || watch.check().is_ok();
            Conn::tls(stream, &a.https_host, via.roots, &mut waiting)
                .map_err(|e| watch.check().err().unwrap_or_else(|| RuntimeError::SecurityRejected(format!("{shown}: {e}"))))
        }
    }
}

/// `/v1/…` on this computer; the provider's own prefix outside it.
fn path_of(address: &Address, path: &str) -> String {
    match address {
        Address::Local(_) => path.to_owned(),
        Address::Https(a) => format!("{}{}", a.base, path.strip_prefix("/v1").unwrap_or(path)),
    }
}

/// Sends the request on an open connection. Redirects are answers like any other: not followed.
fn send(mut stream: Conn, target: &Target<'_>, method: &str, path: &str, body: Option<&[u8]>, watch: &Watch<'_>) -> Result<Response<Conn>, RuntimeError> {
    watch.check()?;
    let io = |e: std::io::Error| crashed(e);
    // Some servers (Ollama) refuse a request whose Host is not a local name.
    let host = match target.address {
        Address::Local(a) => a.to_string(),
        Address::Https(a) if a.port == 443 => a.https_host.clone(),
        Address::Https(a) => format!("{}:{}", a.https_host, a.port),
    };
    let path = path_of(target.address, path);
    let mut head = Zeroizing::new(
        format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAccept: text/event-stream, application/json\r\n").into_bytes(),
    );
    if let Some(b) = body {
        head.extend_from_slice(format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()).as_bytes());
    }
    if let Some(key) = &target.key {
        head.extend_from_slice(b"Authorization: Bearer ");
        head.extend_from_slice(key);
        head.extend_from_slice(b"\r\n");
    }
    head.extend_from_slice(b"\r\n");
    stream.write_all(&head).map_err(io)?;
    if let Some(b) = body {
        stream.write_all(b).map_err(io)?;
    }
    stream.flush().map_err(io)?;
    let mut waiting = || watch.check().is_ok();
    http::read_head(stream, &mut waiting).map_err(|e| watch.check().err().unwrap_or_else(|| crashed(e)))
}

fn line(resp: &mut Response<Conn>, watch: &Watch<'_>) -> Result<Option<String>, RuntimeError> {
    loop {
        watch.check()?;
        match resp.next_line().map_err(crashed)? {
            Next::Line(l) => return Ok(Some(l)),
            Next::Tick => {}
            Next::End => return Ok(None),
        }
    }
}

fn body(resp: &mut Response<Conn>, max: usize, watch: &Watch<'_>) -> Result<String, RuntimeError> {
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

fn json_body(resp: &mut Response<Conn>, watch: &Watch<'_>, max: usize) -> Result<Value, RuntimeError> {
    let text = body(resp, max, watch)?;
    serde_json::from_str(&text).map_err(|e| crashed(format!("the answer is not JSON: {e}")))
}

/// The server's own words, without control characters and without the key, should it repeat it.
fn status_error(resp: &mut Response<Conn>, target: &Target<'_>, watch: &Watch<'_>) -> RuntimeError {
    let status = resp.status;
    let text = body(resp, MAX_ERROR_BODY, watch).unwrap_or_default();
    let mut message: String = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.pointer("/error/message").or_else(|| v.get("error")).and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if let Some(key) = target.key.as_ref().and_then(|k| std::str::from_utf8(k).ok()) {
        message = message.replace(key, "…");
    }
    let message: String = message.chars().take(500).collect();
    let text = format!("the server answered {status}: {message}");
    match status {
        400 | 404 | 422 => RuntimeError::InvalidRequest(text),
        401 | 403 => RuntimeError::SecurityRejected(text),
        402 | 429 => RuntimeError::ResourceRejected(text),
        _ => RuntimeError::EngineCrashed(text),
    }
}

/// The names Ollama marks as running on another host (`/api/tags`). Other servers do not have the
/// path. A server that fails to answer is not assumed to be local: the request fails.
fn remote_models(target: &Target<'_>, via: &Upstream<'_>, watch: &Watch<'_>) -> Result<BTreeSet<String>, RuntimeError> {
    if matches!(target.address, Address::Https(_)) {
        return Ok(BTreeSet::new());
    }
    let mut resp = send(connect(target, via, watch)?, target, "GET", "/api/tags", None, watch)?;
    match resp.status {
        200 => {}
        401 | 403 | 404 | 405 => return Ok(BTreeSet::new()),
        _ => return Err(status_error(&mut resp, target, watch)),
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
fn model_entries(target: &Target<'_>, via: &Upstream<'_>, watch: &Watch<'_>) -> Result<Vec<(String, Capabilities)>, RuntimeError> {
    let mut resp = send(connect(target, via, watch)?, target, "GET", "/v1/models", None, watch)?;
    if resp.status != 200 {
        return Err(status_error(&mut resp, target, watch));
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

impl Upstream<'_> {
    /// The target of an endpoint, with its key. A provider over HTTPS needs an `external` host.
    fn target<'e>(&self, endpoint: &'e Endpoint) -> Result<Target<'e>, RuntimeError> {
        if matches!(endpoint.address, Address::Https(_)) && !self.external {
            return Err(RuntimeError::SecurityRejected("this host may not leave the computer".into()));
        }
        let key = if endpoint.needs_key {
            let key = self.keys.key(endpoint).map_err(|e: KeyError| RuntimeError::SecurityRejected(e.to_string()))?;
            // visible ASCII only: nothing that could add a header
            if key.is_empty() || key.len() > MAX_KEY || !key.iter().all(u8::is_ascii_graphic) {
                return Err(RuntimeError::SecurityRejected("the stored key is not usable in a request".into()));
            }
            Some(key)
        } else {
            None
        };
        Ok(Target { address: &endpoint.address, key })
    }

    pub(crate) fn models(&self, endpoint: &Endpoint, watch: &Watch<'_>) -> Result<Vec<ModelInfo>, RuntimeError> {
        let target = self.target(endpoint)?;
        let entries = model_entries(&target, self, watch)?;
        let remote = remote_models(&target, self, watch)?;
        Ok(entries.into_iter().map(|(id, capabilities)| ModelInfo { class: endpoint.class(&id, is_remote(&remote, &id)), id, capabilities }).collect())
    }

    /// Reachability and the number of models.
    pub(crate) fn probe(&self, endpoint: &Endpoint, watch: &Watch<'_>) -> (Health, usize) {
        let entries = self.target(endpoint).and_then(|t| model_entries(&t, self, watch));
        health_of(entries)
    }

    /// [`Upstream::probe`] of a port of this computer nobody has added.
    pub(crate) fn probe_local(&self, address: LocalAddress, watch: &Watch<'_>) -> (Health, usize) {
        let address = Address::Local(address);
        health_of(model_entries(&Target { address: &address, key: None }, self, watch))
    }

    /// Whether the request's data may go to this destination.
    fn admit(&self, endpoint: &Endpoint, request: &ChatRequest, server_says_remote: bool) -> Result<(), RuntimeError> {
        if request.model.is_empty() || request.model.len() > MAX_MODEL_NAME || request.model.chars().any(char::is_control) {
            return Err(RuntimeError::InvalidRequest("bad model name".into()));
        }
        let class = match &endpoint.address {
            Address::Https(_) => EndpointClass::External,
            Address::Local(_) => endpoint.class(&request.model, server_says_remote),
        };
        // A declared local server takes a request without stated origins (F5); stated ones are checked.
        if class == EndpointClass::LocalServer && endpoint.declaration == Declaration::LocalServer && request.origins.is_empty() {
            return Ok(());
        }
        let destination = endpoint.address.to_string();
        let out = Outgoing { class, project: request.project.as_ref(), endpoint: &endpoint.id, destination: &destination, origins: &request.origins };
        out.admit(self.consents).map_err(|e| RuntimeError::SecurityRejected(e.to_string()))
    }

    /// One chat request. `emit` gets the text pieces; the returned event is the final `Done`.
    pub(crate) fn chat(
        &self,
        endpoint: &Endpoint,
        request: &ChatRequest,
        watch: &Watch<'_>,
        emit: &mut dyn FnMut(String) -> Result<(), RuntimeError>,
    ) -> Result<Event, Failure> {
        let not_sent = |error| Failure { error, delivery: Delivery::NotSent };
        // Policy first: nothing of the request leaves before the destination is admitted.
        self.admit(endpoint, request, false).map_err(not_sent)?;
        let body_bytes = chat_body(request).map_err(not_sent)?;
        let started = Instant::now();
        let target = self.target(endpoint).map_err(not_sent)?;
        let remote = remote_models(&target, self, watch).map_err(not_sent)?;
        self.admit(endpoint, request, is_remote(&remote, &request.model)).map_err(not_sent)?;
        let stream = connect(&target, self, watch).map_err(not_sent)?;
        // From here on the server may have the request.
        let unknown = |error| Failure { error, delivery: Delivery::Unknown };
        let mut resp = send(stream, &target, "POST", "/v1/chat/completions", Some(&body_bytes), watch).map_err(unknown)?;
        if resp.status != 200 {
            let delivery = if matches!(resp.status, 400 | 401 | 402 | 403 | 404 | 422 | 429) { Delivery::Refused } else { Delivery::Unknown };
            return Err(Failure { error: status_error(&mut resp, &target, watch), delivery });
        }
        answer_of(resp, request.stream, started, watch, emit).map_err(unknown)
    }
}

fn health_of(entries: Result<Vec<(String, Capabilities)>, RuntimeError>) -> (Health, usize) {
    match entries {
        Ok(m) => (Health::Reachable, m.len()),
        Err(RuntimeError::SecurityRejected(_)) => (Health::NeedsKey, 0),
        Err(_) => (Health::Unreachable, 0),
    }
}

/// Reads the answer of an accepted chat request.
fn answer_of(
    mut resp: Response<Conn>,
    stream: bool,
    started: Instant,
    watch: &Watch<'_>,
    emit: &mut dyn FnMut(String) -> Result<(), RuntimeError>,
) -> Result<Event, RuntimeError> {
    let mut totals = Totals::default();
    if stream {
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

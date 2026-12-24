//! The AgentHost (CFA4-AI-JOBS-001 WP8, D5, owner decision 2026-12-23): the tool calls of an AI
//! job run in a separate, confined process, and **only queries run there**.
//!
//! - **The host** ([`serve`]) confines its own process with the `AgentHost` sandbox profile
//!   ([`confine`]; no network, no program start, the project read-only, writes only to cache and
//!   runtime) and then answers one JSON line per request on its input. A query runs on the
//!   host's own read-only copy of the project. A writing command (`spec.journal`) is **not run**:
//!   the host answers with a [`Reply::Proposal`], so a write can never happen inside the
//!   confinement. A `human_only` or unknown command is refused ([`TOOL_DENIED`]).
//! - **The client** ([`HostToolHost`]) is the [`ToolHost`] the decision loop uses. A query goes to
//!   the host. A writing command waits for the person's approval (`approved`); only then does the
//!   engine apply it, on the engine's own session, through the [`Apply`] port. No writing
//!   command is applied without `approved`.
//!
//! Loading the project into the host's session needs the engine's file services, which belong to
//! the CLI (`cfa4-cli`, CFA4-editor); this crate takes a ready [`Session`] and the byte streams,
//! so the CLI's `agent-host` subcommand is a few lines around [`confine`] and [`serve`].
//!
//! Every line is hostile input: bounded ([`MAX_LINE_BYTES`]), parsed with unknown fields refused,
//! and a bad line is an error reply, never a panic or a lost host.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use cfa4_ai_jobs::{ToolHost, ToolResult};
use cfa4_engine::Session;
use cfa4_engine::ai_tools::{TOOL_DENIED, is_human_only, run};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The longest request or reply line (hostile input bound).
pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

/// One tool call sent to the host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// The request number; the reply carries it back.
    pub id: u64,
    /// The engine command id.
    pub tool: String,
    /// The model's input for it.
    pub input: Value,
}

/// What the host answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "camelCase")]
pub enum Reply {
    /// A query ran (or the call was refused): the result.
    #[serde(rename_all = "camelCase")]
    Result { id: u64, result: ToolResult },
    /// The command writes; the host did not run it. The engine applies it after the approval.
    #[serde(rename_all = "camelCase")]
    Proposal { id: u64, tool: String, input: Value },
}

/// Handles one request on the host's session: a query runs, a writing command becomes a proposal.
pub fn handle(session: &mut Session, request: &Request) -> Reply {
    let id = request.id;
    if is_human_only(&request.tool) {
        return Reply::Result { id, result: run(session, &request.tool, &request.input, false) };
    }
    match cfa4_engine::commands::find(&request.tool) {
        Some(spec) if spec.journal => Reply::Proposal { id, tool: request.tool.clone(), input: request.input.clone() },
        _ => Reply::Result { id, result: run(session, &request.tool, &request.input, false) },
    }
}

/// Reads one line of at most [`MAX_LINE_BYTES`]; `None` at the end of the input.
fn read_line(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let (done, used) = {
            let buf = input.fill_buf()?;
            if buf.is_empty() {
                return Ok(if line.is_empty() { None } else { Some(line) });
            }
            match buf.iter().position(|b| *b == b'\n') {
                Some(i) => {
                    line.extend_from_slice(&buf[..i]);
                    (true, i + 1)
                }
                None => {
                    line.extend_from_slice(buf);
                    (false, buf.len())
                }
            }
        };
        input.consume(used);
        if line.len() > MAX_LINE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
        }
        if done {
            return Ok(Some(line));
        }
    }
}

/// Confines this process with the `AgentHost` profile of `session` (strict: without every
/// protection it needs, the host does not start). Call once, early, before any untrusted input.
pub fn confine(session: &Session) -> Result<cfa4_sandbox::Enforcement, cfa4_sandbox::SandboxError> {
    cfa4_sandbox::apply(&cfa4_engine::ai_tools::profile(session), cfa4_sandbox::Mode::Strict)
}

/// Serves requests until the input ends: one JSON line in, one JSON line out. A line that is too
/// long ends the host with an error; a line that is not a request gets a refused result (id 0).
pub fn serve(session: &mut Session, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    while let Some(line) = read_line(&mut input)? {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let reply = match serde_json::from_slice::<Request>(&line) {
            Ok(request) => handle(session, &request),
            Err(e) => Reply::Result { id: 0, result: ToolResult { ok: false, output: Value::Null, error: Some(format!("{TOOL_DENIED}: bad request: {e}")) } },
        };
        let mut text = serde_json::to_vec(&reply).map_err(io::Error::other)?;
        text.push(b'\n');
        output.write_all(&text)?;
        output.flush()?;
    }
    Ok(())
}

/// The transport to a host: one request out, its reply back. Blocking.
pub trait HostLink: Send {
    /// Sends `request` and waits for the reply.
    fn exchange(&mut self, request: &Request) -> io::Result<Reply>;
}

/// A link over a child process's pipes (`stdin` out, `stdout` in).
pub struct PipeLink<W: Write + Send, R: BufRead + Send> {
    to_host: W,
    from_host: R,
}

impl<W: Write + Send, R: BufRead + Send> PipeLink<W, R> {
    /// A link over the two ends.
    pub fn new(to_host: W, from_host: R) -> Self {
        Self { to_host, from_host }
    }
}

impl<W: Write + Send, R: BufRead + Send> HostLink for PipeLink<W, R> {
    fn exchange(&mut self, request: &Request) -> io::Result<Reply> {
        let mut text = serde_json::to_vec(request).map_err(io::Error::other)?;
        text.push(b'\n');
        self.to_host.write_all(&text)?;
        self.to_host.flush()?;
        let line = read_line(&mut self.from_host)?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "the host closed"))?;
        serde_json::from_slice(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

/// Applies an approved writing command on the engine's own session.
pub trait Apply: Send + Sync {
    /// Runs `tool` with `input`; the caller has the person's approval.
    fn apply(&self, tool: &str, input: &Value) -> ToolResult;
}

/// The [`Apply`] over the engine's session ([`run`] with `approved = true`).
pub struct SessionApply(pub Arc<Mutex<Session>>);

impl Apply for SessionApply {
    fn apply(&self, tool: &str, input: &Value) -> ToolResult {
        let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        run(&mut s, tool, input, true)
    }
}

fn failed(text: impl std::fmt::Display) -> ToolResult {
    ToolResult { ok: false, output: Value::Null, error: Some(text.to_string()) }
}

/// The [`ToolHost`] of the decision loop over a [`HostLink`] and an [`Apply`].
pub struct HostToolHost {
    link: Arc<Mutex<Box<dyn HostLink>>>,
    apply: Arc<dyn Apply>,
    next: Mutex<u64>,
}

impl HostToolHost {
    /// A client over `link`; approved writes go to `apply`.
    pub fn new(link: Box<dyn HostLink>, apply: Arc<dyn Apply>) -> Self {
        Self { link: Arc::new(Mutex::new(link)), apply, next: Mutex::new(1) }
    }

    fn next_id(&self) -> u64 {
        let mut n = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        let id = *n;
        *n = n.saturating_add(1);
        id
    }
}

#[async_trait]
impl ToolHost for HostToolHost {
    /// A command is a writing command when its spec records it in the journal.
    fn needs_approval(&self, tool: &str) -> bool {
        cfa4_engine::commands::find(tool).is_some_and(|spec| spec.journal)
    }

    async fn call(&self, tool: &str, input: &Value, approved: bool) -> ToolResult {
        if is_human_only(tool) {
            return failed(format!("{TOOL_DENIED}: `{tool}` is a human_only command; an agent cannot call it"));
        }
        if self.needs_approval(tool) {
            // A write is never run in the host: with the approval the engine applies it itself.
            return if approved { self.apply.apply(tool, input) } else { failed(format!("{TOOL_DENIED}: `{tool}` is a writing command and needs approval")) };
        }
        let request = Request { id: self.next_id(), tool: tool.to_owned(), input: input.clone() };
        let link = Arc::clone(&self.link);
        let sent = request.clone();
        let reply = tokio::task::spawn_blocking(move || link.lock().unwrap_or_else(PoisonError::into_inner).exchange(&sent)).await;
        match reply {
            Ok(Ok(Reply::Result { id, result })) if id == request.id => result,
            Ok(Ok(Reply::Proposal { .. })) => failed(format!("{TOOL_DENIED}: the host proposed a write for the query `{tool}`")),
            Ok(Ok(_)) => failed("the host answered a different request"),
            Ok(Err(e)) => failed(format!("the host failed: {e}")),
            Err(e) => failed(format!("the host call was cancelled: {e}")),
        }
    }
}

#[cfg(test)]
mod tests;

//! The messages between the engine and the host: JSON lines.

use std::io::{ErrorKind, Read, Write};

use cfa4_ai_runtime_api::{ChatMessage, FinishReason, RuntimeError};
use cfa4_provider::{Address, Capabilities, DataOrigin, Declaration, Delivery, EndpointClass, LocalAddress, ProjectId};
use serde::{Deserialize, Serialize};

/// The socket's file name inside the private directory.
pub const SOCKET_NAME: &str = "provider.sock";
/// Longest request line.
pub(crate) const MAX_REQUEST: usize = 9 << 20;
/// Longest event line (a complete non-streamed answer, escaped).
pub(crate) const MAX_EVENT: usize = 64 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub endpoint: String,
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub seed: Option<u64>,
    #[serde(default)]
    pub stop: Vec<String>,
    pub stream: bool,
    pub timeout_ms: Option<u64>,
    /// The project the data belongs to; needed for anything that is not a local server.
    #[serde(default)]
    pub project: Option<ProjectId>,
    /// Where every part of the messages comes from, as the sending side read it.
    #[serde(default)]
    pub origins: Vec<DataOrigin>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Endpoints,
    Health {
        endpoint: String,
    },
    Models {
        endpoint: String,
    },
    /// Asks the known ports once; adds nothing.
    Discover,
    Chat(ChatRequest),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointInfo {
    pub id: String,
    pub display_name: String,
    pub address: Address,
    pub declaration: Declaration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Reachable,
    /// The server asks for a key; keys are not supported yet.
    NeedsKey,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub class: EndpointClass,
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredServer {
    pub address: LocalAddress,
    /// What usually listens on this port; a hint only.
    pub usual_name: String,
    pub health: Health,
    pub models: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Endpoints {
        endpoints: Vec<EndpointInfo>,
    },
    Health {
        health: Health,
    },
    Models {
        models: Vec<ModelInfo>,
    },
    Discovered {
        servers: Vec<DiscoveredServer>,
    },
    Delta {
        text: String,
    },
    Done {
        finish: FinishReason,
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        elapsed_ms: u64,
    },
    Error {
        error: RuntimeError,
        /// For a chat: whether the request may have run.
        #[serde(default)]
        delivery: Option<Delivery>,
    },
}

pub(crate) fn write_line<W: Write, T: Serialize>(w: &mut W, value: &T) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    w.write_all(&bytes)?;
    w.flush()
}

/// Reads bounded lines from a stream that may have a read timeout.
pub(crate) struct Lines<R> {
    reader: R,
    buffer: Vec<u8>,
    searched: usize,
    max: usize,
}

impl<R: Read> Lines<R> {
    pub(crate) fn new(reader: R, max: usize) -> Self {
        Self { reader, buffer: Vec::new(), searched: 0, max }
    }

    /// The next line without its ending. `keep_waiting` is asked at every read timeout.
    pub(crate) fn next(&mut self, keep_waiting: &mut dyn FnMut() -> bool) -> std::io::Result<Vec<u8>> {
        let mut chunk = [0u8; 8192];
        loop {
            if let Some(pos) = self.buffer.iter().skip(self.searched).position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.buffer.drain(..=self.searched + pos).collect();
                line.pop();
                self.searched = 0;
                return Ok(line);
            }
            self.searched = self.buffer.len();
            if self.buffer.len() > self.max {
                return Err(std::io::Error::new(ErrorKind::InvalidData, "line too long"));
            }
            match self.reader.read(&mut chunk) {
                Ok(0) => return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "connection closed")),
                Ok(n) => self.buffer.extend_from_slice(chunk.get(..n).unwrap_or(&[])),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                    if !keep_waiting() {
                        return Err(std::io::Error::new(ErrorKind::Interrupted, "stopped"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

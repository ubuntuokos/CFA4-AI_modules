//! The adapter side: implement [`Adapter`] and call [`serve`] from `main`.

use std::io::{Read, Write};

use crate::protocol::{AdapterMsg, ClipInfo, DEFAULT_MAX_MESSAGE, FrameMsg, HostMsg, ProtocolError, VERSION};

/// A failure the adapter reports to CFA4 as an `Error` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterFault {
    pub code: u16,
    pub message: String,
    /// The adapter cannot go on: `serve` sends the error and returns.
    pub fatal: bool,
}

impl AdapterFault {
    pub fn new(code: u16, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), fatal: false }
    }
    pub fn fatal(code: u16, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), fatal: true }
    }
}

/// What a camera RAW decoder behind the protocol does.
pub trait Adapter {
    fn name(&self) -> String;
    fn version(&self) -> String;
    fn open(&mut self, path: &str, settings: &[(String, String)]) -> Result<ClipInfo, AdapterFault>;
    fn frame(&mut self, index: u64, proxy: bool) -> Result<FrameMsg, AdapterFault>;
}

/// Why `serve` stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Served {
    /// The host sent `Close` or closed the pipe.
    Closed,
    /// The adapter reported a fatal error.
    Fatal,
}

/// Runs the adapter's loop: handshake, then `Open` / `GetFrame` until `Close`.
pub fn serve(input: &mut impl Read, output: &mut impl Write, adapter: &mut impl Adapter) -> Result<Served, ProtocolError> {
    let fatal = |output: &mut dyn Write, code: u16, message: &str| -> Result<Served, ProtocolError> {
        AdapterMsg::Error { code, message: message.into(), fatal: true }.write(&mut *output)?;
        Ok(Served::Fatal)
    };
    match HostMsg::read(input, DEFAULT_MAX_MESSAGE) {
        Ok(HostMsg::Hello { version, .. }) if version == VERSION => {
            AdapterMsg::HelloAck { version: VERSION, name: adapter.name(), adapter_version: adapter.version() }.write(output)?;
        }
        Ok(HostMsg::Hello { version, .. }) => return fatal(output, 1, &format!("protocol version {version} is not supported (this adapter speaks {VERSION})")),
        Ok(_) => return fatal(output, 2, "the first message must be Hello"),
        Err(ProtocolError::Truncated) => return Ok(Served::Closed),
        Err(e) => return fatal(output, 2, &e.to_string()),
    }
    let mut opened = false;
    loop {
        let msg = match HostMsg::read(input, DEFAULT_MAX_MESSAGE) {
            Ok(m) => m,
            Err(ProtocolError::Truncated) => return Ok(Served::Closed),
            Err(e) => return fatal(output, 2, &e.to_string()),
        };
        let reply = match msg {
            HostMsg::Close => return Ok(Served::Closed),
            HostMsg::Hello { .. } => return fatal(output, 2, "Hello twice"),
            HostMsg::Open { path, settings } => match adapter.open(&path, &settings) {
                Ok(info) => {
                    opened = true;
                    AdapterMsg::Opened(info)
                }
                Err(f) => AdapterMsg::Error { code: f.code, message: f.message, fatal: f.fatal },
            },
            HostMsg::GetFrame { .. } if !opened => AdapterMsg::Error { code: 3, message: "no clip is open".into(), fatal: false },
            HostMsg::GetFrame { index, proxy } => match adapter.frame(index, proxy) {
                Ok(f) => AdapterMsg::Frame(f),
                Err(f) => AdapterMsg::Error { code: f.code, message: f.message, fatal: f.fatal },
            },
        };
        let is_fatal = matches!(reply, AdapterMsg::Error { fatal: true, .. });
        reply.write(output)?;
        if is_fatal {
            return Ok(Served::Fatal);
        }
    }
}

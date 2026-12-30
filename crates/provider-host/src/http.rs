//! A minimal, bounded HTTP/1.1 response reader: the head, then the body as text lines
//! (server-sent events) with `Content-Length`, chunked or close-delimited framing. Every size is
//! bounded. Copied from `cfa4-llm-worker` (`src/http.rs`, the response half): depending on that
//! crate would pull the whole model worker into every user of the provider host.

use std::io::{ErrorKind, Read};

/// Largest response head accepted.
pub const MAX_HEAD: usize = 16 * 1024;
/// Largest single line (one SSE event) accepted.
pub const MAX_LINE: usize = 1 << 20;
/// Largest response body kept for an error status.
pub const MAX_ERROR_BODY: usize = 64 * 1024;

/// What the HTTP layer can fail with.
#[derive(Debug)]
pub enum HttpError {
    /// The connection failed or closed early.
    Io(std::io::Error),
    /// The peer sent something that is not valid HTTP/1.1 or exceeds a bound.
    Bad(&'static str),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Bad(m) => write!(f, "{m}"),
        }
    }
}

impl From<std::io::Error> for HttpError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    Length(u64),
    Chunked,
    UntilClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkState {
    Size,
    Data(u64),
    DataEnd,
    Trailer,
    Done,
}

/// The next piece of a response body.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// A complete line (without the line ending).
    Line(String),
    /// No data for the socket's read timeout: the caller may check for cancellation.
    Tick,
    /// The body ended.
    End,
}

/// A response: status and a line-by-line body reader.
pub struct Response<R: Read> {
    pub status: u16,
    reader: R,
    framing: Framing,
    chunk: ChunkState,
    raw: Vec<u8>,
    body: Vec<u8>,
    eof: bool,
}

/// Reads the response head. The reader's read timeout turns into `Err(Io(TimedOut|WouldBlock))`
/// here, which the caller treats as "not yet" via [`read_head`]'s retry flag.
///
/// # Errors
/// Transport failure, a malformed head, or a head over [`MAX_HEAD`].
pub fn read_head<R: Read>(mut reader: R, keep_waiting: &mut dyn FnMut() -> bool) -> Result<Response<R>, HttpError> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let end = loop {
        if let Some(pos) = find(&raw, b"\r\n\r\n") {
            break pos;
        }
        if raw.len() > MAX_HEAD {
            return Err(HttpError::Bad("response head too long"));
        }
        match reader.read(&mut buf) {
            Ok(0) => return Err(HttpError::Bad("connection closed before the response head")),
            Ok(n) => raw.extend_from_slice(buf.get(..n).unwrap_or(&[])),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                if !keep_waiting() {
                    return Err(HttpError::Io(std::io::Error::new(ErrorKind::Interrupted, "stopped while waiting")));
                }
            }
            Err(e) => return Err(HttpError::Io(e)),
        }
    };
    let head = String::from_utf8_lossy(raw.get(..end).unwrap_or(&[])).into_owned();
    let rest = raw.get(end + 4..).unwrap_or(&[]).to_vec();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or(HttpError::Bad("empty response"))?;
    let mut parts = status_line.split(' ');
    if !parts.next().is_some_and(|v| v.starts_with("HTTP/1.")) {
        return Err(HttpError::Bad("not an HTTP/1.x response"));
    }
    let status: u16 = parts.next().and_then(|s| s.parse().ok()).ok_or(HttpError::Bad("bad status code"))?;
    let mut framing = Framing::UntilClose;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
            framing = Framing::Chunked;
        } else if k == "content-length" && framing != Framing::Chunked {
            framing = Framing::Length(v.parse().map_err(|_| HttpError::Bad("bad content-length"))?);
        }
    }
    let mut resp = Response { status, reader, framing, chunk: ChunkState::Size, raw: rest, body: Vec::new(), eof: false };
    if framing == Framing::Length(0) {
        resp.chunk = ChunkState::Done;
    }
    resp.decode()?;
    Ok(resp)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

impl<R: Read> Response<R> {
    /// Moves bytes from the raw buffer into the decoded body according to the framing.
    fn decode(&mut self) -> Result<(), HttpError> {
        match self.framing {
            Framing::UntilClose => {
                self.body.append(&mut self.raw);
            }
            Framing::Length(left) => {
                let take = usize::try_from(left).unwrap_or(usize::MAX).min(self.raw.len());
                self.body.extend(self.raw.drain(..take));
                let remaining = left - u64::try_from(take).unwrap_or(0);
                self.framing = Framing::Length(remaining);
                if remaining == 0 {
                    self.chunk = ChunkState::Done;
                }
            }
            Framing::Chunked => loop {
                match self.chunk {
                    ChunkState::Size => {
                        let Some(pos) = find(&self.raw, b"\r\n") else {
                            if self.raw.len() > 1024 {
                                return Err(HttpError::Bad("chunk size line too long"));
                            }
                            return Ok(());
                        };
                        let line = String::from_utf8_lossy(self.raw.get(..pos).unwrap_or(&[])).into_owned();
                        let hex = line.split(';').next().unwrap_or("").trim();
                        let size = u64::from_str_radix(hex, 16).map_err(|_| HttpError::Bad("bad chunk size"))?;
                        self.raw.drain(..pos + 2);
                        self.chunk = if size == 0 { ChunkState::Trailer } else { ChunkState::Data(size) };
                    }
                    ChunkState::Data(left) => {
                        if self.raw.is_empty() {
                            return Ok(());
                        }
                        let take = usize::try_from(left).unwrap_or(usize::MAX).min(self.raw.len());
                        self.body.extend(self.raw.drain(..take));
                        let remaining = left - u64::try_from(take).unwrap_or(0);
                        self.chunk = if remaining == 0 { ChunkState::DataEnd } else { ChunkState::Data(remaining) };
                    }
                    ChunkState::DataEnd => {
                        if self.raw.len() < 2 {
                            return Ok(());
                        }
                        if self.raw.get(..2) != Some(b"\r\n") {
                            return Err(HttpError::Bad("chunk not terminated"));
                        }
                        self.raw.drain(..2);
                        self.chunk = ChunkState::Size;
                    }
                    ChunkState::Trailer => {
                        // Trailers end with an empty line; none are used.
                        let Some(pos) = find(&self.raw, b"\r\n") else { return Ok(()) };
                        let empty = pos == 0;
                        self.raw.drain(..pos + 2);
                        if empty {
                            self.chunk = ChunkState::Done;
                        }
                    }
                    ChunkState::Done => {
                        self.raw.clear();
                        return Ok(());
                    }
                }
            },
        }
        Ok(())
    }

    fn body_done(&self) -> bool {
        match self.framing {
            Framing::UntilClose => self.eof,
            Framing::Length(0) | Framing::Chunked if self.chunk == ChunkState::Done => true,
            _ => false,
        }
    }

    /// The next body line, a [`Next::Tick`] after the read timeout, or [`Next::End`].
    ///
    /// # Errors
    /// Transport failure, a malformed body, or a line over [`MAX_LINE`].
    pub fn next_line(&mut self) -> Result<Next, HttpError> {
        loop {
            if let Some(pos) = self.body.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.body.drain(..=pos).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Next::Line(String::from_utf8_lossy(&line).into_owned()));
            }
            if self.body.len() > MAX_LINE {
                return Err(HttpError::Bad("response line too long"));
            }
            if self.body_done() || self.eof {
                if self.body.is_empty() {
                    return Ok(Next::End);
                }
                let line = String::from_utf8_lossy(&std::mem::take(&mut self.body)).into_owned();
                return Ok(Next::Line(line));
            }
            let mut buf = [0u8; 8192];
            match self.reader.read(&mut buf) {
                Ok(0) => {
                    self.eof = true;
                    if matches!(self.framing, Framing::Chunked | Framing::Length(_)) && self.chunk != ChunkState::Done {
                        return Err(HttpError::Bad("connection closed in the middle of the body"));
                    }
                }
                Ok(n) => {
                    self.raw.extend_from_slice(buf.get(..n).unwrap_or(&[]));
                    self.decode()?;
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => return Ok(Next::Tick),
                Err(e) => return Err(HttpError::Io(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &[u8]) -> Result<(u16, Vec<String>), HttpError> {
        let mut r = read_head(raw, &mut || true)?;
        let mut lines = Vec::new();
        while let Next::Line(l) = r.next_line()? {
            lines.push(l);
        }
        Ok((r.status, lines))
    }

    #[test]
    fn the_three_framings_give_the_same_lines() {
        for raw in [
            &b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na\nb\nignored"[..],
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\na\n\r\n2\r\nb\n\r\n0\r\n\r\n",
            b"HTTP/1.1 200 OK\r\n\r\na\nb\n",
        ] {
            assert_eq!(read(raw).unwrap(), (200, vec!["a".to_owned(), "b".to_owned()]));
        }
    }

    #[test]
    fn a_broken_or_oversized_answer_is_refused() {
        assert!(read(b"SMTP ready\r\n\r\n").is_err());
        assert!(read(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc").is_err());
        assert!(read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_err());
        let mut long = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
        long.resize(MAX_HEAD + 8192, b'x');
        assert!(read(&long).is_err());
    }
}

//! A minimal, bounded HTTP/1.1 GET to the supervised loopback service. No TLS, no redirects,
//! no proxy, no DNS: the origin is always `http://127.0.0.1:PORT` from the supervisor.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use std::time::Instant;

use cfa4_ai_runtime_api::RuntimeError;
use tokio_util::sync::CancellationToken;

const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_HEAD_BYTES: usize = 64 * 1024;

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

fn io_err(what: &str, e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::Internal(format!("{what}: {e}"))
}

pub(crate) fn get(origin: &str, path: &str, bearer: Option<&str>, timeout: Duration) -> Result<Response, RuntimeError> {
    let host = origin.strip_prefix("http://").ok_or_else(|| RuntimeError::SecurityRejected("origin is not plain http".into()))?;
    let addr: SocketAddr = host.parse().map_err(|e| io_err("origin", e))?;
    if !addr.ip().is_loopback() {
        return Err(RuntimeError::SecurityRejected("origin is not a loopback address".into()));
    }
    if !path.starts_with('/') || path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err(RuntimeError::InvalidRequest("bad request path".into()));
    }
    let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| io_err("connect", e))?;
    s.set_read_timeout(Some(timeout)).map_err(|e| io_err("timeout", e))?;
    s.set_write_timeout(Some(timeout)).map_err(|e| io_err("timeout", e))?;
    let auth = bearer.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    write!(s, "GET {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}Accept: application/json\r\nConnection: close\r\n\r\n").map_err(|e| io_err("write", e))?;
    let mut raw = Vec::new();
    let mut limited = (&mut s).take((MAX_BODY_BYTES + MAX_HEAD_BYTES) as u64 + 1);
    limited.read_to_end(&mut raw).map_err(|e| io_err("read", e))?;
    parse(&raw)
}

pub(crate) fn parse(raw: &[u8]) -> Result<Response, RuntimeError> {
    if raw.len() > MAX_BODY_BYTES + MAX_HEAD_BYTES {
        return Err(RuntimeError::ResourceRejected("response too large".into()));
    }
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| RuntimeError::Internal("incomplete response head".into()))?;
    let head = std::str::from_utf8(raw.get(..split).unwrap_or_default()).map_err(|_| RuntimeError::Internal("response head is not UTF-8".into()))?;
    let body = raw.get(split + 4..).unwrap_or_default();
    let mut lines = head.split("\r\n");
    let status: u16 =
        lines.next().and_then(|l| l.split(' ').nth(1)).and_then(|c| c.parse().ok()).ok_or_else(|| RuntimeError::Internal("bad status line".into()))?;
    let chunked = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked { dechunk(body)? } else { body.to_vec() };
    if body.len() > MAX_BODY_BYTES {
        return Err(RuntimeError::ResourceRejected("response body too large".into()));
    }
    Ok(Response { status, body })
}

fn dechunk(mut data: &[u8]) -> Result<Vec<u8>, RuntimeError> {
    let bad = || RuntimeError::Internal("malformed chunked body".into());
    let mut out = Vec::new();
    loop {
        let eol = data.windows(2).position(|w| w == b"\r\n").ok_or_else(bad)?;
        let size_text = std::str::from_utf8(data.get(..eol).ok_or_else(bad)?).map_err(|_| bad())?;
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| bad())?;
        data = data.get(eol + 2..).ok_or_else(bad)?;
        if size == 0 {
            return Ok(out);
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err(RuntimeError::ResourceRejected("response body too large".into()));
        }
        out.extend_from_slice(data.get(..size).ok_or_else(bad)?);
        data = data.get(size..).ok_or_else(bad)?;
        data = data.strip_prefix(b"\r\n").ok_or_else(bad)?;
    }
}

/// Incremental `Transfer-Encoding: chunked` decoder (bounded size lines).
#[derive(Default)]
pub(crate) struct ChunkDecoder {
    buf: Vec<u8>,
    state: ChunkState,
    pub done: bool,
}

#[derive(Default, Clone, Copy)]
enum ChunkState {
    #[default]
    Size,
    Data(usize),
    Crlf,
}

impl ChunkDecoder {
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Result<(), RuntimeError> {
        let bad = || RuntimeError::Internal("malformed chunked body".into());
        self.buf.extend_from_slice(bytes);
        loop {
            if self.done {
                return Ok(());
            }
            match self.state {
                ChunkState::Size => {
                    let Some(eol) = self.buf.windows(2).position(|w| w == b"\r\n") else {
                        return if self.buf.len() > 64 { Err(bad()) } else { Ok(()) };
                    };
                    let line = std::str::from_utf8(self.buf.get(..eol).ok_or_else(bad)?).map_err(|_| bad())?;
                    let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
                    self.buf.drain(..eol + 2);
                    if size == 0 {
                        self.done = true;
                    } else {
                        self.state = ChunkState::Data(size);
                    }
                }
                ChunkState::Data(n) => {
                    let take = n.min(self.buf.len());
                    out.extend_from_slice(self.buf.get(..take).ok_or_else(bad)?);
                    self.buf.drain(..take);
                    if take == n {
                        self.state = ChunkState::Crlf;
                    } else {
                        self.state = ChunkState::Data(n - take);
                        return Ok(());
                    }
                }
                ChunkState::Crlf => {
                    if self.buf.len() < 2 {
                        return Ok(());
                    }
                    if self.buf.get(..2) != Some(b"\r\n".as_slice()) {
                        return Err(bad());
                    }
                    self.buf.drain(..2);
                    self.state = ChunkState::Size;
                }
            }
        }
    }
}

/// A bounded POST of a JSON body to the loopback service. The body of the reply is handed to
/// `on_body` as it arrives (so a streamed reply is seen early); cancellation and the overall
/// deadline are checked every 100 ms, and the socket is dropped on either. Returns the status.
pub(crate) fn post_json(
    origin: &str,
    path: &str,
    bearer: &str,
    body: &[u8],
    overall: Duration,
    cancel: &CancellationToken,
    mut on_body: impl FnMut(&[u8]) -> Result<(), RuntimeError>,
) -> Result<u16, RuntimeError> {
    let host = origin.strip_prefix("http://").ok_or_else(|| RuntimeError::SecurityRejected("origin is not plain http".into()))?;
    let addr: SocketAddr = host.parse().map_err(|e| io_err("origin", e))?;
    if !addr.ip().is_loopback() {
        return Err(RuntimeError::SecurityRejected("origin is not a loopback address".into()));
    }
    if !path.starts_with('/') || path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err(RuntimeError::InvalidRequest("bad request path".into()));
    }
    let until = Instant::now() + overall;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| io_err("connect", e))?;
    s.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| io_err("timeout", e))?;
    s.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| io_err("timeout", e))?;
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .map_err(|e| io_err("write", e))?;
    s.write_all(body).map_err(|e| io_err("write", e))?;

    let mut head = Vec::new();
    let mut status = None;
    let mut decoder: Option<ChunkDecoder> = None;
    let mut total = 0usize;
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        if Instant::now() >= until {
            return Err(RuntimeError::Timeout);
        }
        let n = match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => continue,
            // A cancelled job whose service was stopped under it sees the socket die: that is the cancellation, not a fault.
            Err(_) if cancel.is_cancelled() => return Err(RuntimeError::Cancelled),
            Err(e) => return Err(io_err("read", e)),
        };
        let mut chunk = buf.get(..n).unwrap_or_default().to_vec();
        if status.is_none() {
            head.extend_from_slice(&chunk);
            if head.len() > MAX_HEAD_BYTES {
                return Err(RuntimeError::ResourceRejected("response head too large".into()));
            }
            let Some(split) = head.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let text = std::str::from_utf8(head.get(..split).unwrap_or_default()).map_err(|_| RuntimeError::Internal("response head is not UTF-8".into()))?;
            let mut lines = text.split("\r\n");
            status = Some(
                lines
                    .next()
                    .and_then(|l| l.split(' ').nth(1))
                    .and_then(|c| c.parse::<u16>().ok())
                    .ok_or_else(|| RuntimeError::Internal("bad status line".into()))?,
            );
            if lines.any(|l| {
                let l = l.to_ascii_lowercase();
                l.starts_with("transfer-encoding:") && l.contains("chunked")
            }) {
                decoder = Some(ChunkDecoder::default());
            }
            chunk = head.get(split + 4..).unwrap_or_default().to_vec();
            head.clear();
        }
        let payload = match decoder.as_mut() {
            Some(d) => {
                let mut out = Vec::new();
                d.feed(&chunk, &mut out)?;
                out
            }
            None => chunk,
        };
        total = total.saturating_add(payload.len());
        if total > MAX_BODY_BYTES {
            return Err(RuntimeError::ResourceRejected("response body too large".into()));
        }
        if !payload.is_empty() {
            on_body(&payload)?;
        }
        if decoder.as_ref().is_some_and(|d| d.done) {
            break;
        }
    }
    if status.is_none() && cancel.is_cancelled() {
        // The cancel token fires before the service is stopped; the closed connection is its effect.
        return Err(RuntimeError::Cancelled);
    }
    status.ok_or_else(|| RuntimeError::Internal("connection closed before a response".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression (AC-18): the cancel token fires, then the service dies under the open request.
    /// The closed connection is the cancellation, not an `Internal` fault.
    #[test]
    fn a_connection_closed_after_cancel_is_a_cancellation() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", l.local_addr().unwrap());
        let cancel = CancellationToken::new();
        let c2 = cancel.clone();
        let srv = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            std::thread::sleep(Duration::from_millis(30));
            c2.cancel();
            drop(s); // the service is killed right after the token fires
        });
        let r = post_json(&origin, "/v1/x", "t", b"{}", Duration::from_secs(5), &cancel, |_| Ok(()));
        srv.join().unwrap();
        assert!(matches!(r, Err(RuntimeError::Cancelled)), "{r:?}");
    }

    #[test]
    fn parses_plain_and_chunked_bodies() {
        let r = parse(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, b"ok".as_slice()));
        let r = parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n").unwrap();
        assert_eq!(r.body, b"abcde");
        assert_eq!(parse(b"HTTP/1.1 401 Unauthorized\r\n\r\n").unwrap().status, 401);
    }

    #[test]
    fn incremental_decoder_handles_split_input_and_bad_input() {
        let wire = b"3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n";
        for cut in 1..wire.len() {
            let (mut d, mut out) = (ChunkDecoder::default(), Vec::new());
            d.feed(&wire[..cut], &mut out).unwrap();
            d.feed(&wire[cut..], &mut out).unwrap();
            assert_eq!(out, b"abcde", "cut at {cut}");
            assert!(d.done);
        }
        assert!(ChunkDecoder::default().feed(b"zz\r\n", &mut Vec::new()).is_err());
        assert!(ChunkDecoder::default().feed(&[b'1'; 100], &mut Vec::new()).is_err());
        let mut d = ChunkDecoder::default();
        assert!(d.feed(b"1\r\nxYY", &mut Vec::new()).is_err());
    }

    #[test]
    fn rejects_malformed_responses() {
        assert!(parse(b"garbage").is_err());
        assert!(parse(b"HTTP/1.1 xyz\r\n\r\n").is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab").is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n").is_err());
    }

    #[test]
    fn refuses_non_loopback_and_bad_paths() {
        let t = Duration::from_millis(100);
        assert!(matches!(get("http://10.0.0.1:80", "/", None, t), Err(RuntimeError::SecurityRejected(_))));
        assert!(matches!(get("https://127.0.0.1:80", "/", None, t), Err(RuntimeError::SecurityRejected(_))));
        assert!(matches!(get("http://127.0.0.1:1", "/a b", None, t), Err(RuntimeError::InvalidRequest(_))));
        assert!(matches!(get("http://127.0.0.1:1", "/a\r\nX: y", None, t), Err(RuntimeError::InvalidRequest(_))));
    }

    fn xorshift(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// F7: hostile bytes never panic the parsers, and the decoder's buffer stays bounded.
    #[test]
    fn parsers_survive_random_and_mutated_input() {
        let mut st = 0x1234_5678_9ABC_DEF1u64;
        for _ in 0..20_000 {
            let n = (xorshift(&mut st) % 200) as usize;
            let bytes: Vec<u8> = (0..n).map(|_| xorshift(&mut st).to_le_bytes()[0]).collect();
            let _ = parse(&bytes);
            let mut d = ChunkDecoder::default();
            let mut out = Vec::new();
            let cut = if bytes.is_empty() { 0 } else { (xorshift(&mut st) as usize) % bytes.len() };
            let _ = d.feed(&bytes[..cut], &mut out);
            let _ = d.feed(&bytes[cut..], &mut out);
        }
        let valid = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n";
        for _ in 0..20_000 {
            let mut m = valid.to_vec();
            let i = (xorshift(&mut st) as usize) % m.len();
            m[i] = xorshift(&mut st).to_le_bytes()[0];
            let _ = parse(&m);
        }
        // a flood of size lines without CRLF is refused, not buffered forever
        let mut d = ChunkDecoder::default();
        assert!(d.feed(&[b'7'; 10_000], &mut Vec::new()).is_err());
    }
}

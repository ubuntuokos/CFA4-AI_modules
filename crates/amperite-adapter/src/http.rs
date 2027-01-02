//! Minimal HTTP/1.1 client for the loopback service: one request per connection, bounded
//! response, deadline and cancel flag checked between reads.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::AmperiteError;

/// Largest accepted response (headers and body).
pub(crate) const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(50);

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub(crate) fn request(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&[u8]>,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Response, AmperiteError> {
    let (mut stream, deadline) = send(port, method, path, bearer, body, timeout)?;
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(response) = parse(&data, false)? {
            return Ok(response);
        }
        let n = read(&mut stream, &mut chunk, deadline, cancelled)?;
        if n == 0 {
            return parse(&data, true)?.ok_or_else(|| AmperiteError::Protocol("truncated response".into()));
        }
        if data.len().saturating_add(n) > MAX_RESPONSE_BYTES {
            return Err(AmperiteError::Protocol("response too large".into()));
        }
        data.extend_from_slice(chunk.get(..n).unwrap_or_default());
    }
}

/// A `POST` whose `200` body runs until the service closes the connection (server-sent events).
/// `on_line` gets each line; returning `false` stops reading, which closes the connection and so
/// cancels the generation. The whole body is bounded by [`MAX_RESPONSE_BYTES`].
pub(crate) fn lines(
    port: u16,
    path: &str,
    bearer: &str,
    body: &[u8],
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
    on_line: &mut dyn FnMut(&str) -> Result<bool, AmperiteError>,
) -> Result<(), AmperiteError> {
    let (mut stream, deadline) = send(port, "POST", path, Some(bearer), Some(body), timeout)?;
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut total = 0usize;
    let mut in_body = false;
    loop {
        if !in_body && let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let status = status_of(data.get(..end).unwrap_or_default())?;
            if status != 200 {
                return Err(AmperiteError::Refused(status));
            }
            data.drain(..end.saturating_add(4));
            in_body = true;
        }
        while in_body && let Some(at) = data.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = data.drain(..=at).collect();
            let line = std::str::from_utf8(&line).map_err(|_| AmperiteError::Protocol("event stream is not UTF-8".into()))?;
            if !on_line(line.trim_end_matches(['\r', '\n']))? {
                return Ok(());
            }
        }
        let n = read(&mut stream, &mut chunk, deadline, cancelled)?;
        if n == 0 {
            return Err(AmperiteError::Protocol("event stream ended early".into()));
        }
        total = total.saturating_add(n);
        if total > MAX_RESPONSE_BYTES {
            return Err(AmperiteError::Protocol("response too large".into()));
        }
        data.extend_from_slice(chunk.get(..n).unwrap_or_default());
    }
}

fn io(e: std::io::Error) -> AmperiteError {
    AmperiteError::Transport(e.to_string())
}

fn send(port: u16, method: &str, path: &str, bearer: Option<&str>, body: Option<&[u8]>, timeout: Duration) -> Result<(TcpStream, Instant), AmperiteError> {
    if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AmperiteError::Protocol("invalid request path".into()));
    }
    let deadline = Instant::now().checked_add(timeout).ok_or_else(|| AmperiteError::Transport("timeout is too large".into()))?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(io)?;
    stream.set_read_timeout(Some(POLL)).map_err(io)?;
    stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(io)?;
    let auth = bearer.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    let body = body.unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).map_err(io)?;
    stream.write_all(body).map_err(io)?;
    Ok((stream, deadline))
}

/// One read, polling the cancel flag and the deadline; `0` means the peer closed.
fn read(stream: &mut TcpStream, chunk: &mut [u8], deadline: Instant, cancelled: &dyn Fn() -> bool) -> Result<usize, AmperiteError> {
    loop {
        if cancelled() {
            return Err(AmperiteError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(AmperiteError::Timeout);
        }
        match stream.read(chunk) {
            Ok(n) => return Ok(n),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(io(e)),
        }
    }
}

fn status_of(head: &[u8]) -> Result<u16, AmperiteError> {
    std::str::from_utf8(head)
        .ok()
        .and_then(|h| h.split("\r\n").next())
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| AmperiteError::Protocol("no status line".into()))
}

/// `None` while the response is incomplete.
fn parse(data: &[u8], closed: bool) -> Result<Option<Response>, AmperiteError> {
    let bad = |m: &str| AmperiteError::Protocol(m.into());
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(data.get(..end).unwrap_or_default()).map_err(|_| bad("response header is not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split(' ').nth(1)).and_then(|s| s.parse::<u16>().ok()).ok_or_else(|| bad("no status line"))?;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse::<usize>().map_err(|_| bad("bad Content-Length"))?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(bad("chunked responses are not expected here"));
        }
    }
    let body = data.get(end.saturating_add(4)..).unwrap_or_default();
    let body = match length {
        Some(n) => match body.get(..n) {
            Some(body) => body,
            None => return Ok(None),
        },
        None if closed => body,
        None => return Ok(None),
    };
    Ok(Some(Response { status, body: body.to_vec() }))
}

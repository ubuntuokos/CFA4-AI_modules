//! A minimal, bounded HTTP/1.1 GET to the supervised loopback service. No TLS, no redirects,
//! no proxy, no DNS: the origin is always `http://127.0.0.1:PORT` from the supervisor.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use cfa4_ai_runtime_api::RuntimeError;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_chunked_bodies() {
        let r = parse(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, b"ok".as_slice()));
        let r = parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n").unwrap();
        assert_eq!(r.body, b"abcde");
        assert_eq!(parse(b"HTTP/1.1 401 Unauthorized\r\n\r\n").unwrap().status, 401);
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
}

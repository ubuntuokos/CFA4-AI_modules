//! Minimal loopback HTTP/1.1 server: one request per connection, hard limits on header and body
//! size, a connection cap and read timeouts. No TLS (loopback), no keep-alive, no chunked input.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use subtle::ConstantTimeEq;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const MAX_CONNECTIONS: usize = 16;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// What a route handler sees.
#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
    /// Whether the bearer token matched.
    pub authorised: bool,
}

pub type Handler = dyn Fn(Request) -> (u16, String) + Send + Sync;

/// Binds `127.0.0.1:port` (0 = any free port). Anything else is refused.
pub fn bind_loopback(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::new(IpAddr::from([127, 0, 0, 1]), port))
}

/// Serves until the listener fails; each connection runs on its own thread, capped.
pub fn serve(listener: &TcpListener, token: &str, handler: &Arc<Handler>) {
    let active = Arc::new(AtomicUsize::new(0));
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let mut s = stream;
            let _ = write_response(&mut s, 503, r#"{"error":{"kind":"busy","message":"too many connections"}}"#);
            continue;
        }
        let (token, handler, active2) = (token.to_owned(), handler.clone(), active.clone());
        let spawned = std::thread::Builder::new().name("ai-service-conn".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle_conn(stream, &token, &handler)));
            drop(r);
            active2.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

fn handle_conn(stream: TcpStream, token: &str, handler: &Arc<Handler>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Ok(mut writer) = stream.try_clone() else { return };
    let (status, body) = match read_request(stream, token) {
        Ok(req) => handler(req),
        Err((code, msg)) => (code, format!(r#"{{"error":{{"kind":"bad_request","message":{}}}}}"#, json_str(msg))),
    };
    let _ = write_response(&mut writer, status, &body);
}

fn json_str(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

/// Reads and checks one request from `input`. Public for the fuzz target (AC-10): it must return
/// `Ok` or `Err` for any bytes, never panic, and never allocate more than the body limit.
pub fn read_request(input: impl Read, token: &str) -> Result<Request, (u16, &'static str)> {
    let mut r = BufReader::new(input.take(MAX_HEADER_BYTES as u64 + MAX_BODY_BYTES as u64));
    let mut head_used = 0usize;
    let mut line = String::new();
    let mut next = |r: &mut BufReader<_>, line: &mut String| -> Result<(), (u16, &'static str)> {
        line.clear();
        let n = r.read_line(line).map_err(|_| (400, "unreadable request"))?;
        head_used += n;
        if n == 0 || head_used > MAX_HEADER_BYTES {
            return Err((431, "header too large or truncated"));
        }
        Ok(())
    };
    next(&mut r, &mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return Err((400, "bad request line"));
    };
    if !version.starts_with("HTTP/1.") || !path.starts_with('/') {
        return Err((400, "bad request line"));
    }
    let (method, path) = (method.to_owned(), path.to_owned());
    let (mut length, mut bearer): (usize, Option<String>) = (0, None);
    loop {
        next(&mut r, &mut line)?;
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        let Some((k, v)) = l.split_once(':') else { return Err((400, "bad header")) };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "content-length" => length = v.parse().map_err(|_| (400, "bad content-length"))?,
            "transfer-encoding" => return Err((501, "chunked input is not supported")),
            "authorization" => bearer = v.strip_prefix("Bearer ").map(str::to_owned),
            _ => {}
        }
    }
    if length > MAX_BODY_BYTES {
        return Err((413, "body too large"));
    }
    let mut body = vec![0u8; length];
    r.read_exact(&mut body).map_err(|_| (400, "truncated body"))?;
    let authorised = bearer.is_some_and(|b| b.as_bytes().ct_eq(token.as_bytes()).into());
    Ok(Request { method, path, body, authorised })
}

fn write_response(w: &mut impl Write, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    };
    write!(w, "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    w.flush()
}

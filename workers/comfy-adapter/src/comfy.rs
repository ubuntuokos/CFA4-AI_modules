//! The loopback connection to ComfyUI: HTTP calls and the event WebSocket. Everything it answers
//! is untrusted and bounded.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::time::Duration;

use serde_json::Value;
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};
use ureq::Agent;

/// Largest HTTP answer read (`/object_info` of a large installation is a few MiB).
const MAX_BODY: u64 = 32 * 1024 * 1024;
/// Largest event message read (preview images come as binary messages).
const MAX_EVENT: usize = 16 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// ComfyUI cannot be reached or does not answer as ComfyUI does.
#[derive(Debug)]
pub struct Down(pub String);

/// The running ComfyUI (port and token of the supervisor). `Debug` is not derived: the token is secret.
#[derive(Clone)]
pub struct Comfy {
    port: u16,
    authorization: String,
    agent: Agent,
}

/// What one read of the event socket gave.
pub enum Event {
    Json(Value),
    /// Nothing within the poll interval, or a message that is not an event.
    Idle,
}

pub struct Events {
    socket: WebSocket<TcpStream>,
}

impl Comfy {
    pub fn new(port: u16, token: &str) -> Self {
        let config = Agent::config_builder().proxy(None).http_status_as_error(false).max_redirects(0).timeout_global(Some(HTTP_TIMEOUT)).build();
        Self { port, authorization: format!("Bearer {token}"), agent: config.into() }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn answer(response: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(u16, Value), Down> {
        let mut response = response.map_err(|e| Down(e.to_string()))?;
        let status = response.status().as_u16();
        let body = response.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| Down(e.to_string()))?;
        // `/interrupt`, `/queue` and `/free` answer with an empty body.
        let value = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).map_err(|_| Down(format!("HTTP {status} without JSON")))? };
        Ok((status, value))
    }

    /// `GET`; anything but 200 is an error.
    pub fn get(&self, path: &str) -> Result<Value, Down> {
        match Self::answer(self.agent.get(self.url(path)).header("Authorization", &self.authorization).call())? {
            (200, v) => Ok(v),
            (status, _) => Err(Down(format!("HTTP {status}"))),
        }
    }

    /// `POST` with a JSON body; the status is the caller's to judge.
    pub fn post(&self, path: &str, body: &Value) -> Result<(u16, Value), Down> {
        let request = self.agent.post(self.url(path)).header("Authorization", &self.authorization).header("Content-Type", "application/json");
        Self::answer(request.send(body.to_string()))
    }

    /// Opens the event socket of `client_id`; reads return after `poll` at the latest.
    pub fn events(&self, client_id: &str, poll: Duration) -> Result<Events, Down> {
        let down = |e: &dyn std::fmt::Display| Down(e.to_string());
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port).into();
        let stream = TcpStream::connect_timeout(&address, HTTP_TIMEOUT).map_err(|e| down(&e))?;
        stream.set_read_timeout(Some(HTTP_TIMEOUT)).map_err(|e| down(&e))?;
        stream.set_write_timeout(Some(HTTP_TIMEOUT)).map_err(|e| down(&e))?;
        let mut request = format!("ws://127.0.0.1:{}/ws?clientId={client_id}", self.port).into_client_request().map_err(|e| down(&e))?;
        let authorization = self.authorization.parse().map_err(|_| Down("the token is not a header value".into()))?;
        request.headers_mut().insert("Authorization", authorization);
        let config = WebSocketConfig::default().max_message_size(Some(MAX_EVENT)).max_frame_size(Some(MAX_EVENT));
        let (socket, _) = tungstenite::client::client_with_config(request, stream, Some(config)).map_err(|e| down(&e))?;
        socket.get_ref().set_read_timeout(Some(poll)).map_err(|e| down(&e))?;
        Ok(Events { socket })
    }
}

impl Events {
    pub fn read(&mut self) -> Result<Event, Down> {
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(serde_json::from_str(&text).map_or(Event::Idle, Event::Json)),
            Ok(Message::Close(_)) => Err(Down("ComfyUI closed the event socket".into())),
            Ok(_) => Ok(Event::Idle),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(Event::Idle),
            Err(e) => Err(Down(e.to_string())),
        }
    }
}

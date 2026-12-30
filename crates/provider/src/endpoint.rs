//! Endpoints and their classes (§6.1).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Most endpoints in one set.
pub const MAX_ENDPOINTS: usize = 32;
/// Longest model name accepted (bytes).
pub const MAX_MODEL_NAME: usize = 256;
const MAX_ID: usize = 64;
const MAX_DISPLAY_NAME: usize = 128;

/// Why an endpoint or a request was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum PolicyError {
    #[error("invalid endpoint: {0}")]
    Invalid(String),
    #[error("unknown endpoint `{0}`")]
    UnknownEndpoint(String),
    #[error("`{0}` is not declared as a server that runs on this computer: sending to it needs consent, which is not available yet")]
    Gateway(String),
    #[error("the model `{0}` runs in a cloud: sending to it needs consent, which is not available yet")]
    External(String),
}

/// A loopback address. Names are not resolved: `localhost` means `127.0.0.1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Loopback {
    V4,
    V6,
}

/// Where an endpoint listens. It cannot express an address outside the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalAddress {
    pub host: Loopback,
    pub port: u16,
}

impl LocalAddress {
    /// Parses `http://127.0.0.1:PORT`, `http://localhost:PORT` or `http://[::1]:PORT`, each with
    /// an optional `/` or `/v1` path. Anything else is refused.
    ///
    /// # Errors
    /// [`PolicyError::Invalid`] with the reason.
    pub fn parse(url: &str) -> Result<Self, PolicyError> {
        let bad = |why: &str| PolicyError::Invalid(why.to_owned());
        let rest = url.strip_prefix("http://").ok_or_else(|| bad("only http:// on this computer is supported"))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        if !matches!(path, "" | "/" | "/v1" | "/v1/") {
            return Err(bad("the address may only end in /v1"));
        }
        let (host, port) = authority.rsplit_once(':').ok_or_else(|| bad("the address needs a port"))?;
        let host = match host {
            "127.0.0.1" | "localhost" => Loopback::V4,
            "[::1]" => Loopback::V6,
            _ => return Err(bad("only 127.0.0.1, localhost or [::1] is supported")),
        };
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad("bad port"));
        }
        match port.parse::<u16>() {
            Ok(port) if port != 0 => Ok(Self { host, port }),
            _ => Err(bad("bad port")),
        }
    }
}

impl fmt::Display for LocalAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.host {
            Loopback::V4 => write!(f, "127.0.0.1:{}", self.port),
            Loopback::V6 => write!(f, "[::1]:{}", self.port),
        }
    }
}

/// What the user said about an endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Declaration {
    /// Nothing said: treated as a gateway.
    #[default]
    Undeclared,
    /// The user states that the server runs its models on this computer. CFA4 cannot check it.
    LocalServer,
}

/// The class of one request's destination (§6.1). The built-in llama.cpp worker is not an
/// endpoint and does not appear here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointClass {
    LocalServer,
    Gateway,
    External,
}

/// One OpenAI-compatible endpoint the user added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    /// Lowercase letters, digits, `_` and `-`; starts with a letter.
    pub id: String,
    pub display_name: String,
    pub address: LocalAddress,
    #[serde(default)]
    pub declaration: Declaration,
}

/// True for the names Ollama gives its cloud models (`name:cloud`, `name:size-cloud`). A renamed
/// copy does not show this way; the server's own remote mark is checked as well.
#[must_use]
pub fn is_cloud_model_name(model: &str) -> bool {
    let tag = model.rsplit_once(':').map(|(_, tag)| tag.to_ascii_lowercase());
    tag.is_some_and(|t| t == "cloud" || t.ends_with("-cloud"))
}

impl Endpoint {
    /// # Errors
    /// [`PolicyError::Invalid`] with the reason.
    pub fn validate(&self) -> Result<(), PolicyError> {
        let bad = |why: &str| Err(PolicyError::Invalid(why.to_owned()));
        let id_ok = self.id.len() <= MAX_ID
            && self.id.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && self.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !id_ok {
            return bad("the id must be 1..=64 of a-z, 0-9, _ and -, starting with a letter");
        }
        if self.display_name.is_empty() || self.display_name.len() > MAX_DISPLAY_NAME || self.display_name.chars().any(char::is_control) {
            return bad("the name must be 1..=128 bytes without control characters");
        }
        if self.address.port == 0 {
            return bad("bad port");
        }
        Ok(())
    }

    /// The class of a request for `model`. `server_says_remote` is the server's own mark.
    #[must_use]
    pub fn class(&self, model: &str, server_says_remote: bool) -> EndpointClass {
        if server_says_remote || is_cloud_model_name(model) {
            EndpointClass::External
        } else if self.declaration == Declaration::LocalServer {
            EndpointClass::LocalServer
        } else {
            EndpointClass::Gateway
        }
    }

    /// Whether data may go to `model` on this endpoint.
    ///
    /// # Errors
    /// A bad model name, a gateway or a cloud model.
    pub fn admit(&self, model: &str, server_says_remote: bool) -> Result<(), PolicyError> {
        if model.is_empty() || model.len() > MAX_MODEL_NAME || model.chars().any(char::is_control) {
            return Err(PolicyError::Invalid("bad model name".into()));
        }
        match self.class(model, server_says_remote) {
            EndpointClass::LocalServer => Ok(()),
            EndpointClass::Gateway => Err(PolicyError::Gateway(self.id.clone())),
            EndpointClass::External => Err(PolicyError::External(model.to_owned())),
        }
    }
}

/// The user's endpoints: valid, with unique ids.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Endpoint>", into = "Vec<Endpoint>")]
pub struct EndpointSet(Vec<Endpoint>);

impl EndpointSet {
    #[must_use]
    pub fn all(&self) -> &[Endpoint] {
        &self.0
    }

    /// # Errors
    /// An invalid or duplicate endpoint, or a full set.
    pub fn add(&mut self, endpoint: Endpoint) -> Result<(), PolicyError> {
        endpoint.validate()?;
        if self.0.len() >= MAX_ENDPOINTS {
            return Err(PolicyError::Invalid("too many endpoints".into()));
        }
        if self.0.iter().any(|e| e.id == endpoint.id) {
            return Err(PolicyError::Invalid(format!("endpoint `{}` already exists", endpoint.id)));
        }
        self.0.push(endpoint);
        Ok(())
    }

    /// # Errors
    /// [`PolicyError::UnknownEndpoint`].
    pub fn get(&self, id: &str) -> Result<&Endpoint, PolicyError> {
        self.0.iter().find(|e| e.id == id).ok_or_else(|| PolicyError::UnknownEndpoint(id.to_owned()))
    }
}

impl TryFrom<Vec<Endpoint>> for EndpointSet {
    type Error = PolicyError;

    fn try_from(list: Vec<Endpoint>) -> Result<Self, PolicyError> {
        let mut set = Self::default();
        for e in list {
            set.add(e)?;
        }
        Ok(set)
    }
}

impl From<EndpointSet> for Vec<Endpoint> {
    fn from(set: EndpointSet) -> Self {
        set.0
    }
}

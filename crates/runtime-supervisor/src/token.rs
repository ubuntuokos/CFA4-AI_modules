//! The private session token (S4): random, never logged, never in a command line.

use std::{fmt, fs::File, io::Read};

use crate::SupervisorError;

/// 256 random bits as hex. `Debug` and `Display` never print it.
pub struct SessionToken(String);

impl SessionToken {
    pub fn generate() -> Result<Self, SupervisorError> {
        let mut bytes = [0u8; 32];
        File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| SupervisorError::System(format!("random source: {e}")))?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    /// The secret itself, for the environment of the child and the `Authorization` header only.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(<redacted>)")
    }
}

impl fmt::Display for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

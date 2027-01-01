//! Where the host gets an endpoint's key. The program that has the secret broker implements it;
//! the value goes into one request header and is zeroed after.

use cfa4_provider::Endpoint;
use zeroize::Zeroizing;

/// Longest key accepted.
pub const MAX_KEY: usize = 4096;

/// Why there is no key. No text of a secret is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("there is no secret store, or it is locked")]
    NoStore,
    #[error("no key is stored for this endpoint at this address")]
    Missing,
}

pub trait KeySource: Send + Sync {
    /// The key of `endpoint`. An implementation must only answer when the key was stored for the
    /// endpoint's present address.
    ///
    /// # Errors
    /// [`KeyError`].
    fn key(&self, endpoint: &Endpoint) -> Result<Zeroizing<Vec<u8>>, KeyError>;
}

/// No secret store: an endpoint that needs a key cannot be used.
pub struct NoKeys;

impl KeySource for NoKeys {
    fn key(&self, _: &Endpoint) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        Err(KeyError::NoStore)
    }
}

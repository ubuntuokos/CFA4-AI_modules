//! The connection: plain TCP to this computer, TLS with certificate and name verification to
//! anything else.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

/// What server certificates are checked against.
pub enum Roots {
    /// The operating system's store.
    System,
    /// Exactly these (tests, or a private authority the caller chose).
    Only(Vec<CertificateDer<'static>>),
}

impl Roots {
    fn store(&self) -> Result<RootCertStore, String> {
        let mut store = RootCertStore::empty();
        match self {
            Roots::System => {
                let found = rustls_native_certs::load_native_certs();
                store.add_parsable_certificates(found.certs);
            }
            Roots::Only(certs) => {
                for cert in certs {
                    store.add(cert.clone()).map_err(|e| e.to_string())?;
                }
            }
        }
        if store.is_empty() { Err("no trusted certificate was found".into()) } else { Ok(store) }
    }
}

/// How a provider's name is turned into addresses.
pub enum Resolver {
    /// The system resolver.
    System,
    /// Every name is this address (tests).
    Fixed(std::net::SocketAddr),
}

impl Resolver {
    pub(crate) fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs;
        match self {
            Resolver::System => Ok((host, port).to_socket_addrs()?.take(4).collect()),
            Resolver::Fixed(address) => Ok(vec![*address]),
        }
    }
}

pub(crate) enum Conn {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Conn {
    /// Runs the TLS handshake, so that a bad certificate fails before a byte of the request is
    /// written. `keep_waiting` is asked at every read timeout.
    pub(crate) fn tls(mut stream: TcpStream, host: &str, roots: &Roots, keep_waiting: &mut dyn FnMut() -> bool) -> Result<Self, String> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots.store()?)
            .with_no_client_auth();
        let name = ServerName::try_from(host.to_owned()).map_err(|_| "bad server name".to_owned())?;
        let mut session = ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
        while session.is_handshaking() {
            match session.complete_io(&mut stream) {
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                    if !keep_waiting() {
                        return Err("stopped during the TLS handshake".into());
                    }
                }
                Err(e) => return Err(format!("TLS: {e}")),
            }
        }
        Ok(Self::Tls(Box::new(StreamOwned::new(session, stream))))
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

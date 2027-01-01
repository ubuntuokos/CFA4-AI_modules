//! F6: providers over HTTPS and gateways against fake servers: consent, key, TLS, fallback.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use cfa4_ai_runtime_api::*;
use cfa4_provider::{
    Address, Candidate, Consent, ConsentSet, DataClass, DataOrigin, Declaration, Endpoint, EndpointSet, FallbackChain, HttpsAddress, LocalAddress, Loopback,
    ProjectId,
};
use cfa4_provider_host::*;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use zeroize::Zeroizing;

const KEY: &str = "sk-very-secret-123";
const PROJECT: &str = "11111111-1111-1111-1111-111111111111";

type Seen = Arc<Mutex<Vec<String>>>;

/// Reads one request and answers it; `status` is the chat answer's.
fn serve_one<S: Read + Write>(stream: S, status: &str, seen: &Seen) {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("Content-Length: ") {
            length = n.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let chat = head.starts_with("POST ");
    let listing = head.contains("/models ");
    seen.lock().expect("lock").push(format!("{head}{}", String::from_utf8_lossy(&body)));
    let (status, body) = if listing {
        ("200 OK", r#"{"data":[{"id":"m"}]}"#.to_owned())
    } else if chat && status == "200 OK" {
        ("200 OK", r#"{"choices":[{"message":{"content":"Szia"},"finish_reason":"stop"}]}"#.to_owned())
    } else if chat {
        (status, format!(r#"{{"error":{{"message":"no credit for {KEY}"}}}}"#))
    } else {
        ("404 Not Found", String::new())
    };
    let mut stream = reader.into_inner();
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = stream.flush();
}

fn plain(status: &'static str) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen: Seen = Arc::default();
    let log = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            serve_one(stream, status, &log);
        }
    });
    (port, seen)
}

/// A TLS server on 127.0.0.1 whose certificate is for `name`.
fn secure(name: &str, status: &'static str) -> (u16, Seen, CertificateDer<'static>) {
    let made = rcgen::generate_simple_self_signed(vec![name.to_owned()]).expect("certificate");
    let cert = made.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .expect("server");
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen: Seen = Arc::default();
    let log = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let Ok(session) = rustls::ServerConnection::new(config.clone()) else { return };
            serve_one(rustls::StreamOwned::new(session, stream), status, &log);
        }
    });
    (port, seen, cert)
}

struct Keys;

impl KeySource for Keys {
    fn key(&self, _: &Endpoint) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        Ok(Zeroizing::new(KEY.as_bytes().to_vec()))
    }
}

const NAME: &str = "provider.example";

fn https(port: u16) -> Address {
    Address::Https(HttpsAddress { https_host: NAME.into(), port, base: "/v1".into() })
}

/// The host's options for a fake provider on this computer that is addressed as `NAME`.
fn over(port: u16, root: CertificateDer<'static>) -> HostOptions {
    HostOptions { keys: Arc::new(Keys), roots: Roots::Only(vec![root]), resolver: Resolver::Fixed(([127, 0, 0, 1], port).into()) }
}

fn endpoint(id: &str, address: Address, needs_key: bool) -> Endpoint {
    Endpoint { id: id.into(), display_name: id.into(), address, declaration: Declaration::Undeclared, needs_key }
}

fn local(port: u16) -> Address {
    Address::Local(LocalAddress { host: Loopback::V4, port })
}

fn consent(endpoint: &Endpoint, data: DataClass) -> Consent {
    Consent { project: ProjectId::parse(PROJECT).expect("id"), endpoint: endpoint.id.clone(), destination: endpoint.address.to_string(), data }
}

fn host(name: &str, config: HostConfig, options: HostOptions) -> ProviderHost {
    let dir: PathBuf = std::env::temp_dir().join(format!("cfa4-phx-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).expect("dir");
    let socket = dir.join(SOCKET_NAME);
    let listener = UnixListener::bind(&socket).expect("socket");
    thread::spawn(move || serve_with(&listener, config, options));
    ProviderHost::new(socket)
}

fn config(endpoints: &[Endpoint], consents: Vec<Consent>, external: bool) -> HostConfig {
    let mut set = EndpointSet::default();
    for e in endpoints {
        set.add(e.clone()).expect("endpoint");
    }
    HostConfig { endpoints: set, consents, external, ..HostConfig::default() }
}

fn chat(endpoint: &str, origins: &[DataOrigin]) -> ChatRequest {
    ChatRequest {
        endpoint: endpoint.into(),
        model: "m".into(),
        messages: vec![ChatMessage { role: "user".into(), content: "titkos szöveg".into() }],
        max_tokens: None,
        temperature: None,
        top_p: None,
        seed: None,
        stop: Vec::new(),
        stream: false,
        timeout_ms: Some(20_000),
        project: Some(ProjectId::parse(PROJECT).expect("id")),
        origins: origins.to_vec(),
    }
}

fn ask(host: &ProviderHost, request: ChatRequest) -> Result<String, RuntimeError> {
    let mut text = String::new();
    host.chat(request, &|| Ok(()), &mut |t| {
        text.push_str(&t);
        true
    })
    .map(|_| text)
}

const TYPED: &[DataOrigin] = &[DataOrigin::TypedByUser];

#[test]
fn a_gateway_gets_only_what_was_consented_and_never_private_data_or_media() {
    let (port, seen) = plain("200 OK");
    let proxy = endpoint("proxy", local(port), false);
    let host = host("gateway", config(std::slice::from_ref(&proxy), vec![consent(&proxy, DataClass::UserText)], false), HostOptions::default());
    assert_eq!(ask(&host, chat("proxy", TYPED)).expect("consented"), "Szia");
    let before = seen.lock().expect("lock").len();
    for origins in [&[DataOrigin::ProjectText][..], &[DataOrigin::Secret], &[DataOrigin::ProjectMedia], &[]] {
        let error = ask(&host, chat("proxy", origins)).expect_err("refused");
        assert!(matches!(error, RuntimeError::SecurityRejected(_)), "{origins:?}: {error}");
    }
    let mut without = chat("proxy", TYPED);
    without.project = None;
    assert!(ask(&host, without).is_err());
    assert_eq!(seen.lock().expect("lock").len(), before, "nothing reached the server");
}

#[test]
fn a_host_that_may_not_leave_the_computer_refuses_a_provider() {
    let provider = endpoint("cloud", https(443), false);
    let host = host("offline", config(std::slice::from_ref(&provider), vec![consent(&provider, DataClass::UserText)], false), HostOptions::default());
    let error = ask(&host, chat("cloud", TYPED)).expect_err("refused");
    assert!(matches!(&error, RuntimeError::SecurityRejected(m) if m.contains("may not leave")), "{error}");
}

#[test]
fn a_provider_is_reached_over_verified_tls() {
    let (port, seen, cert) = secure(NAME, "200 OK");
    let provider = endpoint("cloud", https(port), true);
    let host = host("tls", config(std::slice::from_ref(&provider), vec![consent(&provider, DataClass::UserText)], true), over(port, cert));
    assert_eq!(ask(&host, chat("cloud", TYPED)).expect("answer"), "Szia");
    let seen = seen.lock().expect("lock");
    assert_eq!(seen.len(), 1, "no Ollama probe is sent to a provider");
    assert!(seen[0].starts_with("POST /v1/chat/completions ") && seen[0].contains(&format!("Authorization: Bearer {KEY}")), "{}", seen[0]);
}

#[test]
fn a_wrong_certificate_or_name_stops_before_the_request_is_written() {
    let (port, seen, _) = secure(NAME, "200 OK");
    let (_, _, other) = secure(NAME, "200 OK");
    let provider = endpoint("cloud", https(port), false);
    let consents = vec![consent(&provider, DataClass::UserText)];
    let wrong_root = host("badcert", config(std::slice::from_ref(&provider), consents.clone(), true), over(port, other));
    assert!(matches!(ask(&wrong_root, chat("cloud", TYPED)), Err(RuntimeError::SecurityRejected(_))));
    assert!(seen.lock().expect("lock").is_empty());

    let (port, seen, cert) = secure("another.example", "200 OK");
    let provider = endpoint("cloud", https(port), false);
    let consents = vec![consent(&provider, DataClass::UserText)];
    let wrong_name = host("badname", config(&[provider], consents, true), over(port, cert));
    assert!(matches!(ask(&wrong_name, chat("cloud", TYPED)), Err(RuntimeError::SecurityRejected(_))));
    assert!(seen.lock().expect("lock").is_empty());
}

#[test]
fn a_key_is_sent_as_a_header_and_never_comes_back_in_a_message() {
    let (port, seen) = plain("429 Too Many Requests");
    let proxy = endpoint("proxy", local(port), true);
    let options = HostOptions { keys: Arc::new(Keys), ..HostOptions::default() };
    let host = host("key", config(std::slice::from_ref(&proxy), vec![consent(&proxy, DataClass::UserText)], false), options);
    let error = ask(&host, chat("proxy", TYPED)).expect_err("quota");
    assert!(matches!(error, RuntimeError::ResourceRejected(_)), "{error}");
    assert!(!error.to_string().contains(KEY), "{error}");
    assert!(seen.lock().expect("lock").iter().any(|r| r.contains(&format!("Authorization: Bearer {KEY}"))));
}

#[test]
fn without_a_secret_store_an_endpoint_with_a_key_cannot_be_used() {
    let (port, seen) = plain("200 OK");
    let proxy = endpoint("proxy", local(port), true);
    let host = host("nostore", config(std::slice::from_ref(&proxy), vec![consent(&proxy, DataClass::UserText)], false), HostOptions::default());
    assert!(matches!(ask(&host, chat("proxy", TYPED)), Err(RuntimeError::SecurityRejected(_))));
    assert!(seen.lock().expect("lock").iter().all(|r| !r.contains("titkos")));
}

#[test]
fn fallback_follows_the_users_order_and_only_to_a_consented_endpoint() {
    let (full, _) = plain("429 Too Many Requests");
    let (other, other_seen) = plain("200 OK");
    let first = endpoint("first", local(full), false);
    let second = endpoint("second", local(other), false);
    let chain = FallbackChain { enabled: true, order: vec![Candidate { endpoint: "second".into(), model: "m".into() }] };
    let endpoints = config(&[first.clone(), second.clone()], Vec::new(), false).endpoints;

    for (name, with_second) in [("fallback-no", false), ("fallback-yes", true)] {
        let mut consents = vec![consent(&first, DataClass::UserText)];
        if with_second {
            consents.push(consent(&second, DataClass::UserText));
        }
        let mut set = ConsentSet::default();
        consents.iter().for_each(|c| set.grant(c.clone()).expect("grant"));
        let host = host(name, config(&[first.clone(), second.clone()], consents, false), HostOptions::default());
        let policy = FallbackPolicy { chain: &chain, endpoints: &endpoints, consents: &set };
        let mut switches = Vec::new();
        let mut text = String::new();
        let outcome = host.chat_with_fallback(
            chat("first", TYPED),
            &policy,
            &|| Ok(()),
            &mut |t| {
                text.push_str(&t);
                true
            },
            &mut switches,
        );
        if with_second {
            assert!(outcome.is_ok(), "{outcome:?}");
            assert_eq!((text.as_str(), switches.len()), ("Szia", 1));
        } else {
            assert!(matches!(outcome, Err(RuntimeError::ResourceRejected(_))));
            assert!(switches.is_empty() && other_seen.lock().expect("lock").is_empty());
        }
    }
}

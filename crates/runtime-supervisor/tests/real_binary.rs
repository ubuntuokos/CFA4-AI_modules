//! Lifecycle against the real pinned Magnitude service. Skipped unless
//! `CFA4_MAGNITUDE_INSTALLATION` names an `installation.json` made by
//! `scripts/dev/build-magnitude.sh` (it has no model and needs no network).

use std::{
    io::{Read, Write},
    net::TcpStream,
    path::PathBuf,
    time::Duration,
};

use cfa4_runtime_supervisor::*;

fn request(origin: &str, path: &str, bearer: Option<&str>) -> String {
    let addr = origin.trim_start_matches("http://");
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let auth = bearer.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    write!(s, "GET {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}Connection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.lines().next().unwrap_or("").to_string()
}

#[test]
fn real_service_lifecycle_auth_and_shutdown() {
    let Some(inst) = std::env::var_os("CFA4_MAGNITUDE_INSTALLATION") else {
        eprintln!("skipped: CFA4_MAGNITUDE_INSTALLATION is not set");
        return;
    };
    let installation = PathBuf::from(inst);
    let bin = installation.parent().unwrap().join("bin/magnitude-inference");
    let data = std::env::temp_dir().join(format!("cfa4-real-{}", std::process::id()));
    let cfg = SupervisorConfig {
        installation,
        data_dir: data,
        instance_id: "cfa4-real-test".into(),
        startup_timeout: Duration::from_secs(120),
        shutdown_timeout: Duration::from_secs(20),
    };
    let mut s = start(&bin, &cfg).expect("the real service must start and report ready");
    assert!(s.origin().starts_with("http://127.0.0.1:"));
    assert!(s.is_alive().unwrap());
    // /health is open; every other route needs our private token.
    assert!(request(s.origin(), "/health", None).contains("200"));
    assert!(request(s.origin(), "/v1/models", None).contains("401"), "unauthenticated must be refused");
    assert!(request(s.origin(), "/v1/models", Some("wrong")).contains("401"));
    assert!(request(s.origin(), "/v1/models", Some(s.token().expose())).contains("200"));
    assert!(s.shutdown(), "the real service must stop by itself on the shutdown command");
}

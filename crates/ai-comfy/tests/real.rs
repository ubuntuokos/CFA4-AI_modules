//! A real ComfyUI under the supervisor. Ignored by default: it needs a downloaded source archive
//! and an environment. Run with `CFA4_COMFY_ARCHIVE=ComfyUI-v0.48.0.tar.gz CFA4_COMFY_ROOT=dir
//! cargo test -p cfa4-ai-comfy --test real -- --ignored`, the environment being in
//! `dir/comfyui/env/venv`.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use cfa4_ai_comfy::approval::{Approvals, HumanGesture};
use cfa4_ai_comfy::install::Layout;
use cfa4_ai_comfy::pin::Pin;
use cfa4_ai_comfy::repair::{Record, repair};
use cfa4_ai_comfy::supervise::{StartSpec, Supervisor};
use sha2::{Digest, Sha256};

fn get(port: u16, path: &str, authorization: Option<&str>) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let auth = authorization.map(|a| format!("Authorization: {a}\r\n")).unwrap_or_default();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\n\r\n").unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
#[ignore = "needs a real ComfyUI archive and environment"]
fn real_comfyui_starts_enforces_the_token_and_survives_repair() {
    let archive = fs::read(std::env::var("CFA4_COMFY_ARCHIVE").unwrap()).unwrap();
    let layout = Layout::new(std::env::var("CFA4_COMFY_ROOT").unwrap());
    let sha: String = Sha256::digest(&archive).iter().map(|b| format!("{b:02x}")).collect();
    let pin = Pin {
        source_url: "https://github.com/comfyanonymous/ComfyUI/archive/refs/tags/v0.48.0.tar.gz".into(),
        tag: "v0.48.0".into(),
        // Not a real pin: commit and lock are placeholders of this test.
        commit: "0".repeat(40),
        archive_sha256: sha,
        size_bytes: archive.len() as u64,
        licence: "GPL-3.0".into(),
        lock_sha256: "0".repeat(64),
    };
    let mut approvals = Approvals::new();
    approvals.approve(&pin, 1, &HumanGesture::from_gui_gesture()).unwrap();
    fs::create_dir_all(layout.env_dir()).unwrap();
    fs::write(layout.archive_path(&pin), &archive).unwrap();
    approvals.save(&layout).unwrap();
    Record { pin: pin.clone(), models_dir: layout.base_dir().join("store") }.save(&layout).unwrap();
    println!("repair: {:?}", repair(&layout).unwrap());

    let spec = StartSpec {
        layout: layout.clone(),
        tag: pin.tag.clone(),
        python: layout.python(),
        reserve_vram_gb: Some(1),
        ready_timeout: Duration::from_secs(180),
        max_restarts: 0,
    };
    // CPU only machines need `--cpu`; the wrapper adds it.
    let spec = match std::env::var_os("CFA4_COMFY_PYTHON") {
        Some(p) => StartSpec { python: p.into(), ..spec },
        None => spec,
    };
    let running = Supervisor::start(spec).unwrap();
    let endpoint = running.endpoint();
    assert!(get(endpoint.port, "/object_info", None).starts_with("HTTP/1.1 401"));
    assert!(get(endpoint.port, "/ws", None).starts_with("HTTP/1.1 401"));
    assert!(get(endpoint.port, "/", None).starts_with("HTTP/1.1 401"));
    let nodes = get(endpoint.port, "/object_info", Some(&endpoint.authorization()));
    assert!(nodes.starts_with("HTTP/1.1 200") && nodes.contains("KSampler"));
    let after = repair(&layout).unwrap();
    println!("repair after run: {after:?}");
    assert!(after.restored.is_empty() && after.quarantined.is_empty());
}

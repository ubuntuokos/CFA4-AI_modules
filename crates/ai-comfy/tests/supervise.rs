//! CU-F2: supervision and repair against a fake source tree and a loopback stand-in for ComfyUI.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use cfa4_ai_comfy::ComfyError;
use cfa4_ai_comfy::approval::{Approvals, HumanGesture};
use cfa4_ai_comfy::install::Layout;
use cfa4_ai_comfy::pin::Pin;
use cfa4_ai_comfy::repair::{Record, repair};
use cfa4_ai_comfy::state::InstallState;
use cfa4_ai_comfy::supervise::{Health, StartSpec, Supervisor};
use cfa4_ai_comfy::uv::build_environment;
use sha2::{Digest, Sha256};

const TAG: &str = "v0.48.0";
const LOCK: &str = "aiohttp==0 --hash=sha256:00\n";

fn hexs(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn targz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, data) in entries {
        let mut h = tar::Header::new_gnu();
        // Written as raw bytes, so that hostile names like `..` reach the reader.
        h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        out.append(&h, *data).unwrap();
    }
    out.into_inner().unwrap().finish().unwrap()
}

/// An approved install with its archive, record and lock, before the first repair.
fn install(name: &str, archive: &[u8]) -> (PathBuf, Layout, Pin, Approvals) {
    let root = std::env::temp_dir().join(format!("cfa4-comfy2-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let layout = Layout::new(&root);
    let pin = Pin {
        source_url: "https://github.com/comfyanonymous/ComfyUI/archive/refs/tags/v0.48.0.tar.gz".into(),
        tag: TAG.into(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        archive_sha256: hexs(archive),
        size_bytes: archive.len() as u64,
        licence: "GPL-3.0".into(),
        lock_sha256: hexs(LOCK.as_bytes()),
    };
    let mut approvals = Approvals::new();
    approvals.approve(&pin, 1, &HumanGesture::from_gui_gesture()).unwrap();
    fs::create_dir_all(layout.env_dir()).unwrap();
    fs::write(layout.archive_path(&pin), archive).unwrap();
    fs::write(layout.lock_file(), LOCK).unwrap();
    approvals.save(&layout).unwrap();
    Record { pin: pin.clone(), models_dir: root.join("models \"quoted\"") }.save(&layout).unwrap();
    (root, layout, pin, approvals)
}

fn script(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = fs::File::create(path).unwrap();
    f.write_all(text.as_bytes()).unwrap();
    f.set_permissions(fs::Permissions::from_mode(0o755)).unwrap();
}

fn good_archive() -> Vec<u8> {
    targz(&[("ComfyUI-0.48.0/main.py", include_bytes!("fake_comfy.py")), ("ComfyUI-0.48.0/comfy/a.py", b"a = 1\n")])
}

#[test]
fn repair_writes_then_restores_and_quarantines() {
    let (root, layout, pin, _) = install("repair", &good_archive());
    script(&layout.python(), "#!/bin/sh\n");
    let first = repair(&layout).unwrap();
    assert_eq!(first.state, InstallState::Ready);
    assert_eq!(first.restored.len(), 4);
    let yaml = fs::read_to_string(layout.model_paths()).unwrap();
    assert!(yaml.contains("base_path: \"") && yaml.contains("\\\"quoted\\\""));
    assert!(repair(&layout).unwrap().restored.is_empty());

    // Hand-edited configuration, a changed and a foreign source file, a link and a foreign node.
    let app = layout.app_dir(TAG);
    fs::write(layout.model_paths(), "cfa4: {}\n").unwrap();
    fs::write(app.join("comfy/a.py"), "a = 2\n").unwrap();
    fs::write(app.join("evil.py"), "x").unwrap();
    let outside = root.join("outside");
    fs::write(&outside, "keep").unwrap();
    fs::remove_file(app.join("main.py")).unwrap();
    symlink(&outside, app.join("main.py")).unwrap();
    script(&layout.custom_nodes().join("other/__init__.py"), "");

    let report = repair(&layout).unwrap();
    assert_eq!(report.state, InstallState::Ready);
    assert_eq!(report.restored.len(), 3, "{report:?}");
    assert_eq!(report.quarantined.len(), 3, "{report:?}");
    assert_eq!(fs::read_to_string(app.join("comfy/a.py")).unwrap(), "a = 1\n");
    assert_eq!(fs::read(app.join("main.py")).unwrap(), include_bytes!("fake_comfy.py"));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");
    assert!(!app.join("evil.py").exists() && layout.quarantine().join("evil.py").exists());

    // A changed archive or lock cannot be repaired without a new download.
    fs::write(layout.archive_path(&pin), "tampered").unwrap();
    fs::write(layout.lock_file(), "other").unwrap();
    let broken = repair(&layout).unwrap();
    assert_eq!(broken.state, InstallState::Broken);
    assert_eq!(broken.problems.len(), 2);
}

#[test]
fn repair_needs_the_approval_of_the_recorded_pin() {
    let (_, layout, mut pin, _) = install("unapproved", &good_archive());
    pin.tag = "v9.9.9".into();
    Record { pin, models_dir: "/m".into() }.save(&layout).unwrap();
    assert_eq!(repair(&layout), Err(ComfyError::NotApproved));
    assert!(!layout.app_dir("v9.9.9").exists());
}

#[test]
fn hostile_archives_are_refused() {
    for (name, archive) in [("dotdot", targz(&[("top/../../escape", b"x")])), ("twice", targz(&[("top/a", b"x"), ("top/a", b"y")])), ("empty", targz(&[]))] {
        let (root, layout, _, _) = install(name, &archive);
        assert!(matches!(repair(&layout), Err(ComfyError::BadArchive(_))), "{name}");
        assert!(!root.join("escape").exists());
    }
}

fn spec(name: &str, mode: &str) -> StartSpec {
    let (_, layout, _, _) = install(name, &good_archive());
    repair(&layout).unwrap();
    fs::write(layout.base_dir().join("mode"), mode).unwrap();
    StartSpec { layout, tag: TAG.into(), python: "/usr/bin/python3".into(), reserve_vram_gb: Some(2), ready_timeout: Duration::from_secs(20), max_restarts: 1 }
}

#[test]
fn starts_with_a_token_and_a_scrubbed_environment() {
    let s = spec("start", "ok");
    let base = s.layout.base_dir();
    let mut running = Supervisor::start(s).unwrap();
    assert_eq!(running.check(), Ok(Health::Running));
    assert!(running.endpoint().authorization().len() > 64);
    assert!(!format!("{running:?}").contains(running.endpoint().authorization().split(' ').nth(1).unwrap()));
    let env = fs::read_to_string(base.join("seen-env")).unwrap();
    assert!(!env.lines().any(|v| v == "USER" || v.starts_with("CARGO")), "{env}");
}

#[test]
fn a_server_that_ignores_the_token_or_dies_early_is_refused() {
    for mode in ["open", "exit"] {
        assert!(matches!(Supervisor::start(spec(mode, mode)), Err(ComfyError::Process(_))), "{mode}");
    }
}

#[test]
fn a_crash_is_reported_and_restarts_are_limited() {
    let mut running = Supervisor::start(spec("crash", "crash")).unwrap();
    let crashed = |r: &mut Supervisor| loop {
        match r.check() {
            Ok(Health::Running) => std::thread::sleep(Duration::from_millis(20)),
            other => return other,
        }
    };
    assert!(matches!(crashed(&mut running), Ok(Health::Restarted(_))));
    assert!(matches!(crashed(&mut running), Err(ComfyError::Process(_))));
}

#[test]
fn uv_runs_only_approved_and_with_the_locked_set() {
    let (root, layout, pin, approvals) = install("uv", &good_archive());
    let uv = root.join("uv");
    script(&uv, "#!/bin/sh\necho \"$@\"\n");
    let limit = Duration::from_secs(20);
    assert_eq!(build_environment(&uv, &layout, &pin, &Approvals::new(), limit), Err(ComfyError::NotApproved));
    assert!(!layout.uv_log().exists());
    build_environment(&uv, &layout, &pin, &approvals, limit).unwrap();
    let log = fs::read_to_string(layout.uv_log()).unwrap();
    assert!(log.starts_with("venv ") && log.contains("--require-hashes --no-deps"), "{log}");
    fs::write(layout.lock_file(), "other").unwrap();
    assert_eq!(build_environment(&uv, &layout, &pin, &approvals, limit), Err(ComfyError::HashMismatch));
}

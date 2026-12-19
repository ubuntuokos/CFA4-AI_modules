use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use cfa4_ai_comfy::ComfyError;
use cfa4_ai_comfy::approval::{Approvals, HumanGesture};
use cfa4_ai_comfy::install::{Layout, Source, install};
use cfa4_ai_comfy::pin::Pin;
use cfa4_ai_comfy::state::InstallState;
use sha2::{Digest, Sha256};

fn hexs(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn pin_for(data: &[u8]) -> Pin {
    Pin {
        source_url: "https://github.com/comfyanonymous/ComfyUI/archive/refs/tags/v0.48.0.tar.gz".into(),
        tag: "v0.48.0".into(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        archive_sha256: hexs(data),
        size_bytes: data.len() as u64,
        licence: "GPL-3.0".into(),
        lock_sha256: hexs(b"lock"),
    }
}

struct Fake<'a> {
    data: &'a [u8],
    calls: Cell<u32>,
}

impl Source for Fake<'_> {
    fn fetch(&self, _url: &str, dest: &Path, max: u64) -> Result<(), ComfyError> {
        self.calls.set(self.calls.get() + 1);
        let n = self.data.len().min(max as usize + 1);
        fs::write(dest, &self.data[..n]).map_err(|e| ComfyError::Source(e.to_string()))
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cfa4-comfy-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn no_approval_means_no_source_call() {
    let data = b"archive";
    let pin = pin_for(data);
    let src = Fake { data, calls: Cell::new(0) };
    let root = tmp("noappr");
    let r = install(&Layout::new(&root), &pin, &Approvals::new(), &src);
    assert_eq!(r, Err(ComfyError::NotApproved));
    assert_eq!(src.calls.get(), 0);
}

#[test]
fn approved_install_places_verified_archive_and_never_overwrites() {
    let data = b"archive bytes";
    let pin = pin_for(data);
    let mut ap = Approvals::new();
    ap.approve(&pin, 1, &HumanGesture::from_gui_gesture()).unwrap();
    let root = tmp("ok");
    let layout = Layout::new(&root);
    let src = Fake { data, calls: Cell::new(0) };
    let p = install(&layout, &pin, &ap, &src).unwrap();
    assert_eq!(fs::read(&p).unwrap(), data);
    assert!(matches!(install(&layout, &pin, &ap, &src), Err(ComfyError::AlreadyInstalled(_))));
}

#[test]
fn hash_mismatch_leaves_nothing_behind() {
    let good = b"archive bytes";
    let mut pin = pin_for(good);
    let bad = Fake { data: b"tampered byte", calls: Cell::new(0) };
    pin.size_bytes = bad.data.len() as u64;
    let mut ap = Approvals::new();
    ap.approve(&pin, 1, &HumanGesture::from_gui_gesture()).unwrap();
    let root = tmp("bad");
    let layout = Layout::new(&root);
    assert_eq!(install(&layout, &pin, &ap, &bad), Err(ComfyError::HashMismatch));
    assert!(!layout.archive_path(&pin).exists());
    assert_eq!(fs::read_dir(layout.staging()).unwrap().count(), 0);
}

#[test]
fn oversized_download_is_refused() {
    let data = b"0123456789";
    let mut pin = pin_for(data);
    pin.size_bytes = 4;
    let mut ap = Approvals::new();
    ap.approve(&pin, 1, &HumanGesture::from_gui_gesture()).unwrap();
    let root = tmp("big");
    let src = Fake { data, calls: Cell::new(0) };
    assert_eq!(install(&Layout::new(&root), &pin, &ap, &src), Err(ComfyError::TooLarge));
}

#[test]
fn approval_belongs_to_one_pin() {
    let pin = pin_for(b"a");
    let mut ap = Approvals::new();
    ap.approve(&pin, 1, &HumanGesture::from_gui_gesture()).unwrap();
    let mut newer = pin.clone();
    newer.tag = "v0.49.0".into();
    assert!(ap.is_approved(&pin));
    assert!(!ap.is_approved(&newer));
    let again = Approvals::from_json(&ap.to_json().unwrap()).unwrap();
    assert!(again.is_approved(&pin));
}

#[test]
fn pins_never_use_latest_or_foreign_sources() {
    let good = pin_for(b"a");
    let mut p = good.clone();
    p.tag = "latest".into();
    assert!(p.validate().is_err());
    let mut p = good.clone();
    p.source_url = "https://example.com/ComfyUI.tar.gz".into();
    assert!(p.validate().is_err());
    let mut p = good.clone();
    p.commit = "main".into();
    assert!(p.validate().is_err());
    let toml = format!(
        "source_url=\"{}\"\ntag=\"{}\"\ncommit=\"{}\"\narchive_sha256=\"{}\"\nsize_bytes={}\nlicence=\"GPL-3.0\"\nlock_sha256=\"{}\"\n",
        good.source_url, good.tag, good.commit, good.archive_sha256, good.size_bytes, good.lock_sha256
    );
    assert_eq!(Pin::from_toml(&toml).unwrap(), good);
    assert!(Pin::from_toml("tag = 1").is_err());
}

#[test]
fn state_moves() {
    use InstallState::*;
    assert!(NotInstalled.can_move_to(Approved));
    assert!(!NotInstalled.can_move_to(Ready));
    assert!(Broken.can_move_to(Approved));
    assert!(Ready.usable() && !Broken.usable());
}

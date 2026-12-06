//! End-to-end: the host against the mock adapter, including every way an adapter can go wrong.

use std::time::{Duration, Instant};

use cfa4_frame::PixelData;
use cfa4_rawadapter::host::{AdapterError, AdapterSpec, RawClip};

fn spec() -> AdapterSpec {
    let mut s = AdapterSpec::new(env!("CARGO_BIN_EXE_cfa4-raw-mock-adapter"));
    s.timeout = Duration::from_secs(10);
    s
}

fn set(k: &str, v: &str) -> Vec<(String, String)> {
    vec![(k.into(), v.into())]
}

#[test]
fn opens_and_decodes_frames() {
    let mut clip = RawClip::open(&spec(), "mock://16x8/24/5", &set("bits", "10")).unwrap();
    let i = clip.info().clone();
    assert_eq!((i.width, i.height, i.bits, i.fps_num, i.frames), (16, 8, 10, 24, 5));
    assert_eq!(i.timecode.as_deref(), Some("01:00:00:00"));
    assert_eq!(clip.adapter_name(), "cfa4 mock adapter");
    let f = clip.frame(3, false).unwrap();
    assert_eq!((f.width, f.height), (16, 8));
    let PixelData::Rgb16 { planes, bits, alpha } = &f.data else { panic!("not Rgb16") };
    assert_eq!(*bits, 10);
    assert!(alpha.is_none());
    // pixel (x=2, y=1, c=1) of frame 3
    let expect = ((2 * 7 + 13 + 101 + 3 * 17) & 1023) as u16;
    assert_eq!(planes[1][16 + 2], expect);
    assert!(f.pts > clip.frame(0, false).unwrap().pts);
    assert!(matches!(clip.frame(5, false), Err(AdapterError::Adapter { .. })), "past the end");
    // the clip still works after a refused request
    clip.frame(4, false).unwrap();
}

#[test]
fn adapter_error_is_recoverable() {
    let mut clip = RawClip::open(&spec(), "mock://8x8/24/5", &set("error_at", "2")).unwrap();
    match clip.frame(2, false) {
        Err(AdapterError::Adapter { code: 20, .. }) => {}
        other => panic!("{other:?}"),
    }
    clip.frame(1, false).unwrap();
}

#[test]
fn bad_path_is_an_adapter_error() {
    assert!(matches!(RawClip::open(&spec(), "nonsense", &[]), Err(AdapterError::Adapter { code: 10, .. })));
}

#[test]
fn crash_is_an_error_not_a_crash() {
    let mut clip = RawClip::open(&spec(), "mock://8x8/24/5", &set("crash_at", "1")).unwrap();
    clip.frame(0, false).unwrap();
    assert!(matches!(clip.frame(1, false), Err(AdapterError::Crashed(_))), "aborted adapter");
    assert!(matches!(clip.frame(0, false), Err(AdapterError::Crashed(_))), "stays dead");
}

#[test]
fn hang_times_out_and_is_killed() {
    let mut s = spec();
    s.timeout = Duration::from_millis(400);
    let mut clip = RawClip::open(&s, "mock://8x8/24/5", &set("hang_at", "1")).unwrap();
    let t = Instant::now();
    assert!(matches!(clip.frame(1, false), Err(AdapterError::Timeout(_))));
    assert!(t.elapsed() < Duration::from_secs(5));
    drop(clip);
    assert!(t.elapsed() < Duration::from_secs(5), "drop does not wait for the hung adapter");
}

#[test]
fn garbage_is_a_protocol_error() {
    let mut clip = RawClip::open(&spec(), "mock://8x8/24/5", &set("garbage_at", "1")).unwrap();
    assert!(matches!(clip.frame(1, false), Err(AdapterError::Protocol(_) | AdapterError::Crashed(_))));
}

#[test]
fn oversized_message_is_refused() {
    let mut s = spec();
    s.max_message = 1 << 20;
    let mut clip = RawClip::open(&s, "mock://8x8/24/5", &set("huge_at", "1")).unwrap();
    assert!(matches!(clip.frame(1, false), Err(AdapterError::Protocol(_))));
}

#[test]
fn version_mismatch_is_refused() {
    let mut s = spec();
    s.env.push(("CFA4_MOCK_VERSION".into(), "99".into()));
    match RawClip::open(&s, "mock://8x8/24/5", &[]) {
        Err(AdapterError::Protocol(m)) => assert!(m.contains("99"), "{m}"),
        other => panic!("{:?}", other.err()),
    }
}

#[test]
fn missing_program_is_a_spawn_error() {
    let s = AdapterSpec::new("/nonexistent/cfa4-adapter");
    assert!(matches!(RawClip::open(&s, "mock://8x8/24/5", &[]), Err(AdapterError::Spawn(_))));
}

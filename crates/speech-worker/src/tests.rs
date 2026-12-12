use std::cell::RefCell;
use std::collections::BTreeMap;

use cfa4_ai_protocol::{Cancel, Device, Hello, Load, Shutdown, Tier, VersionRange};
use cfa4_project::Transcript;
use cfa4_speech::FixedTranscriber;

use super::*;

#[derive(Default)]
struct Mem {
    audio: Vec<u8>,
    out: RefCell<Vec<u8>>,
}

impl BufferIo for Mem {
    fn read(&self, _: &Buffer) -> Result<Vec<u8>, String> {
        Ok(self.audio.clone())
    }
    fn write(&mut self, _: &Buffer, bytes: &[u8]) -> Result<(), String> {
        *self.out.borrow_mut() = bytes.to_vec();
        Ok(())
    }
}

struct Fixed(Result<(), SpeechError>);

impl Loader for Fixed {
    fn load(&mut self, _: &str, _: Option<&str>) -> Result<Box<dyn Transcriber>, SpeechError> {
        self.0.clone()?;
        let transcript = Transcript { language: "en".into(), source: String::new(), speakers: vec![], words: vec![] };
        Ok(Box::new(FixedTranscriber { transcript, id: "fixed".into() }))
    }
}

fn worker(samples: usize) -> Worker<Mem, Fixed> {
    let audio = (0..samples).flat_map(|i| (i as f32 / 100.0).to_le_bytes()).collect();
    Worker::new(Mem { audio, out: RefCell::new(vec![]) }, Fixed(Ok(())), "0.0.0")
}

fn hello(w: &mut Worker<Mem, Fixed>) -> Vec<Message> {
    w.handle(Message::Hello(Hello { id: 0, protocol: VersionRange { min: 1, max: 3 }, host: "t".into() }))
}

fn load(id: u64, implementation: &str, device: Device) -> Message {
    Message::Load(Load { id, implementation: implementation.into(), device, precision: None, weights_dir: None })
}

fn buf(kind: BufferKind, len: u64, format: Option<PixelFormat>) -> Buffer {
    Buffer { shm: "/cfa4-ai-x".into(), offset: 0, len, kind, width: None, height: None, stride: None, frames: None, format, color: None, premultiplied: None }
}

fn run_msg(audio: Buffer, out: Buffer, params: &[(&str, serde_json::Value)]) -> Message {
    let mut p = cfa4_ai_protocol::Params::new();
    for (k, v) in params {
        p.insert((*k).into(), v.clone());
    }
    Message::Run(Run {
        id: 9,
        job: "j".into(),
        implementation: IMPL_TRANSCRIBE.into(),
        device: Device::Cpu,
        inputs: BTreeMap::from([("audio".to_string(), audio)]),
        outputs: BTreeMap::from([("transcript".to_string(), out)]),
        params: p,
        tier: Tier::Standard,
        seed: None,
        range: None,
        chunk: None,
    })
}

fn code(m: &[Message]) -> Option<ErrorCode> {
    match m.first() {
        Some(Message::Error(e)) => Some(e.code),
        _ => None,
    }
}

fn ready(samples: usize) -> Worker<Mem, Fixed> {
    let mut w = worker(samples);
    hello(&mut w);
    assert!(matches!(w.handle(load(1, IMPL_TRANSCRIBE, Device::Cpu)).first(), Some(Message::Loaded(_))));
    w
}

fn audio(n: u64) -> Buffer {
    buf(BufferKind::Audio, n * 4, Some(PixelFormat::PcmF32))
}

#[test]
fn hello_gets_caps_with_the_implementation() {
    let mut w = worker(0);
    match hello(&mut w).first() {
        Some(Message::Caps(c)) => {
            assert_eq!(c.reply_to, 0);
            assert_eq!(c.impls, vec![IMPL_TRANSCRIBE.to_string()]);
            assert_eq!(c.devices, Some(vec![Device::Cpu]));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_host_without_a_common_version_gets_a_protocol_error() {
    let mut w = worker(0);
    let r = w.handle(Message::Hello(Hello { id: 0, protocol: VersionRange { min: 99, max: 100 }, host: "t".into() }));
    assert_eq!(code(&r), Some(ErrorCode::Protocol));
}

#[test]
fn load_before_hello_and_unknown_things_are_refused() {
    let mut w = worker(0);
    assert_eq!(code(&w.handle(load(1, IMPL_TRANSCRIBE, Device::Cpu))), Some(ErrorCode::Protocol));
    hello(&mut w);
    assert_eq!(code(&w.handle(load(2, "other", Device::Cpu))), Some(ErrorCode::Unsupported));
    assert_eq!(code(&w.handle(load(3, IMPL_TRANSCRIBE, Device::Gpu(0)))), Some(ErrorCode::Unsupported));
}

#[test]
fn a_missing_model_is_reported_as_model_missing() {
    let mut w = Worker::new(Mem::default(), Fixed(Err(SpeechError::NotInstalled("base".into()))), "0");
    hello(&mut w);
    assert_eq!(code(&w.handle(load(1, IMPL_TRANSCRIBE, Device::Cpu))), Some(ErrorCode::ModelMissing));
}

#[test]
fn a_run_writes_the_transcript_json_and_reports_its_length() {
    let mut w = ready(1600);
    let r = w.handle(run_msg(audio(1600), buf(BufferKind::Json, 4096, Some(PixelFormat::Utf8Json)), &[("language", "en".into())]));
    match r.first() {
        Some(Message::Result(res)) => {
            let out = res.outputs.get("transcript").map(|b| b.len);
            let written = w.io.out.borrow().len() as u64;
            assert_eq!(out, Some(written));
            assert!(serde_json::from_slice::<Transcript>(&w.io.out.borrow()).is_ok());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn hostile_runs_are_refused_without_reading_or_crashing() {
    let mut w = ready(10);
    let json = || buf(BufferKind::Json, 4096, Some(PixelFormat::Utf8Json));
    // no model loaded in a fresh worker
    let mut fresh = worker(0);
    hello(&mut fresh);
    assert_eq!(code(&fresh.handle(run_msg(audio(1), json(), &[]))), Some(ErrorCode::ModelMissing));
    // zero, odd and huge lengths, wrong kinds, wrong format
    assert_eq!(code(&w.handle(run_msg(buf(BufferKind::Audio, 0, Some(PixelFormat::PcmF32)), json(), &[]))), Some(ErrorCode::InvalidInput));
    assert_eq!(code(&w.handle(run_msg(buf(BufferKind::Audio, 7, Some(PixelFormat::PcmF32)), json(), &[]))), Some(ErrorCode::InvalidInput));
    assert_eq!(code(&w.handle(run_msg(buf(BufferKind::Audio, u64::MAX - 3, Some(PixelFormat::PcmF32)), json(), &[]))), Some(ErrorCode::InvalidInput));
    assert_eq!(code(&w.handle(run_msg(buf(BufferKind::Frame, 40, Some(PixelFormat::PcmF32)), json(), &[]))), Some(ErrorCode::InvalidInput));
    assert_eq!(code(&w.handle(run_msg(buf(BufferKind::Audio, 40, Some(PixelFormat::Rgb8)), json(), &[]))), Some(ErrorCode::InvalidInput));
    assert_eq!(code(&w.handle(run_msg(audio(10), buf(BufferKind::Audio, 40, None), &[]))), Some(ErrorCode::InvalidInput));
    // language must be a short lowercase code
    assert_eq!(code(&w.handle(run_msg(audio(10), json(), &[("language", "../../etc".into())]))), Some(ErrorCode::InvalidInput));
    assert_eq!(code(&w.handle(run_msg(audio(10), json(), &[("language", 5.into())]))), Some(ErrorCode::InvalidInput));
}

#[test]
fn an_output_buffer_that_is_too_small_is_oom_not_a_partial_write() {
    let mut w = ready(10);
    let r = w.handle(run_msg(audio(10), buf(BufferKind::Json, 2, Some(PixelFormat::Utf8Json)), &[]));
    assert_eq!(code(&r), Some(ErrorCode::Oom));
    assert!(w.io.out.borrow().is_empty());
}

#[test]
fn a_short_read_is_refused() {
    let mut w = ready(10); // the memory holds 10 samples
    let r = w.handle(run_msg(audio(20), buf(BufferKind::Json, 4096, Some(PixelFormat::Utf8Json)), &[]));
    assert_eq!(code(&r), Some(ErrorCode::InvalidInput));
}

#[test]
fn unload_cancel_shutdown_and_stray_messages() {
    let mut w = ready(10);
    assert!(matches!(
        w.handle(Message::Unload(cfa4_ai_protocol::Unload { id: 5, implementation: IMPL_TRANSCRIBE.into(), device: None })).first(),
        Some(Message::Stats(_))
    ));
    let r = w.handle(run_msg(audio(10), buf(BufferKind::Json, 4096, Some(PixelFormat::Utf8Json)), &[]));
    assert_eq!(code(&r), Some(ErrorCode::ModelMissing));
    assert!(w.handle(Message::Cancel(Cancel { id: 6, job: "j".into() })).is_empty());
    assert!(w.handle(Message::Shutdown(Shutdown { id: 7 })).is_empty());
    let stray = w.handle(Message::Loaded(Loaded { id: 8, reply_to: 1, implementation: "x".into(), vram_mb: 0 }));
    assert_eq!(code(&stray), Some(ErrorCode::Protocol));
}

#[test]
fn a_panicking_loader_is_a_crash_error_not_a_dead_worker() {
    struct Boom;
    impl Loader for Boom {
        fn load(&mut self, _: &str, _: Option<&str>) -> Result<Box<dyn Transcriber>, SpeechError> {
            let v: Vec<u8> = Vec::new();
            let i = v.len() + 1;
            Ok(Box::new(FixedTranscriber {
                transcript: Transcript { language: v[i..].len().to_string(), source: String::new(), speakers: vec![], words: vec![] },
                id: String::new(),
            }))
        }
    }
    let mut w = Worker::new(Mem::default(), Boom, "0");
    w.handle(Message::Hello(Hello { id: 0, protocol: VersionRange { min: 1, max: 3 }, host: "t".into() }));
    let r = w.handle(load(1, IMPL_TRANSCRIBE, Device::Cpu));
    assert_eq!(code(&r), Some(ErrorCode::Crash));
}

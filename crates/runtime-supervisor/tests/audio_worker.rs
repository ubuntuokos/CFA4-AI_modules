//! Audio worker supervisor tests against a JSON-lines mock worker.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use cfa4_runtime_supervisor::{
    AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, AudioWorkerConfig, HardwareFloor, RunningAudioWorker, SupervisorError, restart_audio_worker,
    start_audio_worker as start_once,
};

/// Retries a spawn that lost the ETXTBSY race ("Text file busy") against a freshly written mock script.
fn start_audio_worker(cfg: &AudioWorkerConfig) -> Result<RunningAudioWorker, SupervisorError> {
    let mut r = start_once(cfg);
    for _ in 0..40 {
        match &r {
            Err(SupervisorError::Spawn(m)) if m.contains("Text file busy") => {
                std::thread::sleep(Duration::from_millis(50));
                r = start_once(cfg);
            }
            _ => break,
        }
    }
    r
}

fn dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-audiosup-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn mock_worker(d: &std::path::Path) -> PathBuf {
    let p = d.join("cfa4-audio-runtime-worker");
    fs::write(
        &p,
        r#"#!/usr/bin/env python3
import json, os, sys
def reply(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()
for line in sys.stdin:
    msg = json.loads(line)
    t = msg.get("type")
    i = msg.get("id", 0)
    if t == "hello":
        reply({"type":"ready","id":1,"reply_to":i,"protocol":1,"backend":"mock","abi":None})
    elif t == "load":
        reply({"type":"loaded","id":2,"reply_to":i,"model_id":msg.get("model_id")})
    elif t == "run":
        reply({"type":"result","id":3,"reply_to":i,"job_id":msg.get("job_id"),"shm_out":msg.get("shm_out"),"frames":1,"sample_rate":48000,"channels":1,"text":"ok","json":None})
    elif t == "cancel":
        reply({"type":"cancelled","id":4,"reply_to":i,"job_id":msg.get("job_id")})
    elif t == "crash_test":
        os.abort()
    elif t == "shutdown":
        reply({"type":"bye","id":5,"reply_to":i})
        break
"#,
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn floor_ok() -> HardwareFloor {
    HardwareFloor { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) }
}

fn config(d: &std::path::Path) -> AudioWorkerConfig {
    AudioWorkerConfig {
        worker_bin: mock_worker(d),
        shm_dir: d.join("shm"),
        backend: "mock".into(),
        hardware: floor_ok(),
        startup_timeout: Duration::from_secs(5),
        allow_crash_test: true,
    }
}

#[test]
fn starts_runs_and_cancels() {
    let d = dir("ok");
    let cfg = config(&d);
    let mut w = start_audio_worker(&cfg).unwrap();
    assert!(w.is_alive().unwrap());
    let model = d.join("model.onnx");
    fs::write(&model, b"x").unwrap();
    w.load("piper", &model).unwrap();
    let r = w.run("job1", "piper", "tts", "szia").unwrap();
    assert_eq!(r.get("type").and_then(|v| v.as_str()), Some("result"));
    w.cancel("job1").unwrap();
    assert!(w.shutdown());
}

#[test]
fn floor_below_u5_is_refused() {
    let d = dir("floor");
    let mut cfg = config(&d);
    cfg.hardware = HardwareFloor { ram_bytes: 8 * 1024 * 1024 * 1024, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) };
    assert!(start_audio_worker(&cfg).is_err());
}

#[test]
fn crash_is_a_clean_error_supervisor_survives_and_restarts() {
    let d = dir("crash");
    let cfg = config(&d);
    let mut slot = Some(start_audio_worker(&cfg).unwrap());
    slot.as_mut().unwrap().crash_test().unwrap();
    assert!(!slot.as_mut().unwrap().is_alive().unwrap());
    let err = slot.as_mut().unwrap().run("j", "m", "tts", "x");
    assert!(err.is_err(), "run after crash must fail cleanly");
    restart_audio_worker(&mut slot, &cfg).unwrap();
    assert!(slot.as_mut().unwrap().is_alive().unwrap());
    let model = d.join("model.onnx");
    fs::write(&model, b"x").unwrap();
    slot.as_mut().unwrap().load("piper", &model).unwrap();
    slot.as_mut().unwrap().run("job2", "piper", "tts", "ujra").unwrap();
    slot.as_mut().unwrap().shutdown();
}

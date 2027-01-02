//! The adapter against a real ComfyUI under the supervisor, with a model-free workflow. Ignored by
//! default: `CFA4_COMFY_ROOT` must hold an installed `comfyui/` (see `cfa4-ai-comfy`'s real test,
//! which creates one); `CFA4_COMFY_PYTHON` may name a wrapper that adds `--cpu`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use cfa4_ai_comfy::install::Layout;
use cfa4_ai_comfy::supervise::{StartSpec, Supervisor};
use cfa4_ai_protocol::{Buffer, BufferKind, Device, Hello, Load, Message, MessageReader, PixelFormat, Run, Shutdown, Tier, VersionRange, write_message};
use cfa4_comfy_adapter::comfy::Comfy;
use cfa4_comfy_adapter::{Dirs, WORKFLOW_IMPL, serve};
use serde_json::{Value, json};

#[test]
#[ignore = "needs a real ComfyUI installation"]
fn real_comfyui_runs_a_model_free_workflow() {
    let layout = Layout::new(std::env::var("CFA4_COMFY_ROOT").unwrap());
    let running = Supervisor::start(StartSpec {
        layout: layout.clone(),
        tag: "v0.48.0".into(),
        python: std::env::var_os("CFA4_COMFY_PYTHON").map_or_else(|| layout.python(), Into::into),
        reserve_vram_gb: None,
        ready_timeout: Duration::from_secs(180),
        max_restarts: 0,
    })
    .unwrap();
    let endpoint = running.endpoint();
    let token = endpoint.authorization().trim_start_matches("Bearer ").to_owned();
    let shm = tempfile::tempdir().unwrap();
    fs::write(shm.path().join("cfa4-ai-info"), vec![0u8; 65536]).unwrap();
    let dirs = Dirs { input: layout.base_dir().join("input"), output: layout.base_dir().join("output"), shm: shm.path().to_owned() };
    let comfy = Comfy::new(endpoint.port, &token);
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let worker = thread::spawn(move || serve(BufReader::new(theirs.try_clone().unwrap()), theirs, comfy, dirs).unwrap());
    let mut reader = MessageReader::new(BufReader::new(ours.try_clone().unwrap()));
    let mut writer = ours;
    let mut ask = |m: Message| {
        write_message(&mut writer, &m).unwrap();
        loop {
            match reader.next_message().unwrap().unwrap() {
                Message::Progress(p) => println!("progress {}/{} {:?}", p.done, p.total, p.stage),
                other => return other,
            }
        }
    };

    let Message::Caps(caps) = ask(Message::Hello(Hello { id: 1, protocol: VersionRange { min: 1, max: 5 }, host: "test".into() })) else { panic!("no caps") };
    println!("{} capabilities", caps.impls.len());
    assert!(caps.impls.iter().any(|i| i == "comfy-ksampler"));
    let load = Load { id: 2, implementation: WORKFLOW_IMPL.into(), device: Device::Cpu, precision: None, weights_dir: None };
    assert!(matches!(ask(Message::Load(load)), Message::Loaded(_)));

    let run = |id: u64, workflow: Value| {
        let info = Buffer {
            shm: "/cfa4-ai-info".into(),
            offset: 0,
            len: 65536,
            kind: BufferKind::Json,
            width: None,
            height: None,
            stride: None,
            frames: None,
            format: Some(PixelFormat::Utf8Json),
            color: None,
            premultiplied: None,
        };
        let params = serde_json::Map::from_iter([("workflow".to_owned(), workflow)]);
        Message::Run(Run {
            id,
            job: format!("job-{id}"),
            implementation: WORKFLOW_IMPL.into(),
            device: Device::Cpu,
            inputs: BTreeMap::new(),
            outputs: BTreeMap::from([("info".to_owned(), info)]),
            params,
            tier: Tier::Standard,
            seed: None,
            range: None,
            chunk: None,
            sequence: None,
        })
    };
    let good = json!({
        "1": {"class_type": "EmptyImage", "inputs": {"width": 64, "height": 64, "batch_size": 2, "color": 255}},
        "2": {"class_type": "SaveImage", "inputs": {"images": ["1", 0], "filename_prefix": "cfa4-test"}},
    });
    let Message::Result(result) = ask(run(3, good.clone())) else { panic!("no result") };
    let len = usize::try_from(result.outputs["info"].len).unwrap();
    let info: Value = serde_json::from_slice(&fs::read(shm.path().join("cfa4-ai-info")).unwrap()[..len]).unwrap();
    println!("{info}");
    assert_eq!(info["files"].as_array().unwrap().len(), 2);
    // The same prompt again is served from ComfyUI's cache and must still name its files.
    let second = ask(run(4, good));
    println!("{second:?}");
    assert!(matches!(second, Message::Result(_)));
    let bad = ask(run(5, json!({"1": {"class_type": "NoSuchNode", "inputs": {}}})));
    println!("{bad:?}");
    assert!(matches!(bad, Message::Error(e) if e.code == cfa4_ai_protocol::ErrorCode::InvalidInput));
    write_message(&mut writer, &Message::Shutdown(Shutdown { id: 9 })).unwrap();
    worker.join().unwrap();
}

//! The real Brush 0.3.0 through the real worker. It runs only when `CFA4_TEST_BRUSH` names the
//! `brush_app` program and `CFA4_TEST_BRUSH_DATASET` a small COLMAP dataset with more than 1000
//! points; `CFA4_TEST_GPU` is a colon-separated list of graphics card nodes (none: a processor driver
//! is accepted). CFA4 downloads neither.

mod common;
use cfa4_ai_workers::{RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand};
use cfa4_recon::manifest::ReconManifest;
use common::Temp;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Setup {
    brush: PathBuf,
    data: PathBuf,
    cards: Vec<String>,
}

fn setup() -> Option<Setup> {
    let path = |name| std::env::var_os(name).map(PathBuf::from);
    let (Some(brush), Some(data)) = (path("CFA4_TEST_BRUSH"), path("CFA4_TEST_BRUSH_DATASET")) else {
        eprintln!("SKIPPED: CFA4_TEST_BRUSH and CFA4_TEST_BRUSH_DATASET are not set");
        return None;
    };
    let cards = std::env::var("CFA4_TEST_GPU").unwrap_or_default().split(':').filter(|c| !c.is_empty()).map(str::to_owned).collect();
    Some(Setup { brush, data, cards })
}

fn request(s: &Setup, data: &Path, work: &Path, steps: u32, more: &Value) -> RunRequest {
    std::fs::create_dir_all(work).unwrap();
    let mut params = json!({"profile": "memorySaver", "totalSteps": steps, "maxSplats": 1000, "allowSoftwareRenderer": s.cards.is_empty()});
    params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let input = json!({"resultId": "0190a8d4-1111-7222-8333-444455556666", "dataset": data, "workDir": work, "engine": s.brush, "gpuDevices": s.cards});
    RunRequest { job_id: "brush".into(), seed: 7, params, input }
}

fn worker() -> Worker {
    Worker::start(&WorkerCommand { program: env!("CARGO_BIN_EXE_cfa4-recon-worker").into(), args: vec![], env: vec![] }, Timeouts::default()).unwrap()
}

fn train(request: &RunRequest) -> Value {
    match worker().run(request, Duration::from_secs(300), &AtomicBool::new(false), |_| {}).unwrap() {
        RunOutcome::Done(out) => out,
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_trains_within_the_limit_and_restarts() {
    let Some(s) = setup() else { return };
    let t = Temp::new();
    let work = t.0.join("work");
    let out = train(&request(&s, &s.data, &work, 60, &json!({})));
    // the engine itself would keep every starting point
    assert!(out["splats"].as_u64().unwrap() <= 1000, "{out}");
    let m = ReconManifest::read(&work.join("result")).unwrap();
    println!("{} | {:?} | {:?}", m.engine.device, m.engine.driver, m.measured);
    assert!(m.measured.peak_ram_bytes.is_some());

    // stopped in the middle, then restarted from what was saved
    let (work, cancel) = (t.0.join("again"), AtomicBool::new(false));
    let long = request(&s, &s.data, &work, 180, &json!({}));
    let mut w = worker();
    let took = std::thread::scope(|scope| {
        let asked = scope.spawn(|| {
            let begin = Instant::now();
            while !work.join("engine/out/export_030.ply").exists() && begin.elapsed() < Duration::from_secs(200) {
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_secs(1));
            cancel.store(true, Ordering::SeqCst);
            Instant::now()
        });
        let outcome = w.run(&long, Duration::from_secs(300), &cancel, |_| {}).unwrap();
        assert!(matches!(outcome, RunOutcome::Cancelled), "{outcome:?}");
        asked.join().unwrap().elapsed()
    });
    assert!(took < Duration::from_secs(10), "{took:?}");
    let out = train(&request(&s, &s.data, &work, 180, &json!({"restartFromSaved": true})));
    assert!(out["restartedFromStep"].as_u64().unwrap() >= 30, "{out}");
}

/// The left half of every image is painted red. Without a mask the red is learned; with a mask over
/// it, it is not. (Two runs of Brush never give the same file, so comparing files proves nothing.)
#[test]
fn what_a_mask_covers_is_not_learned() {
    let Some(s) = setup() else { return };
    let t = Temp::new();
    let data = t.0.join("data");
    for part in ["images", "sparse/0", "masks"] {
        std::fs::create_dir_all(data.join(part)).unwrap();
    }
    for f in std::fs::read_dir(s.data.join("sparse/0")).unwrap().flatten() {
        std::fs::copy(f.path(), data.join("sparse/0").join(f.file_name())).unwrap();
    }
    let paint = |red: bool, mask: bool| {
        for f in std::fs::read_dir(s.data.join("images")).unwrap().flatten() {
            let mut picture = image::open(f.path()).unwrap().into_rgb8();
            let (w, h) = picture.dimensions();
            if red {
                picture.enumerate_pixels_mut().filter(|(x, ..)| *x < w / 2).for_each(|(.., p)| p.0 = [255, 0, 0]);
            }
            picture.save(data.join("images").join(f.file_name())).unwrap();
            if mask {
                let cover = image::GrayImage::from_fn(w, h, |x, _| image::Luma([if x < w / 2 { 0 } else { 255 }]));
                cover.save(data.join("masks").join(f.file_name())).unwrap();
            }
        }
    };
    let redness = |work: &str| {
        let work = t.0.join(work);
        train(&request(&s, &data, &work, 120, &json!({"shDegree": 0})));
        red_minus_green(&std::fs::read(work.join("result/splat.ply")).unwrap())
    };
    paint(false, false);
    let clean = redness("clean");
    paint(true, false);
    let painted = redness("painted");
    paint(true, true);
    let masked = redness("masked");
    println!("red minus green: clean {clean:.3}, painted {painted:.3}, masked {masked:.3}");
    assert!((painted - clean).abs() > 4.0 * (masked - clean).abs(), "clean {clean}, painted {painted}, masked {masked}");
}

/// Mean of `f_dc_0 - f_dc_1` over the splats.
fn red_minus_green(ply: &[u8]) -> f64 {
    let end = ply.windows(11).position(|w| w == b"end_header\n").unwrap() + 11;
    let header = String::from_utf8_lossy(&ply[..end]).into_owned();
    let names: Vec<&str> = header.lines().filter_map(|l| l.strip_prefix("property float ")).collect();
    let at = |name| names.iter().position(|n| *n == name).unwrap() * 4;
    let (red, green) = (at("f_dc_0"), at("f_dc_1"));
    let value = |row: &[u8], i: usize| f64::from(f32::from_le_bytes(row[i..i + 4].try_into().unwrap()));
    let rows = ply[end..].chunks_exact(names.len() * 4);
    let count = rows.len() as f64;
    rows.map(|r| value(r, red) - value(r, green)).sum::<f64>() / count
}

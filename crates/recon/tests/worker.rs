//! The whole way through the worker, its launcher and the kernel's rules, driven by the same
//! supervisor the application uses. The engine is this program itself (`engine`): it speaks like
//! Brush, and the seed tells it how to misbehave. The real Brush is in `brush.rs`.

mod common;
use cfa4_ai_workers::{FailureKind, RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand, WorkerFailure};
use cfa4_recon::adapter::{BRUSH, EngineSpec};
use cfa4_recon::manifest::ReconManifest;
use cfa4_recon::ply::check_splat;
use cfa4_recon::prepare::hash;
use cfa4_recon::{confine, worker};
use common::{Temp, dataset, small_splat};
use serde_json::{Value, json};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RESULT_ID: &str = "0190a8d4-1111-7222-8333-444455556666";
const GOOD: u64 = 1;
const CRASH: u64 = 2;
const HANG: u64 = 3;
const DISK_FULL: u64 = 4;
const CUT_FILE: u64 = 5;
const SOFTWARE: u64 = 6;
const PROBE: u64 = 7;
const NO_MEMORY: u64 = 8;
const NO_RESULT: u64 = 9;
const NO_CARD: u64 = 10;
const KILLED: u64 = 11;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--total-steps") {
        return engine(&args);
    }
    if args.first().is_some_and(|a| a == "worker") {
        let sha256 = hash(&std::env::current_exe().unwrap()).unwrap().leak();
        let host = worker::Host { launcher: launcher(), engines: &[EngineSpec { sha256, ..BRUSH }] };
        return ExitCode::from(worker::serve(BufReader::new(std::io::stdin()), &mut std::io::stdout().lock(), &host));
    }
    let tests: [(&str, fn()); 9] = [
        ("wrong_requests_start_nothing", wrong_requests_start_nothing),
        ("wrong_launcher_arguments_start_nothing", wrong_launcher_arguments_start_nothing),
        ("a_dataset_becomes_a_checked_splat_file", a_dataset_becomes_a_checked_splat_file),
        ("the_engine_is_locked_in", the_engine_is_locked_in),
        ("every_failure_has_its_reason", every_failure_has_its_reason),
        ("cancel_stops_the_engine", cancel_stops_the_engine),
        ("no_engine_outlives_its_worker", no_engine_outlives_its_worker),
        ("a_restart_goes_on_from_the_saved_file", a_restart_goes_on_from_the_saved_file),
        ("a_restart_with_other_settings_is_refused", a_restart_with_other_settings_is_refused),
    ];
    // the arguments `cargo test` passes on: options and at most one name filter
    let filter = args.iter().find(|a| !a.starts_with('-')).cloned().unwrap_or_default();
    if args.iter().any(|a| a == "--list") {
        tests.iter().for_each(|(name, _)| println!("{name}: test"));
        return ExitCode::SUCCESS;
    }
    let confined = supported();
    for (i, (name, test)) in tests.into_iter().enumerate().filter(|(_, (name, _))| name.contains(&filter)) {
        if i > 1 && !confined {
            println!("test {name} ... SKIPPED: this kernel cannot confine the engine");
            continue;
        }
        test();
        println!("test {name} ... ok");
    }
    ExitCode::SUCCESS
}

// ---- the stand-in engine ----

fn engine(args: &[String]) -> ExitCode {
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let number = |name: &str| value(name).map_or(0, |v| v.parse::<u64>().unwrap());
    let (total, every, out) = (number("--total-steps"), number("--export-every"), PathBuf::from(value("--export-path").unwrap()));
    let (seed, trial) = (number("--seed"), value("--max-frames").is_some());
    let input = Path::new(&args[0]);
    std::fs::read_dir(input.join("images")).unwrap();
    if seed == NO_CARD {
        eprintln!(
            "thread 'main' panicked at runtime.rs:\nNo possible adapter available for backend. NotFound {{ x }}\nnote: run with x\nthread caused non-unwinding panic. aborting."
        );
        return ExitCode::from(101);
    }
    let kind = if seed == SOFTWARE { "Cpu" } else { "DiscreteGpu" };
    println!("[INFO] Using adapter AdapterInfo {{ name: \"Test card\", device_type: {kind}, driver: \"test\", driver_info: \"1.2\", backend: Vulkan }}");
    if seed == PROBE && trial {
        probe(input);
    }
    let width = total.to_string().len();
    let first = number("--start-iter") + 1;
    if first > 1 {
        check_splat(&input.join("init.ply")).unwrap();
    }
    for step in first..=total {
        println!("[INFO] Refine iter {step}, 3 splats.");
        if step % every != 0 && step != total {
            continue;
        }
        let last = step == total && !trial;
        let file = out.join(format!("export_{step:0width$}.ply"));
        let bytes = small_splat(3);
        match seed {
            NO_RESULT if last => {}
            DISK_FULL if last => println!("[WARN] Export at iteration {step} failed"),
            CUT_FILE if last => std::fs::write(file, &bytes[..bytes.len() - 5]).unwrap(),
            _ => std::fs::write(file, bytes).unwrap(),
        }
        if trial {
            continue;
        }
        match seed {
            CRASH => {
                eprintln!("Error: cannot read {}", input.join("images/f1.png").display());
                return ExitCode::from(1);
            }
            NO_MEMORY => {
                eprintln!("wgpu error: Out of Memory");
                return ExitCode::from(101);
            }
            KILLED => rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL).unwrap(),
            HANG => std::thread::sleep(Duration::from_secs(600)),
            _ => {}
        }
    }
    ExitCode::SUCCESS
}

/// Tries what the engine must not do; the program ends with an error when something works.
fn probe(input: &Path) {
    let private = input.ancestors().nth(2).unwrap().join("private.txt");
    assert!(std::fs::read(&private).is_err(), "a file of the user was read");
    assert!(std::fs::write(input.join("images/f1.png"), "x").is_err(), "the input was changed");
    assert!(std::fs::write(input.with_file_name("run.json"), "x").is_err(), "the job's record was changed");
    assert!(std::net::TcpStream::connect("127.0.0.1:9").is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied), "a network socket was opened");
    assert!(std::process::Command::new("/usr/bin/true").status().is_err(), "another program was started");
    assert!(std::env::vars().all(|(k, _)| k != "CARGO_MANIFEST_DIR"), "the environment was passed on");
    assert!(std::env::current_dir().unwrap().join("Cargo.toml").exists(), "Brush would look for its cache folder further up");
    std::fs::write(std::env::var("TMPDIR").unwrap() + "/x", "x").unwrap();
}

// ---- the tests ----

fn launcher() -> PathBuf {
    env!("CARGO_BIN_EXE_cfa4-recon-worker").into()
}

fn supported() -> bool {
    let access = confine::Access { dataset: "/tmp".into(), folder: "/tmp".into(), program: "/bin/true".into(), gpu_devices: vec![] };
    cfa4_sandbox::missing(&access.profile(), &cfa4_sandbox::probe()).is_empty()
}

struct Job {
    dir: Temp,
    params: Value,
    input: Value,
}

impl Job {
    fn new() -> Self {
        let dir = Temp::new();
        dataset(&dir.0.join("set"), 2, 5, "PINHOLE 60 60 32 24");
        std::fs::create_dir(dir.0.join("work")).unwrap();
        dir.write("private.txt", b"private");
        let input = json!({"resultId": RESULT_ID, "dataset": dir.0.join("set"), "workDir": dir.0.join("work"), "engine": std::env::current_exe().unwrap()});
        Self { input, params: json!({"profile": "memorySaver", "totalSteps": 60, "maxSplats": 1000, "shDegree": 0}), dir }
    }
    fn work(&self, name: &str) -> PathBuf {
        self.dir.0.join("work").join(name)
    }
    fn start() -> Worker {
        let command = WorkerCommand { program: std::env::current_exe().unwrap(), args: vec!["worker".into()], env: vec![] };
        Worker::start(&command, Timeouts::default()).unwrap()
    }
    fn request(&self, seed: u64) -> RunRequest {
        RunRequest { job_id: "job-1".into(), seed, params: self.params.clone(), input: self.input.clone() }
    }
    fn run(&self, seed: u64) -> Result<RunOutcome, WorkerFailure> {
        Self::start().run(&self.request(seed), Duration::from_secs(60), &AtomicBool::new(false), |_| {})
    }
    /// The kind and the text of the failure.
    fn fails(&self, seed: u64) -> (FailureKind, String) {
        let failure = self.run(seed).expect_err("the run should have failed");
        assert!(!self.work("result").exists(), "a failed run left a result");
        (failure.kind, failure.detail)
    }
}

/// Engines of this test that are still alive, by the folder in their command line.
fn engines(folder: &Path) -> usize {
    let folder = folder.to_string_lossy().into_owned();
    let all = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|p| std::fs::read(p.path().join("cmdline")).ok());
    all.filter(|c| String::from_utf8_lossy(c).contains(&folder)).count()
}

fn wait_for(what: &str, limit: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < limit, "{what} did not happen in time");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wrong_requests_start_nothing() {
    let cases: [(&str, fn(&mut Job)); 13] = [
        ("params", |j| j.params["lpipsLossWeight"] = json!(1)),
        ("params", |j| j.params["profile"] = json!("best")),
        ("out of range", |j| j.params["totalSteps"] = json!(0)),
        ("out of range", |j| j.params["shDegree"] = json!(4)),
        ("input", |j| j.input["dataset"] = json!(7)),
        ("id is wrong", |j| j.input["resultId"] = json!("../x")),
        ("not a graphics card", |j| j.input["gpuDevices"] = json!(["/dev/sda"])),
        ("not absolute", |j| j.input["engine"] = json!("brush_app")),
        ("the engine", |j| j.input["engine"] = json!("/no/such/engine")),
        ("in each other", |j| j.input["dataset"] = j.input["workDir"].clone()),
        ("other files", |j| std::fs::write(j.work("mine.txt"), "x").unwrap()),
        ("finished result", |j| std::fs::create_dir(j.work("result")).unwrap()),
        ("no earlier run", |j| j.params["restartFromSaved"] = json!(true)),
    ];
    for (why, spoil) in cases {
        let mut job = Job::new();
        spoil(&mut job);
        let failure = job.run(GOOD).expect_err(why);
        assert!(failure.kind == FailureKind::InvalidRequest && failure.detail.contains(why), "expected {why:?}, got {failure:?}");
        assert!(!job.work("engine").exists());
    }
    // what the job runner adds must agree with the engine that would run
    let mut job = Job::new();
    job.input["modelSha256"] = json!("0".repeat(64));
    let (kind, why) = job.fails(GOOD);
    assert!(kind == FailureKind::ModelIntegrity && why.contains("changed after the job was recorded"), "{why}");
    let mut job = Job::new();
    job.input["licenseAccepted"] = json!(false);
    assert_eq!(job.fails(GOOD).0, FailureKind::LicenseMissing);
    assert!(!job.work("engine").exists());
    let mut job = Job::new();
    job.input["engine"] = json!("/usr/bin/true");
    let (kind, why) = job.fails(GOOD);
    assert!(kind == FailureKind::ModelIntegrity && why.contains("not a version CFA4 knows"), "{why}");
}

fn wrong_launcher_arguments_start_nothing() {
    for args in [vec!["1"], vec!["1", "/a", "/b", "/bin/true"], vec!["1", "/a", "/b", "/bin/true", "--"]] {
        let out = std::process::Command::new(launcher()).arg(confine::CONFINE_ARG).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(78), "{args:?}");
    }
}

fn a_dataset_becomes_a_checked_splat_file() {
    let mut job = Job::new();
    // as the job runner sends it
    job.input["modelSha256"] = json!(cfa4_recon::prepare::hash(&std::env::current_exe().unwrap()).unwrap());
    job.input["licenseAccepted"] = json!(true);
    let mut seen = Vec::new();
    let outcome = Job::start().run(&job.request(GOOD), Duration::from_secs(60), &AtomicBool::new(false), |p| seen.push(p)).unwrap();
    let RunOutcome::Done(out) = outcome else { panic!("{outcome:?}") };
    assert_eq!((&out["splats"], &out["restartedFromStep"]), (&json!(3), &Value::Null));
    let result = job.work("result");
    assert_eq!(out["resultDir"], json!(result.canonicalize().unwrap()));
    let splat = check_splat(&result.join("splat.ply")).unwrap();
    let m = ReconManifest::read(&result).unwrap();
    assert_eq!(m.outputs[0].artifact, splat.artifact);
    assert_eq!((m.engine.device.as_str(), m.engine.driver.as_deref()), ("Test card", Some("test 1.2")));
    assert_eq!((m.job_id.as_str(), m.seed, m.sources.len(), m.cameras.len()), ("job-1", GOOD, 2, 2));
    assert_eq!(m.profile.settings["total-steps"], "60");
    assert!(m.measured.peak_vram_bytes.is_none(), "what was not measured is absent");
    assert!(!String::from_utf8(m.to_json().unwrap()).unwrap().contains("/work/"), "no folder of the user is in the manifest");
    assert!(seen.is_sorted() && seen.last() == Some(&1000), "{seen:?}");
    assert!(!job.work("engine").exists() && !job.work("input").exists(), "only the result stays");
}

fn the_engine_is_locked_in() {
    let job = Job::new();
    let outcome = job.run(PROBE);
    assert!(matches!(outcome, Ok(RunOutcome::Done(_))), "{outcome:?}");
}

fn every_failure_has_its_reason() {
    for (seed, kind, why) in [
        (CRASH, FailureKind::WorkerCrash, "cannot read …/images"),
        (DISK_FULL, FailureKind::InvalidRequest, "could not write its file (step 60)"),
        (CUT_FILE, FailureKind::WorkerCrash, "is damaged"),
        (NO_RESULT, FailureKind::WorkerCrash, "without a result"),
        (SOFTWARE, FailureKind::InvalidRequest, "no usable graphics card"),
        (NO_CARD, FailureKind::InvalidRequest, "no Vulkan graphics card"),
        (NO_MEMORY, FailureKind::OutOfMemory, "ran out of memory"),
        (KILLED, FailureKind::OutOfMemory, "ran out of memory"),
    ] {
        let job = Job::new();
        let found = job.fails(seed);
        assert!(found.0 == kind && found.1.contains(why), "expected {kind:?} {why:?}, got {found:?}");
        assert_eq!(engines(&job.work("engine")), 0);
    }
    // more than any test disk has
    let mut job = Job::new();
    (job.params["maxSplats"], job.params["shDegree"]) = (json!(20_000_000), json!(3));
    let free = rustix::fs::statvfs(&job.dir.0).unwrap();
    if free.f_bavail * free.f_frsize < 14 << 30 {
        assert!(job.fails(GOOD).1.contains("not enough free space"));
    }
}

fn cancel_stops_the_engine() {
    let job = Job::new();
    let cancel = AtomicBool::new(false);
    let mut worker = Job::start();
    let took = std::thread::scope(|s| {
        let asked = s.spawn(|| {
            wait_for("the first saved file", Duration::from_secs(30), || job.work("engine/out/export_10.ply").exists());
            cancel.store(true, Ordering::SeqCst);
            Instant::now()
        });
        let outcome = worker.run(&job.request(HANG), Duration::from_secs(60), &cancel, |_| {}).unwrap();
        assert!(matches!(outcome, RunOutcome::Cancelled), "{outcome:?}");
        asked.join().unwrap().elapsed()
    });
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(engines(&job.work("engine")), 0);
    assert!(!job.work("result").exists() && worker.is_alive());
    // the same worker and the same folder serve the next run
    let next = worker.run(&job.request(GOOD), Duration::from_secs(60), &AtomicBool::new(false), |_| {});
    assert!(matches!(next, Ok(RunOutcome::Done(_))), "{next:?}");
}

fn no_engine_outlives_its_worker() {
    let job = Job::new();
    let mut worker = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("worker")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let line = json!({"type": "run", "jobId": "job-1", "seed": HANG, "params": job.params, "input": job.input});
    writeln!(worker.stdin.as_mut().unwrap(), "{line}").unwrap();
    wait_for("the training", Duration::from_secs(30), || job.work("engine/out/export_10.ply").exists());
    assert_eq!(engines(&job.work("engine")), 1);
    worker.kill().unwrap();
    worker.wait().unwrap();
    wait_for("the engine's end", Duration::from_secs(10), || engines(&job.work("engine")) == 0);
}

fn a_restart_goes_on_from_the_saved_file() {
    let mut job = Job::new();
    // same seed for both runs: the restart needs the same settings, so only the first one is broken
    job.fails(CRASH);
    assert!(job.work("engine/out/export_10.ply").exists());
    // a cut-off later file is passed over
    std::fs::write(job.work("engine/out/export_20.ply"), "ply").unwrap();
    job.params["restartFromSaved"] = json!(true);
    let record = std::fs::read_to_string(job.work("run.json")).unwrap().replace("\"seed\": \"2\"", "\"seed\": \"1\"");
    std::fs::write(job.work("run.json"), record).unwrap();
    let outcome = job.run(GOOD).unwrap();
    let RunOutcome::Done(out) = outcome else { panic!("{outcome:?}") };
    assert_eq!(out["restartedFromStep"], json!(10));
    let m = ReconManifest::read(&job.work("result")).unwrap();
    assert_eq!(m.profile.settings["start-iter"], "10");
    assert!(m.limitations.iter().any(|l| l.contains("saved at step 10")), "{:?}", m.limitations);
}

fn a_restart_with_other_settings_is_refused() {
    let mut job = Job::new();
    job.fails(CRASH);
    job.params["restartFromSaved"] = json!(true);
    job.params["totalSteps"] = json!(61);
    assert!(job.fails(CRASH).1.contains("other images, settings"));
    // the refusal lost nothing: with the right settings the file is still used
    job.params["totalSteps"] = json!(60);
    assert!(job.fails(CRASH).1.contains("cannot read"));
    // a damaged file alone is no starting point
    let job = Job { params: json!({"profile": "memorySaver", "totalSteps": 60, "maxSplats": 1000, "shDegree": 0, "restartFromSaved": true}), ..job };
    for name in ["engine/out", "saved"] {
        for file in std::fs::read_dir(job.work(name)).into_iter().flatten().flatten() {
            std::fs::write(file.path(), "ply\nbroken").unwrap();
        }
    }
    assert!(job.fails(GOOD).1.contains("no usable splat file"));
}

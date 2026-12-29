use std::{fs, path::PathBuf, time::Duration};

use crate::*;

fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-ai-rt-api-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn base_request(input: InferenceInput) -> InferenceRequest {
    InferenceRequest {
        job_id: "j".into(),
        model_id: "m".into(),
        task: InferenceTask::TextGeneration,
        input,
        options: InferenceOptions {
            max_output_tokens: Some(8),
            temperature: Some(1.0),
            top_p: Some(1.0),
            seed: None,
            stop_sequences: vec![],
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::CpuOnly,
        resource_policy: ResourcePolicy::Balanced,
        deadline_ms: None,
        trace_id: "t".into(),
    }
}

fn text(p: &str) -> InferenceInput {
    InferenceInput::Text { prompt: p.into() }
}

#[test]
fn runtime_state_machine_follows_the_plan() {
    use RuntimeState as S;
    let ok = [
        (S::NotInstalled, S::Disabled),
        (S::Disabled, S::Starting),
        (S::Starting, S::Ready),
        (S::Starting, S::Failed { code: "c".into(), message: "m".into() }),
        (S::Ready, S::Degraded { reason: "r".into() }),
        (S::Degraded { reason: "r".into() }, S::Ready),
        (S::Degraded { reason: "r".into() }, S::Starting),
        (S::Ready, S::Stopping),
        (S::Stopping, S::Stopped),
        (S::Failed { code: "c".into(), message: "m".into() }, S::Starting),
    ];
    for (a, b) in ok {
        assert!(a.transition(b.clone()).is_ok(), "{a:?} -> {b:?}");
    }
    let bad = [
        (S::Disabled, S::Ready),
        (S::Starting, S::Stopped),
        (S::Failed { code: "c".into(), message: "m".into() }, S::Ready),
        (S::Ready, S::Starting),
        (S::NotInstalled, S::Starting),
    ];
    for (a, b) in bad {
        assert!(a.transition(b.clone()).is_err(), "{a:?} -> {b:?}");
    }
}

#[test]
fn model_state_machine_blocks_inference_until_resident() {
    use ModelState as M;
    let mut s = M::Unknown;
    for next in [M::Registered, M::Assessing, M::Ready, M::Loading, M::Resident] {
        assert!(!s.inference_allowed());
        s = s.transition(next).unwrap();
    }
    assert!(s.inference_allowed());
    assert!(M::Registered.transition(M::Resident).is_err());
    assert!(M::Ready.transition(M::Resident).is_err());
    assert!(M::Resident.transition(M::HashMismatch).is_ok());
    assert!(M::HashMismatch.transition(M::Ready).is_err());
    assert!(M::HashMismatch.transition(M::Assessing).is_ok());
    assert!(M::Assessing.transition(M::LicensePending).is_ok());
    assert!(M::Unknown.transition(M::Ready).is_err());
}

#[test]
fn job_state_machine() {
    use JobState as J;
    let path = [J::Created, J::Validating, J::Queued, J::ResourceAdmission, J::LoadingModel, J::Running, J::Streaming, J::Finalizing, J::Completed];
    for w in path.windows(2) {
        assert!(w[0].transition(w[1]).is_ok(), "{:?}", w);
    }
    assert!(J::Completed.is_terminal() && J::Cancelled.is_terminal() && J::Failed.is_terminal());
    for t in [J::Created, J::Queued, J::Running, J::Completed, J::Failed, J::Cancelled] {
        assert!(J::Completed.transition(t).is_err());
    }
    assert!(J::Running.transition(J::Queued).is_err());
    assert!(J::RuntimeFault.transition(J::Recovering).is_ok());
    assert!(J::Recovering.transition(J::Queued).is_ok());
    assert!(J::Created.transition(J::Running).is_err());
    assert!(J::Running.is_in_flight() && !J::Queued.is_in_flight());
}

#[test]
fn retry_classes_match_the_plan() {
    use RuntimeError as E;
    for e in [
        E::InvalidRequest("x".into()),
        E::ModelIntegrity("x".into()),
        E::LicenseRequired("x".into()),
        E::ResourceRejected("x".into()),
        E::SecurityRejected("x".into()),
        E::AdapterIncompatible("x".into()),
    ] {
        assert_eq!(e.retry_class(), RetryClass::Never);
        assert!(!e.auto_retry_allowed(true));
    }
    assert!(E::Timeout.auto_retry_allowed(true));
    assert!(!E::Timeout.auto_retry_allowed(false));
    assert_eq!(E::EngineCrashed("x".into()).retry_class(), RetryClass::JobManagerPolicy);
    assert!(!E::EngineCrashed("x".into()).auto_retry_allowed(true));
}

#[test]
fn request_validation_rejects_hostile_numbers() {
    let l = RequestLimits::default();
    let a = PathAllowlist::default();
    assert!(base_request(text("hi")).validate(&l, &a).is_ok());

    let mut r = base_request(text("hi"));
    r.options.temperature = Some(f32::NAN);
    assert!(r.validate(&l, &a).is_err());
    r.options.temperature = Some(3.0);
    assert!(r.validate(&l, &a).is_err());
    r.options.temperature = Some(1.0);
    r.options.top_p = Some(0.0);
    assert!(r.validate(&l, &a).is_err());
    r.options.top_p = Some(f32::INFINITY);
    assert!(r.validate(&l, &a).is_err());
    r.options.top_p = None;
    r.options.max_output_tokens = Some(0);
    assert!(r.validate(&l, &a).is_err());
    r.options.max_output_tokens = Some(u32::MAX);
    assert!(r.validate(&l, &a).is_err());
    r.options.max_output_tokens = None;
    r.deadline_ms = Some(0);
    assert!(r.validate(&l, &a).is_err());
    r.deadline_ms = None;
    r.options.stop_sequences = vec![String::new()];
    assert!(r.validate(&l, &a).is_err());

    assert!(base_request(text("")).validate(&l, &a).is_err());
    let big = "x".repeat(l.max_prompt_bytes + 1);
    assert!(base_request(text(&big)).validate(&l, &a).is_err());
    let mut r = base_request(text("hi"));
    r.job_id = "a\nb".into();
    assert!(r.validate(&l, &a).is_err());
    r.job_id = "j".repeat(l.max_id_bytes + 1);
    assert!(r.validate(&l, &a).is_err());

    let chat = InferenceInput::Chat { messages: vec![ChatMessage { role: "root".into(), content: "x".into() }] };
    assert!(base_request(chat).validate(&l, &a).is_err());
    let mut r = base_request(InferenceInput::Chat { messages: vec![] });
    r.task = InferenceTask::ChatCompletion;
    assert!(r.validate(&l, &a).is_err());
    let mut r = base_request(text("x"));
    r.task = InferenceTask::ChatCompletion; // task/input mismatch
    assert!(r.validate(&l, &a).is_err());
    let mut r = base_request(text("x"));
    r.resource_policy = ResourcePolicy::Strict { max_ram_bytes: 0, max_vram_bytes: 0 };
    assert!(r.validate(&l, &a).is_err());
}

#[test]
fn local_file_input_is_confined_to_the_allowlist() {
    let root = tmp("allow");
    let inside = root.join("a.txt");
    fs::write(&inside, b"x").unwrap();
    let outside_dir = tmp("outside");
    let outside = outside_dir.join("b.txt");
    fs::write(&outside, b"x").unwrap();
    let l = RequestLimits::default();
    let allow = PathAllowlist::new([root.clone()]).unwrap();
    let files = |paths: Vec<PathBuf>| InferenceInput::LocalFiles { paths, instruction: "i".into() };
    let base_request = |input| {
        let mut r = super::tests::base_request(input);
        r.task = InferenceTask::ImageUnderstanding;
        r
    };

    assert!(base_request(files(vec![inside.clone()])).validate(&l, &allow).is_ok());
    assert!(matches!(base_request(files(vec![outside.clone()])).validate(&l, &allow), Err(RuntimeError::SecurityRejected(_))));
    // Traversal is refused even though the target exists.
    let traversal = root.join("..").join(outside_dir.file_name().unwrap()).join("b.txt");
    assert!(base_request(files(vec![traversal])).validate(&l, &allow).is_err());
    // Relative path, empty list, and no allowlist at all.
    assert!(base_request(files(vec![PathBuf::from("a.txt")])).validate(&l, &allow).is_err());
    assert!(base_request(files(vec![])).validate(&l, &allow).is_err());
    assert!(base_request(files(vec![inside.clone()])).validate(&l, &PathAllowlist::default()).is_err());
    // A symlink inside the root that points outside is refused.
    let link = root.join("link.txt");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    assert!(base_request(files(vec![link])).validate(&l, &allow).is_err());
}

fn manifest(path: PathBuf, size: u64, sha: Option<String>) -> ModelManifest {
    ModelManifest {
        id: "m".into(),
        display_name: "M".into(),
        local_path: path,
        format: "gguf".into(),
        file_size_bytes: size,
        sha256: sha,
        source_uri: Some("https://example.invalid/never-fetched".into()),
        model_license: Some("apache-2.0".into()),
        accepted_license: true,
        user_installed: true,
        runtime_compatibility: vec![],
        task_capabilities: vec![],
    }
}

#[test]
fn registration_and_ready_preconditions() {
    let d = tmp("model");
    let f = d.join("m.gguf");
    fs::write(&f, b"abc").unwrap();
    // SHA-256("abc")
    let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_string();

    let m = manifest(f.clone(), 3, Some(good.clone()));
    assert!(validate_registration(&m).is_ok());
    assert_eq!(sha256_file(&f).unwrap(), good);
    assert!(check_ready_preconditions(&m).is_ok());

    // Hash mismatch, size mismatch, missing file, licence not accepted.
    let mut bad = m.clone();
    bad.sha256 = Some("0".repeat(64));
    assert!(matches!(check_ready_preconditions(&bad), Err(RuntimeError::ModelIntegrity(_))));
    let mut bad = m.clone();
    bad.file_size_bytes = 4;
    assert!(matches!(check_ready_preconditions(&bad), Err(RuntimeError::ModelIntegrity(_))));
    let mut bad = m.clone();
    bad.accepted_license = false;
    assert!(matches!(check_ready_preconditions(&bad), Err(RuntimeError::LicenseRequired(_))));
    let mut bad = m.clone();
    bad.model_license = None;
    assert!(matches!(check_ready_preconditions(&bad), Err(RuntimeError::LicenseRequired(_))));
    let mut missing = m.clone();
    missing.local_path = d.join("nope.gguf");
    assert!(matches!(validate_registration(&missing), Err(RuntimeError::ModelIntegrity(_))));
    assert!(matches!(check_ready_preconditions(&missing), Err(RuntimeError::ModelIntegrity(_))));

    // Not user-installed, relative path, '..', malformed hash, directory.
    let mut bad = m.clone();
    bad.user_installed = false;
    assert!(validate_registration(&bad).is_err());
    let mut bad = m.clone();
    bad.local_path = PathBuf::from("m.gguf");
    assert!(validate_registration(&bad).is_err());
    let mut bad = m.clone();
    bad.local_path = d.join("..").join("m.gguf");
    assert!(validate_registration(&bad).is_err());
    let mut bad = m.clone();
    bad.sha256 = Some("xyz".into());
    assert!(validate_registration(&bad).is_err());
    let mut bad = m;
    bad.local_path = d;
    assert!(validate_registration(&bad).is_err());
}

#[test]
fn runtime_config_invariants() {
    let ok = RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu, BackendKind::Vulkan],
        default_device: None,
        max_parallel_jobs: 2,
        max_resident_models: 1,
        memory_reserve_percent: 15,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(30),
        shutdown_timeout: Duration::from_secs(10),
    };
    assert!(ok.validate().is_ok());
    for f in [
        (|c: &mut RuntimeConfig| c.local_only = false) as fn(&mut RuntimeConfig),
        |c| c.max_parallel_jobs = 0,
        |c| c.max_resident_models = 0,
        |c| c.memory_reserve_percent = 100,
        |c| c.startup_timeout = Duration::ZERO,
        |c| c.allowed_backends = vec![BackendKind::Metal],
    ] {
        let mut c = ok.clone();
        f(&mut c);
        assert!(c.validate().is_err());
    }
}

#[test]
fn types_round_trip_through_json() {
    let r = base_request(text("hi"));
    let j = serde_json::to_string(&r).unwrap();
    assert_eq!(serde_json::from_str::<InferenceRequest>(&j).unwrap(), r);
    let s = RuntimeState::Failed { code: "c".into(), message: "m".into() };
    let j = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<RuntimeState>(&j).unwrap(), s);
}

#[test]
fn backend_kind_rocm_round_trips_and_old_json_still_loads() {
    let j = serde_json::to_string(&BackendKind::Rocm).unwrap();
    assert_eq!(serde_json::from_str::<BackendKind>(&j).unwrap(), BackendKind::Rocm);
    assert_eq!(serde_json::from_str::<BackendKind>("\"Cuda\"").unwrap(), BackendKind::Cuda);
    assert_eq!(serde_json::from_str::<BackendKind>("\"Cpu\"").unwrap(), BackendKind::Cpu);
}

#[test]
fn audio_tasks_round_trip_and_legacy_audio_tasks_remain() {
    for task in [
        InferenceTask::AudioTts,
        InferenceTask::AudioVad,
        InferenceTask::AudioAlign,
        InferenceTask::VoiceDesign,
        InferenceTask::AudioSfxGen,
        InferenceTask::AudioTranscription,
        InferenceTask::AudioGeneration,
    ] {
        let j = serde_json::to_string(&task).unwrap();
        assert_eq!(serde_json::from_str::<InferenceTask>(&j).unwrap(), task);
        assert!(task.is_audio());
        assert!(!task.capability_id().is_empty());
    }
    assert_eq!(InferenceTask::AudioTts.capability_id(), "tts");
    assert_eq!(InferenceTask::VoiceDesign.capability_id(), "voice_design");
    assert!(!InferenceTask::TextGeneration.is_audio());
}

#[test]
fn audio_task_input_matching() {
    let l = RequestLimits::default();
    let a = PathAllowlist::default();
    let mut r = base_request(text("hello"));
    r.task = InferenceTask::AudioTts;
    assert!(r.validate(&l, &a).is_ok());
    r.task = InferenceTask::VoiceDesign;
    assert!(r.validate(&l, &a).is_ok());
    r.task = InferenceTask::AudioSfxGen;
    assert!(r.validate(&l, &a).is_ok());
    r.task = InferenceTask::AudioVad;
    assert!(r.validate(&l, &a).is_ok());
    r.input = InferenceInput::Chat { messages: vec![ChatMessage { role: "user".into(), content: "x".into() }] };
    r.task = InferenceTask::AudioTts;
    assert!(r.validate(&l, &a).is_err());
}

#[test]
fn runtime_metrics_unknown_stays_none_and_round_trips() {
    let unknown = RuntimeMetrics::default();
    assert!(
        unknown.model_load_ms.is_none()
            && unknown.compile_ms.is_none()
            && unknown.vram_bytes.is_none()
            && unknown.ram_bytes.is_none()
            && unknown.npu_bytes.is_none()
    );
    assert!(unknown.cpu_percent.is_none() && unknown.gpu_percent.is_none() && unknown.tokens_per_s.is_none() && unknown.frames_per_s.is_none());
    assert!(unknown.audio_latency_ms.is_none() && unknown.queue_wait_ms.is_none() && unknown.error_rate.is_none());
    assert_eq!(unknown.restarts, 0, "a count is zero, not unknown");
    let measured = RuntimeMetrics {
        model_load_ms: Some(120),
        compile_ms: Some(900),
        vram_bytes: Some(4 << 30),
        ram_bytes: Some(1 << 30),
        npu_bytes: None,
        cpu_percent: Some(12.5),
        gpu_percent: Some(80.0),
        tokens_per_s: Some(42.5),
        frames_per_s: None,
        audio_latency_ms: Some(35),
        queue_wait_ms: Some(5),
        error_rate: Some(0.01),
        restarts: 2,
    };
    let j = serde_json::to_string(&measured).unwrap();
    assert_eq!(serde_json::from_str::<RuntimeMetrics>(&j).unwrap(), measured);
    // an older payload without the new fields still loads: unknown stays unknown
    let old = serde_json::from_str::<RuntimeMetrics>("{\"restarts\":1}").unwrap();
    assert_eq!(old, RuntimeMetrics { restarts: 1, ..RuntimeMetrics::default() });
}

#[tokio::test]
async fn the_mock_metrics_answer_has_no_guessed_value() {
    use crate::mock::{MockRuntime, StreamScript};
    let mock = MockRuntime::new(StreamScript::Complete);
    assert_eq!(mock.metrics().await.unwrap(), RuntimeMetrics::default());
}

#[test]
fn capability_descriptor_round_trips() {
    let d = CapabilityDescriptor {
        task: InferenceTask::AudioTts,
        languages: vec!["hu".into(), "en".into()],
        backends: vec![BackendKind::Cuda, BackendKind::Rocm, BackendKind::Vulkan, BackendKind::Cpu],
        estimated_vram_bytes: Some(4 << 30),
        estimated_ram_bytes: Some(8 << 30),
        streaming: false,
        license_class: "user-supplied".into(),
    };
    let j = serde_json::to_string(&d).unwrap();
    assert_eq!(serde_json::from_str::<CapabilityDescriptor>(&j).unwrap(), d);
}

#[test]
fn an_execution_report_never_hides_a_device_change() {
    let mut report = ExecutionReport::new("onnx", "m");
    assert!(report.validate().is_ok() && report.inference_ms.is_none() && report.compile_ms.is_none());
    report.device_requested = Some(DevicePreference::Specific("gpu:0".into()));
    report.device_used = Some("cpu".into());
    assert!(report.validate().is_err(), "a silent fallback is refused");
    report.fallback = Some(Fallback { from: "gpu:0".into(), to: "cpu".into(), reason: " ".into() });
    assert!(report.validate().is_err(), "a fallback needs a reason");
    report.fallback = Some(Fallback { from: "gpu:0".into(), to: "cpu".into(), reason: "not enough memory".into() });
    report.compatibility = Some(CompatibilityResult::Experimental);
    report.error_code = Some(RuntimeError::Timeout.code().into());
    assert!(report.validate().is_ok());
    let json = serde_json::to_string(&report).unwrap();
    assert_eq!(serde_json::from_str::<ExecutionReport>(&json).unwrap(), report);
}

use cfa4_ai_jobs::class::*;
use cfa4_tasks::{Class, Priority, StartMode};
use serde_json::json;

const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn spec(class: JobClass) -> JobProfile {
    JobProfile {
        capability: "audio.align.en".into(),
        implementation: "w2v2-onnx".into(),
        class,
        seed: 7,
        params: json!({"b": 1, "a": {"y": 2, "x": [1, 2]}}),
        model_sha256: H1.into(),
        input_sha256: H2.into(),
        ram_bytes: 1 << 30,
        cpu_milli: 2000,
        vram_bytes: Some(2 << 30),
        vendor: None,
    }
}

const ALL: [JobPhase; 8] = [
    JobPhase::Pending,
    JobPhase::PreparingModel,
    JobPhase::Loading,
    JobPhase::Running,
    JobPhase::Finishing,
    JobPhase::Succeeded,
    JobPhase::Failed,
    JobPhase::Cancelled,
];

#[test]
fn class_maps_to_queue_class() {
    assert_eq!(JobClass::Preview.task_class(), Class::Interactive);
    assert_eq!(JobClass::Background.task_class(), Class::Background);
    assert_eq!(JobClass::Final.task_class(), Class::FinalRender);
    assert!(JobClass::Final.reproducible() && !JobClass::Preview.reproducible());
    let t = spec(JobClass::Preview).new_task("t1", StartMode::Now).unwrap();
    assert_eq!(t.priority, Priority::High);
    assert!(!t.resumable);
    assert_eq!(t.batch_key.as_deref(), Some(H1));
    assert_eq!(t.request.gpu.map(|g| g.vram_bytes), Some(2 << 30));
}

#[test]
fn cache_key_is_stable_and_covers_everything() {
    let base = spec(JobClass::Final).cache_key().unwrap();
    // key order in params does not matter
    let mut reordered = spec(JobClass::Final);
    reordered.params = json!({"a": {"x": [1, 2], "y": 2}, "b": 1});
    assert_eq!(reordered.cache_key().unwrap(), base);
    // a preview never shares a key with a final
    assert_ne!(spec(JobClass::Preview).cache_key().unwrap(), base);
    assert_ne!(spec(JobClass::Background).cache_key().unwrap(), base);
    let mut s = spec(JobClass::Final);
    s.seed = 8;
    assert_ne!(s.cache_key().unwrap(), base);
    let mut s = spec(JobClass::Final);
    s.params = json!({"b": 2});
    assert_ne!(s.cache_key().unwrap(), base);
    let mut s = spec(JobClass::Final);
    s.model_sha256 = H2.into();
    assert_ne!(s.cache_key().unwrap(), base);
    let mut s = spec(JobClass::Final);
    s.input_sha256 = H1.into();
    assert_ne!(s.cache_key().unwrap(), base);
    // field boundaries are length-prefixed: moving text between fields changes the key
    let mut a = spec(JobClass::Final);
    a.capability = "ab".into();
    a.implementation = "c".into();
    let mut b = spec(JobClass::Final);
    b.capability = "a".into();
    b.implementation = "bc".into();
    assert_ne!(a.cache_key().unwrap(), b.cache_key().unwrap());
}

#[test]
fn hostile_specs_are_refused() {
    let bad = |f: &dyn Fn(&mut JobProfile)| {
        let mut s = spec(JobClass::Final);
        f(&mut s);
        assert!(matches!(s.validate(), Err(ClassError::Invalid(_))));
        assert!(s.cache_key().is_err());
        assert!(s.new_task("t", StartMode::Now).is_err());
    };
    bad(&|s| s.capability.clear());
    bad(&|s| s.capability = "x".repeat(MAX_TEXT + 1));
    bad(&|s| s.implementation = "a\nb".into());
    bad(&|s| s.model_sha256 = "ABC".into());
    bad(&|s| s.input_sha256 = "A".repeat(64));
    bad(&|s| s.params = json!(null));
    bad(&|s| s.params = json!([1]));
    bad(&|s| s.ram_bytes = 0);
    bad(&|s| s.cpu_milli = 0);
    bad(&|s| s.vram_bytes = Some(0));
    bad(&|s| s.params = json!({"big": "x".repeat(MAX_PARAMS_BYTES)}));
    let mut deep = json!(1);
    for _ in 0..(MAX_PARAMS_DEPTH + 2) {
        deep = json!({ "k": deep });
    }
    bad(&|s| s.params = deep.clone());
    assert!(spec(JobClass::Final).new_task("", StartMode::Now).is_err());
}

#[test]
fn phase_table_is_exactly_the_documented_one() {
    let allowed = [
        (JobPhase::Pending, JobPhase::PreparingModel),
        (JobPhase::Pending, JobPhase::Cancelled),
        (JobPhase::Pending, JobPhase::Failed),
        (JobPhase::PreparingModel, JobPhase::Loading),
        (JobPhase::PreparingModel, JobPhase::Failed),
        (JobPhase::PreparingModel, JobPhase::Cancelled),
        (JobPhase::Loading, JobPhase::Running),
        (JobPhase::Loading, JobPhase::Failed),
        (JobPhase::Loading, JobPhase::Cancelled),
        (JobPhase::Running, JobPhase::Finishing),
        (JobPhase::Running, JobPhase::Failed),
        (JobPhase::Running, JobPhase::Cancelled),
        (JobPhase::Finishing, JobPhase::Succeeded),
        (JobPhase::Finishing, JobPhase::Failed),
        (JobPhase::Finishing, JobPhase::Cancelled),
    ];
    for from in ALL {
        for to in ALL {
            assert_eq!(from.can_follow(to), allowed.contains(&(from, to)), "{from:?} -> {to:?}");
        }
    }
}

#[test]
fn job_walks_all_phases_and_history_is_bounded() {
    let mut j = PhaseLog::new("t1", spec(JobClass::Final)).unwrap();
    for (i, p) in [JobPhase::PreparingModel, JobPhase::Loading, JobPhase::Running, JobPhase::Finishing, JobPhase::Succeeded].into_iter().enumerate() {
        j.advance(p, 100 + i as u64, None).unwrap();
    }
    assert_eq!(j.history.len(), 5);
    assert!(j.phase.is_terminal());
    assert!(matches!(j.advance(JobPhase::Running, 1, None), Err(ClassError::BadTransition { .. })));
    assert!(!j.may_retry());

    let mut j = PhaseLog::new("t2", spec(JobClass::Background)).unwrap();
    for n in 0..200u64 {
        j.advance(JobPhase::Failed, n, Some(FailureKind::WorkerCrash)).unwrap();
        if j.may_retry() {
            j.retry(n).unwrap();
        } else {
            break;
        }
    }
    assert!(j.history.len() <= MAX_HISTORY);
}

#[test]
fn failure_needs_a_kind_and_retry_policy_is_strict() {
    let mut j = PhaseLog::new("t", spec(JobClass::Final)).unwrap();
    assert!(j.advance(JobPhase::Failed, 1, None).is_err());
    assert_eq!(j.phase, JobPhase::Pending);
    j.advance(JobPhase::Failed, 1, Some(FailureKind::ModelIntegrity)).unwrap();
    assert!(!j.may_retry());
    assert!(j.retry(2).is_err());
    for k in [FailureKind::OutOfMemory, FailureKind::LicenseMissing, FailureKind::SecurityRejected, FailureKind::InvalidRequest] {
        assert!(!k.retryable(), "{k:?}");
    }
    for k in [FailureKind::WorkerCrash, FailureKind::Timeout, FailureKind::DatabaseUnavailable] {
        assert!(k.retryable(), "{k:?}");
    }
    // a crash is retried at most MAX_ATTEMPTS - 1 times
    let mut j = PhaseLog::new("t", spec(JobClass::Final)).unwrap();
    let mut retries = 0;
    loop {
        j.advance(JobPhase::Failed, 0, Some(FailureKind::WorkerCrash)).unwrap();
        if !j.may_retry() {
            break;
        }
        j.retry(0).unwrap();
        retries += 1;
    }
    assert_eq!(retries, MAX_ATTEMPTS - 1);
}

#[test]
fn serde_round_trip() {
    let j = PhaseLog::new("t", spec(JobClass::Preview)).unwrap();
    let s = serde_json::to_string(&j).unwrap();
    assert_eq!(serde_json::from_str::<PhaseLog>(&s).unwrap(), j);
}

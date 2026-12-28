use cfa4_ai_jobs::AiJobSpec;
use cfa4_workforce::{AiJobDelegationPort, DelegatedAiJobRequest, DelegationStatus, WorkforceError, sha256_hex};
use cfa4_workforce_ai::ai_job::{AiJobDelegation, AiJobSink, JobExtras, SinkOutcome, spec_for};

#[derive(Default)]
struct Sink {
    submitted: Vec<(AiJobSpec, JobExtras)>,
    answer: Option<SinkOutcome>,
}

impl AiJobSink for Sink {
    fn submit(&mut self, spec: AiJobSpec, extras: JobExtras) -> SinkOutcome {
        self.submitted.push((spec, extras));
        self.answer.clone().unwrap_or(SinkOutcome::Accepted)
    }
}

fn request(key: &str) -> DelegatedAiJobRequest {
    DelegatedAiJobRequest {
        workplan_id: "wp-1".into(),
        step_id: "align".into(),
        graph_digest: sha256_hex(b"graph"),
        idempotency_key: sha256_hex(key.as_bytes()),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        selected_candidate_id: "cand-1".into(),
        decision_digest: sha256_hex(b"decision"),
        payload_ref: "ref-align".into(),
        agent_manifest_id: "assistant".into(),
        handoff_depth: 1,
        human_only: false,
        capability: "audio.align.en".into(),
        implementation: "align-wav2vec2".into(),
        job_class: Some("background".into()),
        seed: Some(7),
        device: Some(1),
        language: Some("en".into()),
    }
}

#[test]
fn the_spec_carries_the_decision_in_route_decision_and_a_derived_task_id() {
    let r = request("k1");
    let spec = spec_for(&r).expect("spec");
    assert_eq!((spec.capability.as_str(), spec.implementation.as_str()), ("audio.align.en", "align-wav2vec2"));
    assert_eq!(spec.route_decision["decisionDigest"], r.decision_digest);
    assert!(AiJobSpec::parse_task_id(&spec.task_id).is_some());
    assert!(spec.task_id.starts_with("wf-"));
    assert_eq!(spec_for(&r).expect("again").task_id, spec.task_id, "the same request names the same job");
    assert_ne!(spec_for(&request("k2")).expect("other").task_id, spec.task_id);
}

#[test]
fn class_seed_device_and_language_reach_the_sink_unchanged() {
    let mut port = AiJobDelegation::new(Sink::default());
    let ack = port.submit_ai_job(&request("k1")).expect("ack");
    assert_eq!(ack.status, DelegationStatus::Accepted);
    let (_, extras) = &port.sink().submitted[0];
    assert_eq!((extras.job_class.as_deref(), extras.seed, extras.device, extras.language.as_deref()), (Some("background"), Some(7), Some(1), Some("en")));
}

#[test]
fn a_repeated_key_is_acknowledged_but_never_submitted_twice() {
    let mut port = AiJobDelegation::new(Sink::default());
    port.submit_ai_job(&request("k1")).expect("first");
    let again = port.submit_ai_job(&request("k1")).expect("second");
    assert_eq!(again.status, DelegationStatus::Accepted);
    assert_eq!(port.sink().submitted.len(), 1);
}

#[test]
fn waiting_and_rejection_are_passed_on_and_a_rejection_is_not_remembered() {
    let mut port = AiJobDelegation::new(Sink { answer: Some(SinkOutcome::Waiting { reason: "gpu busy".into() }), ..Sink::default() });
    let waiting = port.submit_ai_job(&request("k1")).expect("ack");
    assert_eq!((waiting.status, waiting.reason.as_deref()), (DelegationStatus::WaitingAdmission, Some("gpu busy")));
    let mut rejecting = AiJobDelegation::new(Sink { answer: Some(SinkOutcome::Rejected { reason: "no".into() }), ..Sink::default() });
    assert_eq!(rejecting.submit_ai_job(&request("k1")).expect("ack").status, DelegationStatus::Rejected);
    rejecting.submit_ai_job(&request("k1")).expect("ack");
    assert_eq!(rejecting.sink().submitted.len(), 2, "a rejected key may be offered again");
}

#[test]
fn hostile_requests_never_reach_the_sink() {
    let mut port = AiJobDelegation::new(Sink::default());
    let mut nested = request("k1");
    nested.handoff_depth = 2;
    let mut human = request("k2");
    human.human_only = true;
    let mut class = request("k3");
    class.job_class = Some("urgent".into());
    let mut language = request("k4");
    language.language = Some("xx".into());
    let mut capability = request("k5");
    capability.capability = "Audio Align".into();
    let mut key = request("k6");
    key.idempotency_key = "short".into();
    for bad in [nested, human, class, language, capability, key] {
        assert!(matches!(port.submit_ai_job(&bad), Err(WorkforceError::HandoffDepth(_) | WorkforceError::HumanOnly(_) | WorkforceError::Field(_))), "{bad:?}");
    }
    assert!(port.sink().submitted.is_empty());
}

#[test]
fn a_canonical_capability_id_becomes_its_first_alias_and_an_unknown_id_is_refused() {
    let mut r = request("k1");
    r.capability = "AU-037".into();
    assert_eq!(spec_for(&r).expect("spec").capability, "audio.align.en");
    r.capability = "AU-999".into();
    assert!(spec_for(&r).is_err());
}

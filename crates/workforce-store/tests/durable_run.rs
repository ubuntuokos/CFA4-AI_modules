//! `CFA4-DONOR-UPSTASH-WORKFLOW-001`: the durable run against a real PostgreSQL (W1, W3 and W4 of the plan).

use std::path::{Path, PathBuf};

use cfa4_store::testdb::{TestDb, count, setup};
use cfa4_store::{Store, StoreError, ext};
use cfa4_tasks::{Class, Priority, QueueConfig, Request};
use cfa4_workforce::{
    ActorKind, AdmissionDecision, ApprovalNeed, ChildRef, DirectorIntent, DirectorPlanBundle, DirectorRunState, DirectorSnapshots, EvidenceState, FailureClass,
    FailurePolicy, FrozenWorkPlan, Health, HumanDecision, HumanDecisionKind, ModelEligibility, OperationType, OrchestrationDirector, OutputContract,
    PLATFORM_TARGET, PlatformSnapshot, QualityProfile, ResourceProfile, RoutingCandidate, RoutingMode, RunProfile, RuntimeSnapshot, SecuritySnapshot,
    SkillState, SoftMetrics, StepProfile, Subtask, SubtaskState, WorkPlanState, WorkforceError, WorkforceRegistry, WorkforceRoleManifest, sha256_hex,
};
use cfa4_workforce_store::{FileVerifier, NewRun, OutputRef, RunError, RunReport, StepPlanner, StepRecord, TaskPlan, WorkforceStore};

const RUN: &str = "0190a000-0000-7000-8000-000000000001";
const SECOND: &str = "0190a000-0000-7000-8000-000000000002";
const NOW: u64 = 1_800_000_000_000;

fn manifest(provider_id: &str, domain: &str, capability: &str, output: &str) -> WorkforceRoleManifest {
    WorkforceRoleManifest {
        kind: "cfa4.workforce-role/v1".into(),
        provider_id: provider_id.into(),
        version: "1.0.0".into(),
        domains: vec![domain.into()],
        capabilities: vec![capability.into(), "policy.check".into()],
        languages: vec![],
        anti_capabilities: vec!["model.select".into()],
        authority_scope: vec!["editorial.recommend".into()],
        forbidden_authority: vec!["approve".into(), "human_only".into(), "model_select".into(), "resource_allocate".into(), "media_backend_select".into()],
        inputs: vec!["analysis.report".into()],
        outputs: vec![output.into(), "policy.result".into()],
        resource_profile: ResourceProfile { cpu_milli: 1000, ram_bytes: 1_073_741_824, gpu: false, vram_bytes: 0 },
        durability: "durable".into(),
        latency_class: "interactive".into(),
        local_only: true,
        network_policy: "none".into(),
        sandbox_profile: "agent-host".into(),
        approval_policy: "none".into(),
        fallbacks: Vec::new(),
        evidence_state: EvidenceState::Verified,
        health: Health::Healthy,
        agent_manifest_id: None,
        skills: Vec::new(),
    }
}

fn candidate(id: &str, domain: &str, capability: &str, output: &str) -> RoutingCandidate {
    RoutingCandidate {
        candidate_id: id.into(),
        manifest: manifest(id, domain, capability, output),
        output_contract: OutputContract { kind: output.into(), schema_id: None },
        platform: PlatformSnapshot {
            target: PLATFORM_TARGET.into(),
            gpu_vendor_neutral: Some(true),
            local_only: Some(true),
            licence_ok: Some(true),
            licence_id: Some("GPL-3.0-or-later".into()),
            model_licence_needs_acceptance: None,
        },
        security: SecuritySnapshot {
            sandbox_available: Some(true),
            access_granted: Some(true),
            sandbox_profile: "agent-host".into(),
            access_level: "local".into(),
        },
        admission: AdmissionDecision::Accept,
        model: ModelEligibility::NotRequired,
        skill_state: SkillState::NotApplicable,
        runtime: RuntimeSnapshot { available: Some(true), compatible: Some(true) },
        metrics: SoftMetrics { latency_ms: 20, performance_milli: 900, success_rate_milli: 900, load_milli: 100 },
        quality: QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 },
        compute_path: cfa4_workforce::ComputePath::Native,
    }
}

fn intent(domains: &[&str], caps: &[&str]) -> DirectorIntent {
    DirectorIntent {
        goal: "prepare a short documentary plan".into(),
        project_id: "proj-1".into(),
        project_revision: "rev-1".into(),
        workspace_id: "ws-1".into(),
        parent_task_id: "task-1".into(),
        correlation_id: "corr-1".into(),
        requested_domains: domains.iter().map(|d| (*d).to_owned()).collect(),
        requested_capabilities: caps.iter().map(|c| (*c).to_owned()).collect(),
        languages: Vec::new(),
        model_backed: false,
        routing_mode: RoutingMode::Recommend,
        policy_version: "cfa4.competency-router.policy/v1".into(),
        occurred_at: "2026-12-22T06:00:00Z".into(),
        manual_editing: false,
        handoff_depth: 0,
        nested_agent_spawn: false,
        requested_authorities: Vec::new(),
        quality_floor: QualityProfile { precision_milli: 0, resolution: 0, quality_milli: 0, model_tier: 0 },
        quality_downgrade_accepted: false,
    }
}

fn registry_for(entries: &[(&str, &str, &str, &str)]) -> WorkforceRegistry {
    let mut registry = WorkforceRegistry::new();
    for (id, domain, cap, output) in entries {
        registry.insert(candidate(id, domain, cap, output)).expect("insert");
    }
    registry
}

/// Two action steps in a chain: `domain-step`, then `second` on the same specialist.
fn bundle() -> DirectorPlanBundle {
    let registry = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let mut bundle = OrchestrationDirector::new().plan(&intent(&["audio"], &["audio.cleanup"]), &registry, &DirectorSnapshots::default()).expect("plan");
    let mut plan = bundle.frozen.as_ref().expect("frozen").plan().clone();
    let mut second = plan.subtasks.iter().find(|s| s.id == "domain-step").expect("step").clone();
    second.id = "second".into();
    second.depends_on = vec!["domain-step".into()];
    second.idempotency_key = Some(sha256_hex(b"second"));
    plan.subtasks.push(second);
    plan.pin_digests().expect("pin");
    let frozen = FrozenWorkPlan::freeze(plan).expect("freeze");
    let mut binding = bundle.bindings.iter().find(|b| b.subtask_id == "domain-step").expect("binding").clone();
    binding.subtask_id = "second".into();
    binding.decision.subtask_id = "second".into();
    binding.decision = binding.decision.seal().expect("seal");
    bundle.bindings.push(binding);
    bundle.graph_digest = Some(frozen.graph_digest().to_owned());
    bundle.capability_digest = Some(frozen.capability_digest().to_owned());
    bundle.policy_digest = Some(frozen.policy_digest().to_owned());
    bundle.frozen = Some(frozen);
    bundle
}

struct Planner(OperationType);

impl StepPlanner for Planner {
    fn plan(&self, _: &Subtask) -> Option<TaskPlan> {
        Some(TaskPlan {
            request: Request { npu: None, class: Class::FinalRender, ram_bytes: 1024, cpu_milli: 1000, gpu: None },
            priority: Priority::Normal,
            resumable: true,
        })
    }

    fn operation(&self, _: &Subtask) -> OperationType {
        self.0
    }
}

const SAFE: Planner = Planner(OperationType::Deterministic);

struct Files(PathBuf);

impl Files {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cfa4-wfs-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        Self(dir)
    }

    fn write(&self, asset: &str, content: &str) -> OutputRef {
        std::fs::write(self.0.join(asset), content).expect("write");
        OutputRef { asset: asset.into(), sha256: sha256_hex(content.as_bytes()), size: content.len() as u64 }
    }

    fn verifier(&self) -> FileVerifier {
        FileVerifier::new(&self.0)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn workforce(store: &Store) -> WorkforceStore {
    WorkforceStore::new(store.clone(), QueueConfig::default())
}

async fn create(wf: &WorkforceStore, run_id: &str) {
    let bundle = bundle();
    let profile = RunProfile::default();
    wf.create_run(&NewRun { run_id, bundle: &bundle, profile: &profile, project_id: "proj-1", created_by: "tester", correlation_id: "corr-1" })
        .await
        .expect("create");
}

async fn sql(store: &Store, statement: &str) {
    ext::client(store).await.expect("client").execute(statement, &[]).await.expect("sql");
}

async fn set_task(store: &Store, task_id: &str, state: &str) {
    sql(store, &format!("UPDATE tasks.task SET state = '{state}' WHERE id = '{task_id}'")).await;
}

/// What the executor does: write the file, record it, then finish the task.
async fn execute(wf: &WorkforceStore, store: &Store, files: &Files, run_id: &str) -> Vec<String> {
    let mut done = Vec::new();
    for step in wf.steps(run_id).await.expect("steps") {
        if step.superseded_by.is_none() && step.state == "WAITING" {
            let output = files.write(&format!("{}-{}.out", step.step_id, step.attempt), &step.step_id);
            wf.record_output(run_id, &step.step_id, step.attempt, &output).await.expect("record");
            set_task(store, &step.task_id, "succeeded").await;
            done.push(step.step_id);
        }
    }
    done
}

/// Drive the run to its end; returns how many tasks were submitted on the way.
async fn finish(wf: &WorkforceStore, store: &Store, files: &Files, run_id: &str) -> usize {
    let mut submitted = 0;
    for _ in 0..32 {
        let report = wf.advance(run_id, &SAFE, &files.verifier(), NOW).await.expect("advance");
        submitted += report.submitted.len();
        if report.state == WorkPlanState::Succeeded {
            return submitted;
        }
        execute(wf, store, files, run_id).await;
    }
    panic!("the run did not finish: {:?}", wf.run_state(run_id).await);
}

async fn tasks(store: &Store) -> i64 {
    count(store, "SELECT count(*) FROM tasks.task").await
}

async fn reconnect(db: &TestDb) -> Store {
    Store::connect(&db.config()).await.expect("reconnect")
}

#[tokio::test]
async fn v1_a_run_executes_to_the_end_with_every_result_recorded() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v1");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    assert_eq!(wf.open_runs().await.expect("open"), vec![RUN.to_owned()]);
    let submitted = finish(&wf, &store, &files, RUN).await;
    let steps = wf.steps(RUN).await.expect("steps");
    assert!(steps.len() >= 2, "{steps:?}");
    assert_eq!(steps.len(), submitted);
    assert!(steps.iter().all(|s| s.state == "SUCCEEDED" && s.attempt == 1 && s.output.is_some()), "{steps:?}");
    assert_eq!(tasks(&store).await, i64::try_from(steps.len()).expect("count"));
    assert!(wf.open_runs().await.expect("open").is_empty());
    assert_eq!(count(&store, "SELECT count(*) FROM tasks.outbox WHERE subject = 'cfa4.execution.workplan.succeeded'").await, 1);
}

#[tokio::test]
async fn v2_v5_an_interrupted_step_stays_and_finished_steps_are_not_run_again() {
    let Some((db, store)) = setup().await else { return };
    let files = Files::new("v2");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("start");
    execute(&wf, &store, &files, RUN).await;
    let report = wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("second step");
    assert_eq!(report.submitted.len(), 1, "{report:?}");
    let running = report.submitted[0].clone();
    set_task(&store, &running, "running").await;
    let before = wf.steps(RUN).await.expect("steps");
    drop((wf, store));

    let store = reconnect(&db).await;
    let wf = workforce(&store);
    let report = wf.resume(RUN, &SAFE, &files.verifier(), NOW).await.expect("resume");
    assert!(report.submitted.is_empty() && report.invalidated.is_empty(), "{report:?}");
    assert_eq!(wf.steps(RUN).await.expect("steps"), before, "the lease rules of cfa4-tasks decide about the running task");
    finish(&wf, &store, &files, RUN).await;
    assert!(wf.steps(RUN).await.expect("steps").iter().all(|s| s.attempt == 1));
}

#[tokio::test]
async fn v3_v4_a_crash_at_every_point_of_the_step_write_order_recovers() {
    let Some((db, mut store)) = setup().await else { return };
    let files = Files::new("v3");
    create(&workforce(&store), RUN).await;
    workforce(&store).advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("start");
    let step = workforce(&store).steps(RUN).await.expect("steps").remove(0);
    let output = files.write("first.out", "first");

    // file written; file recorded; task succeeded: a crash after each of them
    for point in 0..3 {
        match point {
            1 => workforce(&store).record_output(RUN, &step.step_id, 1, &output).await.expect("record"),
            2 => set_task(&store, &step.task_id, "succeeded").await,
            _ => {}
        }
        drop(store);
        db.stop_with("immediate");
        db.start_again();
        store = reconnect(&db).await;
        if point < 2 {
            let report = workforce(&store).resume(RUN, &SAFE, &files.verifier(), NOW).await.expect("resume");
            assert!(report.submitted.is_empty() && report.invalidated.is_empty(), "{point}: {report:?}");
        }
    }
    let wf = workforce(&store);
    let report = wf.resume(RUN, &SAFE, &files.verifier(), NOW).await.expect("resume");
    assert_eq!(report.submitted.len(), 1, "only the next step: {report:?}");
    finish(&wf, &store, &files, RUN).await;
    assert!(wf.steps(RUN).await.expect("steps").iter().all(|s| s.attempt == 1 && s.state == "SUCCEEDED"));
}

#[tokio::test]
async fn v19_without_the_database_nothing_starts_and_the_run_is_reconciled_after() {
    let Some((db, store)) = setup().await else { return };
    let files = Files::new("v19");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("start");
    execute(&wf, &store, &files, RUN).await;
    db.stop_with("immediate");
    let error = wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect_err("no database");
    assert!(matches!(error, RunError::Store(StoreError::Unavailable { .. })), "{error:?}");
    db.start_again();
    let store = reconnect(&db).await;
    assert_eq!(tasks(&store).await, 1);
    finish(&workforce(&store), &store, &files, RUN).await;
}

#[tokio::test]
async fn v20_repeating_every_call_creates_nothing_twice() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v20");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    create(&wf, RUN).await;
    let other = workforce(&store);
    let verifier = files.verifier();
    let (a, b) = tokio::join!(wf.advance(RUN, &SAFE, &verifier, NOW), other.advance(RUN, &SAFE, &verifier, NOW));
    assert_eq!(a.expect("a").submitted.len() + b.expect("b").submitted.len(), 1);
    let state = wf.run_state(RUN).await.expect("state");
    let again = wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("again");
    assert!(again.submitted.is_empty());
    assert_eq!(wf.run_state(RUN).await.expect("state"), state, "an advance with nothing to do changes nothing");
    let step = wf.steps(RUN).await.expect("steps").remove(0);
    let output = files.write("one.out", "one");
    wf.record_output(RUN, &step.step_id, 1, &output).await.expect("record");
    wf.record_output(RUN, &step.step_id, 1, &output).await.expect("record again");
    let changed = files.write("two.out", "two");
    assert!(matches!(wf.record_output(RUN, &step.step_id, 1, &changed).await, Err(RunError::OutputRefused { .. })));
    set_task(&store, &step.task_id, "succeeded").await;
    finish(&wf, &store, &files, RUN).await;
    let total = tasks(&store).await;
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("after the end");
    wf.resume(RUN, &SAFE, &files.verifier(), NOW).await.expect("after the end");
    assert_eq!(tasks(&store).await, total);
    assert_eq!(count(&store, "SELECT count(*) FROM tasks.outbox WHERE subject = 'cfa4.execution.workplan.succeeded'").await, 1);
}

#[tokio::test]
async fn a_changed_result_invalidates_the_step_and_what_depends_on_it() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("changed");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("start");
    let first = execute(&wf, &store, &files, RUN).await.remove(0);
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("second step");
    std::fs::write(files.path().join(format!("{first}-1.out")), "tampered").expect("tamper");
    let report = wf.resume(RUN, &SAFE, &files.verifier(), NOW).await.expect("resume");
    assert!(report.invalidated.contains(&first) && report.invalidated.len() >= 2, "{report:?}");
    assert_eq!(report.submitted.len(), 1, "the first step runs again: {report:?}");
    finish(&wf, &store, &files, RUN).await;
    let steps = wf.steps(RUN).await.expect("steps");
    assert!(steps.iter().any(|s| s.step_id == first && s.attempt == 1 && s.superseded_by == Some(2)), "{steps:?}");
    assert!(steps.iter().any(|s| s.step_id == first && s.attempt == 2 && s.state == "SUCCEEDED"), "{steps:?}");
}

#[tokio::test]
async fn a_lost_task_is_resubmitted_only_when_repeating_it_is_safe() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("lost");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    create(&wf, SECOND).await;
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("start");
    wf.advance(SECOND, &SAFE, &files.verifier(), NOW).await.expect("start");
    sql(&store, "DELETE FROM tasks.task").await;
    let report = wf.resume(RUN, &SAFE, &files.verifier(), NOW).await.expect("resume");
    assert_eq!(report.submitted, vec![wf.steps(RUN).await.expect("steps")[0].task_id.clone()], "same id");
    let report = wf.resume(SECOND, &Planner(OperationType::ExternalWrite), &files.verifier(), NOW).await.expect("resume");
    assert_eq!(report.state, WorkPlanState::RequiresReconciliation);
    assert!(report.submitted.is_empty());
    assert_eq!(tasks(&store).await, 1);
}

#[tokio::test]
async fn a_failed_task_fails_the_run_and_restart_runs_every_step_again() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("restart");
    let wf = workforce(&store);
    create(&wf, RUN).await;
    let report = wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("start");
    set_task(&store, &report.submitted[0], "failed").await;
    let report = wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("failed");
    assert_eq!(report.state, WorkPlanState::Failed);
    wf.restart(RUN, SECOND, "tester", "corr-2").await.expect("restart");
    finish(&wf, &store, &files, SECOND).await;
    assert!(wf.steps(SECOND).await.expect("steps").iter().all(|s| s.attempt == 1));
}

#[test]
fn the_file_verifier_stays_inside_its_root() {
    let files = Files::new("verify");
    let output = files.write("a.out", "data");
    let verifier = files.verifier();
    use cfa4_workforce_store::OutputVerifier;
    assert!(verifier.matches(&output));
    for bad in [
        OutputRef { size: 5, ..output.clone() },
        OutputRef { asset: "../a.out".into(), ..output.clone() },
        OutputRef { asset: files.path().join("a.out").display().to_string(), ..output.clone() },
        OutputRef { asset: "missing".into(), ..output.clone() },
        OutputRef { sha256: sha256_hex(b"other"), ..output },
    ] {
        assert!(!verifier.matches(&bad), "{bad:?}");
    }
}

// W3: failures, independent branches, cancel, pause and a person's decisions (V6, V7, V12–V16, V21).

/// A step of a hand-built plan: id, dependencies, alternate, needs approval.
type Spec = (&'static str, &'static [&'static str], Option<&'static str>, bool);

fn plan_of(specs: &[Spec]) -> DirectorPlanBundle {
    let registry = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let mut bundle = OrchestrationDirector::new().plan(&intent(&["audio"], &["audio.cleanup"]), &registry, &DirectorSnapshots::default()).expect("plan");
    let mut plan = bundle.frozen.as_ref().expect("frozen").plan().clone();
    let template = plan.subtasks.iter().find(|s| s.id == "domain-step").expect("step").clone();
    let binding = bundle.bindings.iter().find(|b| b.subtask_id == "domain-step").expect("binding").clone();
    plan.subtasks.clear();
    bundle.bindings.clear();
    for (id, depends_on, alternate, approval) in specs {
        let mut step = template.clone();
        step.id = (*id).to_owned();
        step.depends_on = depends_on.iter().map(|d| (*d).to_owned()).collect();
        step.idempotency_key = Some(sha256_hex(id.as_bytes()));
        step.failure_policy = match alternate {
            Some(other) => FailurePolicy::Alternate { subtask_id: (*other).to_owned() },
            None => FailurePolicy::Stop,
        };
        step.approval = if *approval { ApprovalNeed::Required } else { ApprovalNeed::None };
        plan.subtasks.push(step);
        let mut bound = binding.clone();
        bound.subtask_id = (*id).to_owned();
        bound.decision.subtask_id = (*id).to_owned();
        bound.decision = bound.decision.seal().expect("seal");
        bundle.bindings.push(bound);
    }
    plan.pin_digests().expect("pin");
    let frozen = FrozenWorkPlan::freeze(plan).expect("freeze");
    bundle.graph_digest = Some(frozen.graph_digest().to_owned());
    bundle.capability_digest = Some(frozen.capability_digest().to_owned());
    bundle.policy_digest = Some(frozen.policy_digest().to_owned());
    bundle.blockers.clear();
    bundle.frozen = Some(frozen);
    bundle
}

/// `a` → `b`, and `c` on its own.
const BRANCHES: &[Spec] = &[("a", &[], None, false), ("b", &["a"], None, false), ("c", &[], None, false)];

async fn start(wf: &WorkforceStore, files: &Files, specs: &[Spec]) -> RunReport {
    let bundle = plan_of(specs);
    wf.create_run(&NewRun {
        run_id: RUN,
        bundle: &bundle,
        profile: &RunProfile::default(),
        project_id: "proj-1",
        created_by: "tester",
        correlation_id: "corr-1",
    })
    .await
    .expect("create");
    advance(wf, files).await
}

async fn advance(wf: &WorkforceStore, files: &Files) -> RunReport {
    wf.advance(RUN, &SAFE, &files.verifier(), NOW).await.expect("advance")
}

/// The current attempt of a step.
async fn current(wf: &WorkforceStore, step_id: &str) -> Option<StepRecord> {
    wf.steps(RUN).await.expect("steps").into_iter().find(|s| s.step_id == step_id && s.superseded_by.is_none())
}

async fn succeed(wf: &WorkforceStore, store: &Store, files: &Files, step_id: &str) {
    let step = current(wf, step_id).await.expect("attempted");
    let output = files.write(&format!("{step_id}-{}.out", step.attempt), step_id);
    wf.record_output(RUN, step_id, step.attempt, &output).await.expect("record");
    set_task(store, &step.task_id, "succeeded").await;
}

async fn fail(wf: &WorkforceStore, store: &Store, step_id: &str, class: Option<FailureClass>) {
    let step = current(wf, step_id).await.expect("attempted");
    if let Some(class) = class {
        wf.record_failure(RUN, step_id, step.attempt, class, "test", "").await.expect("record failure");
    }
    set_task(store, &step.task_id, "failed").await;
}

fn state_of(run: &DirectorRunState, id: &str) -> SubtaskState {
    run.subtasks.get(id).cloned().expect("step")
}

fn decision(actor: ActorKind, kind: HumanDecisionKind) -> HumanDecision {
    HumanDecision {
        actor,
        decision: kind,
        decided_by: "istvan".into(),
        reason: "test".into(),
        decided_at: "2026-12-30T00:00:00Z".into(),
        policy_version: "cfa4.competency-router.policy/v1".into(),
    }
}

#[tokio::test]
async fn v7_v21_a_failed_branch_skips_its_dependents_and_the_others_finish() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v7");
    let wf = workforce(&store);
    assert_eq!(start(&wf, &files, BRANCHES).await.submitted.len(), 2);
    fail(&wf, &store, "a", None).await;
    let report = advance(&wf, &files).await;
    assert!(matches!(report.state, WorkPlanState::Waiting { .. }), "c still runs: {report:?}");
    succeed(&wf, &store, &files, "c").await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::Failed);
    let run = wf.run_state(RUN).await.expect("state");
    assert_eq!(state_of(&run, "b"), SubtaskState::Skipped);
    assert_eq!(state_of(&run, "c"), SubtaskState::Succeeded);
    assert!(current(&wf, "c").await.expect("c").output.is_some(), "the partial result stays");
    assert_eq!(current(&wf, "a").await.expect("a").failure_class, Some(FailureClass::Internal));
}

#[tokio::test]
async fn a_successful_alternate_stands_in_for_the_failed_step() {
    const PLAN: &[Spec] = &[("a", &[], Some("spare"), false), ("b", &["a"], None, false), ("spare", &[], None, false)];
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("alternate");
    let wf = workforce(&store);
    assert_eq!(start(&wf, &files, PLAN).await.submitted.len(), 1, "the reserve waits");
    fail(&wf, &store, "a", None).await;
    assert_eq!(advance(&wf, &files).await.submitted.len(), 1);
    succeed(&wf, &store, &files, "spare").await;
    advance(&wf, &files).await;
    succeed(&wf, &store, &files, "b").await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::Succeeded);
}

#[tokio::test]
async fn an_unused_alternate_is_skipped_and_the_run_succeeds() {
    const PLAN: &[Spec] = &[("a", &[], Some("spare"), false), ("spare", &[], None, false)];
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("unused");
    let wf = workforce(&store);
    start(&wf, &files, PLAN).await;
    succeed(&wf, &store, &files, "a").await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::Succeeded);
    assert_eq!(state_of(&wf.run_state(RUN).await.expect("state"), "spare"), SubtaskState::Skipped);
}

#[tokio::test]
async fn v12_only_a_transient_failure_of_a_repeatable_step_is_retried() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v12");
    let wf = workforce(&store);
    start(&wf, &files, BRANCHES).await;
    fail(&wf, &store, "a", Some(FailureClass::TransientInfra)).await;
    fail(&wf, &store, "c", Some(FailureClass::InvalidInput)).await;
    let report = advance(&wf, &files).await;
    assert_eq!(report.submitted.len(), 1, "{report:?}");
    assert_eq!(current(&wf, "a").await.expect("a").attempt, 2);
    assert_eq!(current(&wf, "c").await.expect("c").attempt, 1);
    let delayed = format!("SELECT count(*) FROM tasks.task WHERE id = '{}' AND doc::text LIKE '%{}%'", report.submitted[0], NOW + 2_000);
    assert_eq!(count(&store, &delayed).await, 1, "the retry waits two seconds");
    // the matrix gives a deterministic step three attempts
    fail(&wf, &store, "a", Some(FailureClass::TransientInfra)).await;
    advance(&wf, &files).await;
    fail(&wf, &store, "a", Some(FailureClass::TransientInfra)).await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::Failed);
    assert_eq!(current(&wf, "a").await.expect("a").attempt, 3);
}

#[tokio::test]
async fn v13_a_timeout_is_retried_without_side_effects_and_reconciled_with_them() {
    const PLAN: &[Spec] = &[("a", &[], None, false)];
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v13");
    let wf = workforce(&store);
    start(&wf, &files, PLAN).await;
    fail(&wf, &store, "a", Some(FailureClass::Timeout)).await;
    assert_eq!(advance(&wf, &files).await.submitted.len(), 1);
    fail(&wf, &store, "a", Some(FailureClass::Timeout)).await;
    let report = wf.advance(RUN, &Planner(OperationType::ExternalWrite), &files.verifier(), NOW).await.expect("advance");
    assert_eq!(report.state, WorkPlanState::RequiresReconciliation);
    assert!(report.submitted.is_empty());
}

#[tokio::test]
async fn v14_cancel_stops_the_tasks_keeps_the_results_and_is_final() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v14");
    let wf = workforce(&store);
    start(&wf, &files, BRANCHES).await;
    succeed(&wf, &store, &files, "c").await;
    let report = wf.cancel(RUN, &SAFE, &files.verifier(), NOW).await.expect("cancel");
    assert_eq!(report.state, WorkPlanState::Cancelled, "{report:?}");
    let run = wf.run_state(RUN).await.expect("state");
    assert_eq!(state_of(&run, "a"), SubtaskState::Cancelled);
    assert_eq!(state_of(&run, "b"), SubtaskState::Cancelled);
    assert_eq!(state_of(&run, "c"), SubtaskState::Succeeded);
    assert_eq!(count(&store, "SELECT count(*) FROM tasks.task WHERE state NOT IN ('cancelled', 'succeeded')").await, 0);
    assert!(matches!(wf.unpause(RUN, NOW).await, Err(RunError::Refused(_))));
    assert!(matches!(wf.rerun(RUN, "a", &SAFE, true, NOW).await, Err(RunError::Refused(_))));
    assert!(advance(&wf, &files).await.submitted.is_empty());
}

#[tokio::test]
async fn v15_a_paused_run_dispatches_nothing_until_it_is_unpaused() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v15");
    let wf = workforce(&store);
    start(&wf, &files, BRANCHES).await;
    assert!(wf.pause(RUN, NOW).await.expect("pause").is_empty());
    // a step that was already running when the pause came still finishes
    succeed(&wf, &store, &files, "a").await;
    let c = current(&wf, "c").await.expect("c").task_id;
    assert_eq!(count(&store, &format!("SELECT count(*) FROM tasks.task WHERE id = '{c}' AND state = 'paused'")).await, 1);
    let report = advance(&wf, &files).await;
    assert!(report.submitted.is_empty(), "{report:?}");
    assert_eq!(current(&wf, "a").await.expect("a").state, "SUCCEEDED", "finished work is still recorded");
    wf.unpause(RUN, NOW).await.expect("unpause");
    assert_eq!(advance(&wf, &files).await.submitted.len(), 1, "b starts now");
    assert_eq!(count(&store, &format!("SELECT count(*) FROM tasks.task WHERE id = '{c}' AND state = 'paused'")).await, 0);
}

#[tokio::test]
async fn v16_only_a_person_passes_an_approval() {
    const PLAN: &[Spec] = &[("a", &[], None, true), ("b", &["a"], None, false)];
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v16");
    let wf = workforce(&store);
    let report = start(&wf, &files, PLAN).await;
    assert!(report.submitted.is_empty() && report.gates.len() == 1, "{report:?}");
    for actor in [ActorKind::Cli, ActorKind::Mcp, ActorKind::Automation, ActorKind::Agent] {
        let refused = wf.resolve_gate(RUN, "a", &decision(actor, HumanDecisionKind::Approved)).await;
        assert!(matches!(refused, Err(RunError::Workforce(WorkforceError::HumanOnly(_)))), "{refused:?}");
    }
    assert!(advance(&wf, &files).await.submitted.is_empty());
    wf.resolve_gate(RUN, "a", &decision(ActorKind::Human, HumanDecisionKind::Approved)).await.expect("approve");
    assert_eq!(advance(&wf, &files).await.submitted.len(), 1);
    assert_eq!(count(&store, "SELECT count(*) FROM tasks.outbox WHERE subject = 'cfa4.execution.workplan.decision'").await, 1);
}

#[tokio::test]
async fn a_rejected_approval_fails_the_step() {
    const PLAN: &[Spec] = &[("a", &[], None, true), ("b", &["a"], None, false)];
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("reject");
    let wf = workforce(&store);
    start(&wf, &files, PLAN).await;
    wf.resolve_gate(RUN, "a", &decision(ActorKind::Human, HumanDecisionKind::Rejected)).await.expect("reject");
    assert_eq!(wf.run_state(RUN).await.expect("state").instance.state, WorkPlanState::Failed);
    assert_eq!(tasks(&store).await, 0);
}

#[tokio::test]
async fn v6_only_the_affected_steps_run_again() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v6");
    let wf = workforce(&store);
    start(&wf, &files, BRANCHES).await;
    succeed(&wf, &store, &files, "a").await;
    succeed(&wf, &store, &files, "c").await;
    advance(&wf, &files).await;
    succeed(&wf, &store, &files, "b").await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::Succeeded);

    let refused = wf.rerun(RUN, "a", &Planner(OperationType::ExternalWrite), false, NOW).await;
    assert!(matches!(refused, Err(RunError::Refused(_))), "{refused:?}");
    assert_eq!(wf.rerun(RUN, "a", &SAFE, false, NOW).await.expect("rerun"), vec!["a".to_owned(), "b".to_owned()]);
    assert_eq!(advance(&wf, &files).await.submitted.len(), 1);
    succeed(&wf, &store, &files, "a").await;
    advance(&wf, &files).await;
    succeed(&wf, &store, &files, "b").await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::Succeeded);
    assert_eq!(current(&wf, "a").await.expect("a").attempt, 2);
    assert_eq!(current(&wf, "c").await.expect("c").attempt, 1, "the other branch keeps its result");

    let before = current(&wf, "c").await.expect("c").input_digest;
    let params = serde_json::json!({ "gain": 2 });
    let by_tool = wf.override_step(RUN, "c", &params, &SAFE, &decision(ActorKind::Mcp, HumanDecisionKind::Approved), NOW).await;
    assert!(by_tool.is_err());
    wf.override_step(RUN, "c", &params, &SAFE, &decision(ActorKind::Human, HumanDecisionKind::Approved), NOW).await.expect("override");
    advance(&wf, &files).await;
    let changed = current(&wf, "c").await.expect("c");
    assert_eq!(changed.override_params, Some(params));
    assert_ne!(changed.input_digest, before);
}

/// A planner that knows child plans and can lose a capability, as after an update.
struct Family {
    children: Vec<(DirectorPlanBundle, RunProfile)>,
    missing: Option<&'static str>,
}

impl StepPlanner for Family {
    fn plan(&self, step: &Subtask) -> Option<TaskPlan> {
        SAFE.plan(step)
    }

    fn operation(&self, step: &Subtask) -> OperationType {
        SAFE.operation(step)
    }

    fn available(&self, step: &Subtask, _: Option<&str>) -> bool {
        self.missing != Some(step.id.as_str())
    }

    fn child(&self, child: &ChildRef) -> Option<(DirectorPlanBundle, RunProfile)> {
        self.children.iter().find(|(b, _)| b.graph_digest.as_deref() == Some(child.graph_digest.as_str())).cloned()
    }
}

fn reference(bundle: &DirectorPlanBundle) -> ChildRef {
    let plan = bundle.frozen.as_ref().expect("frozen").plan();
    ChildRef { workplan_id: plan.workplan_id.clone(), workplan_version: plan.workplan_version, graph_digest: bundle.graph_digest.clone().expect("digest") }
}

/// A profile whose step `step` runs `child`.
fn nested(step: &str, child: &DirectorPlanBundle) -> RunProfile {
    let mut profile = RunProfile::default();
    let step_profile = StepProfile { subworkflow: Some(reference(child)), ..StepProfile::default() };
    profile.steps.insert(step.to_owned(), step_profile);
    profile
}

const CHILD: &[Spec] = &[("inner", &[], None, false)];
const PARENT: &[Spec] = &[("outer", &[], None, false), ("after", &["outer"], None, false)];

async fn start_with(wf: &WorkforceStore, specs: &[Spec], profile: &RunProfile, planner: &Family, files: &Files) -> RunReport {
    let bundle = plan_of(specs);
    wf.create_run(&NewRun { run_id: RUN, bundle: &bundle, profile, project_id: "proj-1", created_by: "tester", correlation_id: "corr-1" })
        .await
        .expect("create");
    wf.advance(RUN, planner, &files.verifier(), NOW).await.expect("advance")
}

/// The child run a step was started as.
async fn child_of(wf: &WorkforceStore, run_id: &str, step_id: &str) -> String {
    let step = wf.steps(run_id).await.expect("steps").into_iter().find(|s| s.step_id == step_id && s.superseded_by.is_none()).expect("step");
    step.task_id.strip_prefix("sub-").expect("a child run").to_owned()
}

#[tokio::test]
async fn v8_a_step_runs_its_child_plan_and_the_child_result_is_the_step_result() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v8");
    let wf = workforce(&store);
    let child = plan_of(CHILD);
    let profile = nested("outer", &child);
    let planner = Family { children: vec![(child, RunProfile::default())], missing: None };
    start_with(&wf, PARENT, &profile, &planner, &files).await;
    assert_eq!(tasks(&store).await, 0, "the step is a run, not a task");
    let inner = child_of(&wf, RUN, "outer").await;
    wf.advance(&inner, &planner, &files.verifier(), NOW).await.expect("child");
    execute(&wf, &store, &files, &inner).await;
    assert_eq!(wf.advance(&inner, &planner, &files.verifier(), NOW).await.expect("child").state, WorkPlanState::Succeeded);
    let report = wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("parent");
    assert_eq!(report.submitted.len(), 1, "what depends on the step starts: {report:?}");
    execute(&wf, &store, &files, RUN).await;
    assert_eq!(wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("parent").state, WorkPlanState::Succeeded);
}

#[tokio::test]
async fn v8_a_failed_child_fails_the_step_and_cancel_reaches_the_child() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v8f");
    let wf = workforce(&store);
    let child = plan_of(CHILD);
    let profile = nested("outer", &child);
    let planner = Family { children: vec![(child, RunProfile::default())], missing: None };
    start_with(&wf, PARENT, &profile, &planner, &files).await;
    let inner = child_of(&wf, RUN, "outer").await;
    wf.advance(&inner, &planner, &files.verifier(), NOW).await.expect("child");
    let task = wf.steps(&inner).await.expect("steps")[0].task_id.clone();
    set_task(&store, &task, "failed").await;
    assert_eq!(wf.advance(&inner, &planner, &files.verifier(), NOW).await.expect("child").state, WorkPlanState::Failed);
    assert_eq!(wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("parent").state, WorkPlanState::Failed);

    // the step again, then cancel the parent: the child stops with it
    wf.rerun(RUN, "outer", &planner, false, NOW).await.expect("rerun");
    wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("parent");
    let again = child_of(&wf, RUN, "outer").await;
    assert_ne!(again, inner);
    wf.advance(&again, &planner, &files.verifier(), NOW).await.expect("child");
    assert!(wf.pause(RUN, NOW).await.expect("pause").is_empty());
    assert_eq!(count(&store, "SELECT count(*) FROM tasks.task WHERE state = 'paused'").await, 1);
    wf.unpause(RUN, NOW).await.expect("unpause");
    assert_eq!(count(&store, "SELECT count(*) FROM tasks.task WHERE state = 'paused'").await, 0);
    let report = wf.cancel(RUN, &planner, &files.verifier(), NOW).await.expect("cancel");
    assert_eq!(report.state, WorkPlanState::Cancelled, "{report:?}");
    assert_eq!(wf.run_state(&again).await.expect("child").instance.state, WorkPlanState::Cancelled);
}

#[tokio::test]
async fn v8_a_child_that_repeats_an_ancestor_or_goes_too_deep_is_refused() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v8d");
    let wf = workforce(&store);
    // the plan refers to itself
    let own = plan_of(CHILD);
    let planner = Family { children: vec![(own.clone(), nested("inner", &own))], missing: None };
    let report = start_with(&wf, CHILD, &nested("inner", &own), &planner, &files).await;
    assert!(report.submitted.is_empty(), "{report:?}");
    assert!(report.blockers.iter().any(|b| format!("{b:?}").contains("circular")), "{report:?}");

    // three levels below the root
    const A: &[Spec] = &[("a", &[], None, false)];
    const B: &[Spec] = &[("b", &[], None, false)];
    const C: &[Spec] = &[("c", &[], None, false)];
    let (a, b, c) = (plan_of(A), plan_of(B), plan_of(C));
    let planner = Family { children: vec![(a.clone(), nested("a", &b)), (b.clone(), nested("b", &c)), (c.clone(), RunProfile::default())], missing: None };
    wf.create_run(&NewRun {
        run_id: SECOND,
        bundle: &plan_of(PARENT),
        profile: &nested("outer", &a),
        project_id: "proj-1",
        created_by: "tester",
        correlation_id: "corr-1",
    })
    .await
    .expect("create");
    wf.advance(SECOND, &planner, &files.verifier(), NOW).await.expect("root");
    let first = child_of(&wf, SECOND, "outer").await;
    wf.advance(&first, &planner, &files.verifier(), NOW).await.expect("depth 1");
    let second = child_of(&wf, &first, "a").await;
    let report = wf.advance(&second, &planner, &files.verifier(), NOW).await.expect("depth 2");
    assert!(report.submitted.is_empty(), "{report:?}");
    assert!(report.blockers.iter().any(|b| format!("{b:?}").contains("too deep")), "{report:?}");
}

#[tokio::test]
async fn v17_after_a_capability_is_gone_the_run_waits_for_a_person_and_keeps_its_results() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v17");
    let wf = workforce(&store);
    let mut planner = Family { children: Vec::new(), missing: None };
    start_with(&wf, BRANCHES, &RunProfile::default(), &planner, &files).await;
    succeed(&wf, &store, &files, "a").await;
    // an update removed what `b` needs; `a` was running and still counts
    planner.missing = Some("b");
    let report = wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("advance");
    assert_eq!(report.state, WorkPlanState::RecoveryRequired, "{report:?}");
    assert!(report.submitted.is_empty());
    assert_eq!(current(&wf, "a").await.expect("a").state, "SUCCEEDED");
    assert_eq!(wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("again").state, WorkPlanState::RecoveryRequired);

    // the choice: a new run with the results that are still good
    let reused = wf.restart_reusing(RUN, SECOND, &files.verifier(), "istvan", "corr-2").await.expect("restart");
    assert_eq!(reused, ["a"]);
    planner.missing = None;
    let report = wf.advance(SECOND, &planner, &files.verifier(), NOW).await.expect("new run");
    assert_eq!(report.submitted.len(), 2, "b and c start, a is kept: {report:?}");

    // and the old run goes on by itself once the capability is back
    let report = wf.advance(RUN, &planner, &files.verifier(), NOW).await.expect("old run");
    assert!(matches!(report.state, WorkPlanState::Waiting { .. } | WorkPlanState::Running), "{report:?}");
}

#[tokio::test]
async fn v18_an_unknown_state_schema_is_never_migrated() {
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("v18");
    let wf = workforce(&store);
    start(&wf, &files, BRANCHES).await;
    succeed(&wf, &store, &files, "a").await;
    advance(&wf, &files).await;
    sql(&store, "UPDATE tasks.workplan_run SET state_schema = 99, state_doc = jsonb_set(state_doc, '{stateSchema}', '99')").await;
    let document = "SELECT count(*) FROM tasks.workplan_run WHERE state_doc->>'stateSchema' = '99'";
    let before = tasks(&store).await;
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::RecoveryRequired);
    assert_eq!(advance(&wf, &files).await.state, WorkPlanState::RecoveryRequired);
    assert_eq!(tasks(&store).await, before, "nothing starts");
    assert_eq!(count(&store, document).await, 1, "the stored state is left as it is");
    assert!(wf.run_state(RUN).await.is_err());

    let reused = wf.restart_reusing(RUN, SECOND, &files.verifier(), "istvan", "corr-2").await.expect("restart");
    assert_eq!(reused, ["a"]);
    assert_eq!(wf.cancel(RUN, &SAFE, &files.verifier(), NOW).await.expect("cancel").state, WorkPlanState::Cancelled);
    assert_eq!(count(&store, document).await, 1);
}

mod w2 {
    use cfa4_route::Vendor;
    use cfa4_store::tasks::TaskStore;
    use cfa4_tasks::{Budget, BudgetSettings, Current, Denied, GpuCurrent, GpuNominal, GpuRequest, Manager, Monitor, Nominal, Snapshot, State};
    use cfa4_workforce::{FallbackProfile, StartPolicy};
    use cfa4_workforce_store::forecast;

    use super::*;

    const GIB: u64 = 1 << 30;

    fn machine() -> Snapshot {
        Snapshot {
            nominal: Nominal {
                ram_physical_bytes: Some(32 * GIB),
                cpus_online: Some(16),
                gpus: vec![GpuNominal {
                    node: "renderD128".into(),
                    vendor: Vendor::Amd,
                    driver: "amdgpu".into(),
                    vram_total_bytes: Some(12 * GIB),
                    drives_display: Some(false),
                    pci: None,
                    pci_id: None,
                }],
                ..Nominal::default()
            },
            current: Current {
                ram_available_bytes: Some(28 * GIB),
                gpus: vec![GpuCurrent { node: "renderD128".into(), vram_used_bytes: Some(0), busy_percent: None }],
                ..Current::default()
            },
            notes: vec![],
        }
    }

    /// The queue of the tests: one card, one manager.
    struct Machine {
        tasks: TaskStore,
        manager: Manager,
        snapshot: Snapshot,
    }

    impl Machine {
        fn new(store: &Store) -> Self {
            let snapshot = machine();
            let manager = Manager::new(Budget::new(&snapshot.nominal, &BudgetSettings::default()));
            Self { tasks: store.tasks(QueueConfig::default()), manager, snapshot }
        }

        async fn tick(&mut self, now: u64) {
            self.tasks.tick(now, "worker", &mut self.manager, &self.snapshot, &Monitor::default()).await.expect("tick");
        }

        async fn task(&self, id: &str) -> cfa4_tasks::Task {
            self.tasks.get(id).await.expect("get").expect("task")
        }
    }

    fn gpu_step(vram_gib: u64) -> StepProfile {
        StepProfile { vram_min_bytes: vram_gib * GIB, ..StepProfile::default() }
    }

    fn profile_of(steps: &[(&str, StepProfile)]) -> RunProfile {
        RunProfile { steps: steps.iter().map(|(id, p)| ((*id).to_owned(), p.clone())).collect(), ..RunProfile::default() }
    }

    async fn start(wf: &WorkforceStore, run_id: &str, bundle: &DirectorPlanBundle, profile: &RunProfile, files: &Files) {
        wf.create_run(&NewRun { run_id, bundle, profile, project_id: "proj-1", created_by: "tester", correlation_id: "corr-1" }).await.expect("create");
        wf.advance(run_id, &SAFE, &files.verifier(), NOW).await.expect("advance");
    }

    /// Two action steps that do not depend on each other.
    fn side_by_side() -> DirectorPlanBundle {
        let mut bundle = bundle();
        let mut plan = bundle.frozen.as_ref().expect("frozen").plan().clone();
        plan.subtasks.iter_mut().find(|s| s.id == "second").expect("second").depends_on = Vec::new();
        plan.pin_digests().expect("pin");
        let frozen = FrozenWorkPlan::freeze(plan).expect("freeze");
        bundle.graph_digest = Some(frozen.graph_digest().to_owned());
        bundle.capability_digest = Some(frozen.capability_digest().to_owned());
        bundle.policy_digest = Some(frozen.policy_digest().to_owned());
        bundle.frozen = Some(frozen);
        bundle
    }

    async fn attempt_of(wf: &WorkforceStore, run_id: &str, step: &str) -> StepRecord {
        wf.steps(run_id).await.expect("steps").into_iter().filter(|r| r.step_id == step).max_by_key(|r| r.attempt).expect("step")
    }

    fn person() -> HumanDecision {
        HumanDecision {
            actor: ActorKind::Human,
            decision: HumanDecisionKind::Approved,
            decided_by: "tester".into(),
            reason: "lower precision is fine".into(),
            decided_at: "2026-12-30T06:00:00Z".into(),
            policy_version: "cfa4.competency-router.policy/v1".into(),
        }
    }

    #[tokio::test]
    async fn v9_a_step_waits_for_the_gpu_and_starts_when_it_is_free() {
        let Some((_db, store)) = setup().await else { return };
        let files = Files::new("v9");
        let wf = workforce(&store);
        let mut machine = Machine::new(&store);
        let profile = profile_of(&[("domain-step", gpu_step(8)), ("second", gpu_step(8))]);
        start(&wf, RUN, &side_by_side(), &profile, &files).await;
        machine.tick(NOW).await;

        let (a, b) = (attempt_of(&wf, RUN, "domain-step").await, attempt_of(&wf, RUN, "second").await);
        let states = [machine.task(&a.task_id).await.state, machine.task(&b.task_id).await.state];
        assert!(states.contains(&State::Running) && states.contains(&State::Waiting), "one card, 8 GiB each: {states:?}");
        assert_eq!(a.recovery.expect("asked")["variant"], "primary", "what was asked stays with the step");

        let (running, waiting) = if states[0] == State::Running { (&a.task_id, &b.task_id) } else { (&b.task_id, &a.task_id) };
        assert!(machine.task(running).await.gpu_node.is_some(), "what was granted is on the task");
        machine.tasks.finish(running, "worker", State::Failed, NOW + 1, "done", &mut machine.manager).await.expect("finish");
        machine.tick(NOW + 2).await;
        assert_eq!(machine.task(waiting).await.state, State::Running);
    }

    #[tokio::test]
    async fn v10_a_cpu_step_goes_on_while_another_waits_for_the_gpu() {
        let Some((_db, store)) = setup().await else { return };
        let files = Files::new("v10");
        let wf = workforce(&store);
        let mut machine = Machine::new(&store);
        // another run holds the card for itself
        let holder = StepProfile { gpu_exclusive: true, ..gpu_step(1) };
        start(&wf, SECOND, &bundle(), &profile_of(&[("domain-step", holder)]), &files).await;
        machine.tick(NOW).await;
        start(&wf, RUN, &side_by_side(), &profile_of(&[("domain-step", gpu_step(1))]), &files).await;
        machine.tick(NOW + 1).await;

        let gpu = attempt_of(&wf, RUN, "domain-step").await.task_id;
        let cpu = attempt_of(&wf, RUN, "second").await.task_id;
        assert_eq!(machine.task(&gpu).await.state, State::Waiting, "the card is taken");
        assert_eq!(machine.task(&cpu).await.state, State::Running, "the CPU step is not held up");
    }

    #[tokio::test]
    async fn v11_too_little_vram_uses_the_declared_minimum_then_the_fallback() {
        let Some((_db, store)) = setup().await else { return };
        let files = Files::new("v11");
        let wf = workforce(&store);
        let mut machine = Machine::new(&store);
        let step = StepProfile {
            vram_recommended_bytes: 64 * GIB,
            fallback: Some(FallbackProfile { vram_min_bytes: 2 * GIB, ..FallbackProfile::default() }),
            ..gpu_step(32)
        };
        start(&wf, RUN, &bundle(), &profile_of(&[("domain-step", step)]), &files).await;
        let task_id = attempt_of(&wf, RUN, "domain-step").await.task_id;

        let ladder = [(64 * GIB, "primary"), (32 * GIB, "primary"), (2 * GIB, "fallback")];
        for (now, (vram, variant)) in (NOW..).zip(ladder) {
            assert_eq!(machine.task(&task_id).await.request.gpu.expect("gpu").vram_bytes, vram);
            assert_eq!(attempt_of(&wf, RUN, "domain-step").await.recovery.expect("asked")["variant"], variant);
            machine.tick(now).await;
            if variant == "primary" {
                assert_eq!(machine.task(&task_id).await.state, State::Blocked);
                wf.advance(RUN, &SAFE, &files.verifier(), now).await.expect("advance");
            }
        }
        assert_eq!(machine.task(&task_id).await.state, State::Running);
    }

    #[tokio::test]
    async fn v11_a_fallback_that_changes_the_result_waits_for_a_person() {
        let Some((_db, store)) = setup().await else { return };
        let files = Files::new("v11h");
        let wf = workforce(&store);
        let mut machine = Machine::new(&store);
        let fallback = FallbackProfile { vram_min_bytes: 2 * GIB, precision: Some("int8".into()), ..FallbackProfile::default() };
        let step = StepProfile { fallback: Some(fallback), ..gpu_step(32) };
        start(&wf, RUN, &bundle(), &profile_of(&[("domain-step", step)]), &files).await;
        machine.tick(NOW).await;
        let report = wf.advance(RUN, &SAFE, &files.verifier(), NOW + 1).await.expect("advance");
        let block = report.blocked.first().expect("blocked");
        assert!(block.fallback_needs_approval && matches!(block.denied, Denied::NeverFits { .. }));

        let mut agent = person();
        agent.actor = ActorKind::Agent;
        assert!(wf.approve_fallback(RUN, "domain-step", &SAFE, &agent, false, NOW + 2).await.is_err(), "only a person approves");
        wf.approve_fallback(RUN, "domain-step", &SAFE, &person(), false, NOW + 2).await.expect("approve");
        wf.advance(RUN, &SAFE, &files.verifier(), NOW + 3).await.expect("advance");
        let row = attempt_of(&wf, RUN, "domain-step").await;
        let asked = row.recovery.expect("asked");
        assert_eq!((asked["variant"].as_str(), asked["precision"].as_str()), (Some("fallback"), Some("int8")));
        assert_eq!(machine.task(&row.task_id).await.request.gpu.expect("gpu").vram_bytes, 2 * GIB);
    }

    #[tokio::test]
    async fn a_resource_failure_is_retried_once_on_the_fallback() {
        let Some((_db, store)) = setup().await else { return };
        let files = Files::new("w2r");
        let wf = workforce(&store);
        let machine = Machine::new(&store);
        let fallback = FallbackProfile { vram_min_bytes: GIB, ..FallbackProfile::default() };
        let step = StepProfile { fallback: Some(fallback), ..gpu_step(8) };
        start(&wf, RUN, &bundle(), &profile_of(&[("domain-step", step)]), &files).await;
        for (now, vram) in [(NOW, 8 * GIB), (NOW + 1, GIB)] {
            let row = attempt_of(&wf, RUN, "domain-step").await;
            let request = machine.task(&row.task_id).await.request;
            assert_eq!(request.gpu, Some(GpuRequest { vram_bytes: vram, node: None, vendor: None, exclusive: false }));
            wf.record_failure(RUN, "domain-step", row.attempt, FailureClass::Resource, "oom", "out of memory").await.expect("record");
            set_task(&store, &row.task_id, "failed").await;
            wf.advance(RUN, &SAFE, &files.verifier(), now).await.expect("advance");
        }
        assert_eq!(attempt_of(&wf, RUN, "domain-step").await.attempt, 2, "no third try");
    }

    #[tokio::test]
    async fn priority_start_and_time_limit_reach_the_queue() {
        let Some((_db, store)) = setup().await else { return };
        let files = Files::new("w2t");
        let wf = workforce(&store);
        let mut machine = Machine::new(&store);
        let step = StepProfile {
            priority: Some("high".into()),
            resource_class: Some("background".into()),
            start: StartPolicy::At { at: "2027-01-15T08:00:00Z".into() },
            timeout_ms: Some(1000),
            ..StepProfile::default()
        };
        let profile = profile_of(&[("domain-step", step)]);
        let shown = forecast(&bundle(), &profile, &SAFE);
        assert_eq!(shown.len(), 2, "what each step will ask for is known before the run exists");
        assert!(shown.iter().any(|f| f.step_id == "domain-step" && f.start.at().is_some() && f.estimate.is_none()));
        start(&wf, RUN, &bundle(), &profile, &files).await;
        let row = attempt_of(&wf, RUN, "domain-step").await;
        let task = machine.task(&row.task_id).await;
        assert_eq!((task.priority, task.request.class), (Priority::High, Class::Background));
        let at = task.start.at().expect("scheduled").max(NOW);
        machine.tick(at).await;
        assert_eq!(machine.task(&row.task_id).await.state, State::Running);
        wf.advance(RUN, &SAFE, &files.verifier(), at + 500).await.expect("advance");
        assert_eq!(machine.task(&row.task_id).await.state, State::Running);
        wf.advance(RUN, &SAFE, &files.verifier(), at + 1500).await.expect("advance");
        assert_eq!(machine.task(&row.task_id).await.state, State::Cancelling);
        assert_eq!(attempt_of(&wf, RUN, "domain-step").await.failure_class, Some(FailureClass::Timeout));
    }

    #[tokio::test]
    async fn an_unknown_priority_is_refused_with_the_run() {
        let Some((_db, store)) = setup().await else { return };
        let wf = workforce(&store);
        let profile = profile_of(&[("domain-step", StepProfile { priority: Some("urgent".into()), ..StepProfile::default() })]);
        let new = NewRun { run_id: RUN, bundle: &bundle(), profile: &profile, project_id: "proj-1", created_by: "tester", correlation_id: "corr-1" };
        assert!(wf.create_run(&new).await.is_err());
    }
}

// R8.5 of the plan: time measurements, run by `scripts/dev/validate-workflow.sh`.

#[tokio::test]
#[ignore = "R8.5 measurement, run with CFA4_PG_DURABLE=1"]
async fn measure_write_and_reconcile_time_for_1000_steps() {
    const RUNS: usize = 32;
    // 32 steps is the limit of a plan from the Director; 32 runs make 1024 steps.
    const STEPS: usize = 32;
    let Some((_db, store)) = setup().await else { return };
    let files = Files::new("measure");
    let wf = workforce(&store);
    let specs: Vec<Spec> = (0..STEPS).map(|i| (&*Box::leak(format!("s{i}").into_boxed_str()), &[][..], None, false)).collect();
    let bundle = plan_of(&specs);
    let ids: Vec<String> = (0..RUNS).map(|i| format!("0190a000-0000-7000-8000-0000000001{i:02}")).collect();
    for id in &ids {
        wf.create_run(&NewRun {
            run_id: id,
            bundle: &bundle,
            profile: &RunProfile::default(),
            project_id: "proj-1",
            created_by: "tester",
            correlation_id: "corr-1",
        })
        .await
        .expect("create");
    }
    let mut submitted = 0;
    let dispatch = std::time::Instant::now();
    for id in &ids {
        submitted += wf.advance(id, &SAFE, &files.verifier(), NOW).await.expect("dispatch").submitted.len();
    }
    let dispatch = dispatch.elapsed();
    let unchanged = std::time::Instant::now();
    for id in &ids {
        wf.advance(id, &SAFE, &files.verifier(), NOW).await.expect("reconcile");
    }
    let unchanged = unchanged.elapsed();
    let mut done = 0;
    for id in &ids {
        done += execute(&wf, &store, &files, id).await.len();
    }
    let finish = std::time::Instant::now();
    for id in &ids {
        wf.advance(id, &SAFE, &files.verifier(), NOW).await.expect("finish");
    }
    let finish = finish.elapsed();
    let per_step = |d: std::time::Duration, n: usize| d.as_secs_f64() * 1000.0 / n.max(1) as f64;
    println!("MEASURE steps={} submitted={submitted} finished={done}", RUNS * STEPS);
    println!("MEASURE submit_ms_per_step={:.3}", per_step(dispatch, submitted));
    println!("MEASURE reconcile_unchanged_ms={:.1}", unchanged.as_secs_f64() * 1000.0);
    println!("MEASURE record_result_ms_per_step={:.3}", per_step(finish, done));
}
